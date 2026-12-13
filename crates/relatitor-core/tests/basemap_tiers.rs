//! Every committed basemap tier (`assets/basemap/`, ADR-0055) against its
//! manifest, and the drawing pipeline (#333) on the real data: tier choice,
//! border lines without seams, culling at world view and over Europe.
//!
//! The tier files are read from disk at the path cargo compiles in, with
//! forward slashes, which works on every platform. `.gitattributes` marks
//! `*.rbt` binary, so a Windows checkout keeps their bytes. The manifest's
//! SHA-256 is not checked here: no hash crate is in the tree, so the test
//! compares the size of each file and the features in it instead.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use relatitor_core::basemap::cull::is_seam;
use relatitor_core::basemap::geometry::{LayerRole, build, cache_zoom, frame};
use relatitor_core::basemap::outline::{DrawTier, decode};
use relatitor_core::basemap::projection::GeoBox;
use relatitor_core::basemap::tiers::{TierId, tier_for_zoom, visible_from};
use relatitor_core::basemap::viewport::Viewport;
use relatitor_core::basemap::{Kind, load};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/basemap/");

fn read(name: &str) -> Vec<u8> {
    let path = format!("{DIR}{name}");
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn manifest() -> serde_json::Value {
    serde_json::from_slice(&read("manifest.json")).expect("the manifest is JSON")
}

/// Each tier decoded once for the whole test binary.
fn tier(id: TierId) -> &'static DrawTier {
    static TIERS: [OnceLock<DrawTier>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    TIERS[id.index()].get_or_init(|| decode(&read(id.file_name())).expect("the tier decodes"))
}

#[test]
fn every_tier_matches_its_manifest() {
    let m = manifest();
    assert_eq!(m["format"], "RBT1");
    assert_eq!(m["source"]["credit"], "Made with Natural Earth");
    let tiers = m["tiers"].as_array().expect("tiers");
    assert_eq!(tiers.len(), 3);
    let mut total = 0;
    for (entry, id) in tiers.iter().zip(TierId::ALL) {
        assert_eq!(entry["tier"], id.letter());
        assert_eq!(entry["file"], id.file_name());
        let bytes = read(id.file_name());
        assert_eq!(
            bytes.len() as u64,
            entry["bytes"].as_u64().unwrap(),
            "{}",
            id.file_name()
        );
        total += bytes.len() as u64;
        let t = load(&bytes).expect("the tier loads");
        let layers = entry["layers"].as_array().expect("layers");
        assert_eq!(t.layers.len(), layers.len(), "{}", id.file_name());
        for l in layers {
            let name = l["name"].as_str().unwrap();
            let layer = t
                .layer(name)
                .unwrap_or_else(|| panic!("{} has {name}", id.file_name()));
            assert_eq!(
                layer.features.len() as u64,
                l["features"].as_u64().unwrap(),
                "{} {name}",
                id.file_name()
            );
            let by_zoom: BTreeMap<String, u64> =
                serde_json::from_value(l["features_by_zoom"].clone()).unwrap();
            for (zoom, count) in by_zoom {
                let z: f32 = zoom.parse().unwrap();
                let at_or_below = layer.features.iter().filter(|f| f.min_zoom <= z).count();
                assert_eq!(
                    at_or_below as u64,
                    count,
                    "{} {name} at zoom {zoom}",
                    id.file_name()
                );
            }
        }
        // The tier serves the zooms the manifest says.
        let from = entry["from_zoom"].as_f64().unwrap();
        assert_eq!(tier_for_zoom(from), id);
        if let Some(below) = entry["below_zoom"].as_f64() {
            assert_eq!(tier_for_zoom(below - 0.001), id);
            assert_ne!(tier_for_zoom(below), id);
        }
    }
    assert_eq!(total, m["total_bytes"].as_u64().unwrap());
}

#[test]
fn tier_a_has_no_roads_and_only_tier_c_has_counties() {
    assert!(tier(TierId::A).tier.layer("roads").is_none());
    assert!(tier(TierId::B).tier.layer("admin2").is_none());
    let counties = tier(TierId::C).tier.layer("admin2").expect("counties");
    assert_eq!(counties.kind, Kind::Polygon);
    assert!(!tier(TierId::C).admin2.is_empty());
    // No road shows before zoom 5, whatever its min_zoom.
    let roads = tier(TierId::B).tier.layer("roads").unwrap();
    assert!(roads.features.iter().any(|f| f.min_zoom < 5.));
    assert!(
        roads
            .features
            .iter()
            .all(|f| !visible_from("roads", f.min_zoom, 4.99))
    );
}

#[test]
fn border_lines_have_no_seams() {
    for id in TierId::ALL {
        let draw = tier(id);
        assert!(!draw.admin0.is_empty());
        for line in draw.admin0.iter().chain(&draw.admin2) {
            for pair in line.points.windows(2) {
                assert!(!is_seam(pair[0], pair[1]), "{id:?}: {pair:?}");
            }
        }
        // The data itself is cut at the antimeridian: some country rings run
        // along it, and those edges are what the lines leave out.
        let countries = draw.tier.layer("countries").unwrap();
        let seams = countries
            .features
            .iter()
            .flat_map(|f| &f.parts)
            .flat_map(|ring| ring.windows(2))
            .filter(|pair| is_seam(pair[0], pair[1]))
            .count();
        assert!(seams > 0, "{id:?}");
        // No feature crosses the antimeridian.
        for f in &countries.features {
            assert!(f.bbox[0] >= -180. && f.bbox[2] <= 180., "{:?}", f.name);
        }
    }
}

#[test]
fn the_world_view_culls_nothing_and_labels_countries() {
    let v = Viewport::new(1440., 900.);
    assert_eq!(tier_for_zoom(v.zoom()), TierId::A);
    let g = build(tier(TierId::A), TierId::A, cache_zoom(v.zoom()));
    let f = frame(&g, &v);
    let land = f.layer(LayerRole::Land).expect("land");
    // Every country that survives simplification at this zoom shows, on at
    // least one copy of the world.
    let built = g.layer(LayerRole::Land).unwrap().shapes.len();
    assert!(land.shapes >= built, "{} of {built}", land.shapes);
    assert!(built > 150, "{built}");
    assert!(f.countries.len() > 150);
    // No roads at world view.
    assert!(f.layer(LayerRole::MajorRoads).is_none());
    assert!(f.layer(LayerRole::MinorRoads).is_none());
}

#[test]
fn zoom_six_over_europe_culls_most_of_tier_c() {
    let mut v = Viewport::new(1440., 900.);
    v.fit(GeoBox::new(-10., 35., 30., 60.), 0.);
    v.zoom_about(720., 450., 6. - v.zoom());
    assert_eq!(v.zoom(), 6.);
    assert_eq!(tier_for_zoom(v.zoom()), TierId::C);
    let draw = tier(TierId::C);
    let g = build(draw, TierId::C, 6);
    let f = frame(&g, &v);
    let roads = g.layer(LayerRole::MajorRoads).unwrap().shapes.len()
        + g.layer(LayerRole::MinorRoads).unwrap().shapes.len();
    let roads_in_view = f.layer(LayerRole::MajorRoads).map_or(0, |l| l.shapes)
        + f.layer(LayerRole::MinorRoads).map_or(0, |l| l.shapes);
    // The view is a small part of the world: most roads are culled.
    assert!(roads_in_view > 100, "{roads_in_view}");
    assert!(roads_in_view * 5 < roads, "{roads_in_view} of {roads}");
    let land = f.layer(LayerRole::Land).unwrap().shapes;
    assert!((10..100).contains(&land), "{land}");
    // Places show; country names do not at tier C.
    assert!(!f.places.is_empty());
    assert!(f.countries.is_empty());
    // Everything kept is near the view.
    for layer in &f.layers {
        for p in layer.parts.iter().flatten() {
            assert!(
                p[0] > -100. && p[0] < 1540. && p[1] > -100. && p[1] < 1000.,
                "{p:?}"
            );
        }
    }
}

/// Prints how long each step takes, for the pull request and for a person
/// tuning the renderer: `cargo test -p relatitor-core --test basemap_tiers --
/// --ignored --nocapture timings`.
#[test]
#[ignore = "prints timings; run by hand"]
fn timings() {
    use std::time::Instant;
    for id in TierId::ALL {
        let bytes = read(id.file_name());
        let start = Instant::now();
        let draw = decode(&bytes).unwrap();
        println!(
            "TIMING decode {id:?} {:.1} ms",
            start.elapsed().as_secs_f64() * 1e3
        );
        let zooms: &[i32] = match id {
            TierId::A => &[0, 1, 2],
            TierId::B => &[3, 4, 5],
            TierId::C => &[6, 7, 8],
        };
        for &zoom in zooms {
            let start = Instant::now();
            let g = build(&draw, id, zoom);
            let built = start.elapsed().as_secs_f64() * 1e3;
            let mut v = Viewport::new(1440., 900.);
            v.fit(GeoBox::new(-10., 35., 30., 60.), 0.);
            v.zoom_about(720., 450., f64::from(zoom) + 0.5 - v.zoom());
            let start = Instant::now();
            let f = frame(&g, &v);
            println!(
                "TIMING build {id:?} zoom {zoom} {built:.1} ms, {} points; frame over Europe at {:.1}: {:.2} ms, {} points",
                g.point_count(),
                v.zoom(),
                start.elapsed().as_secs_f64() * 1e3,
                f.point_count()
            );
        }
    }
}
