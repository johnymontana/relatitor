//! Region shading (#96): known counts from the actual embedded outlines and
//! a controlled coastline for boundary, hole and near-miss checks.
mod support;
use relatitor_core::{
    basemap::{
        Feature, Kind, Layer, Tier,
        outline::{DrawTier, decode},
        projection::LonLat,
        regions::{Assigned, Index, Level, Tally, band},
    },
    engine::RelateEngine,
    explore::{
        filter::{AreaFilter, Filter, Output, PlaceWeight, compile},
        map::{MapStatements, load_with_regions},
    },
    session::{Location, RunOptions, Session},
};
use std::sync::{Arc, OnceLock};

fn index(level: Level) -> Option<Arc<Index>> {
    static TIER: OnceLock<Arc<DrawTier>> = OnceLock::new();
    let tier = TIER.get_or_init(|| {
        Arc::new(decode(include_bytes!("../../../assets/basemap/tier-c.rbt")).unwrap())
    });
    Index::new(tier.clone(), level).map(Arc::new)
}

#[test]
fn country_counts_are_independent_of_the_display_cap_and_a_click_filters_the_table() {
    let Some(path) = support::fixture_rl("typed") else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let options = RunOptions::background();
    let mut filter = Filter::label("Place");
    let mut statements = MapStatements::new(&filter, "location", &PlaceWeight::Degree, 2).unwrap();
    statements
        .shade(&filter, "location", Level::Country)
        .unwrap();
    let result = load_with_regions(&session, statements, options, index)
        .wait()
        .unwrap();
    assert_eq!(result.places.len(), 2);
    let shade = result.shading.unwrap();
    assert_eq!((shade.total, shade.unassigned), (8, 0));
    for (lon, lat, name) in [
        (-8., 39.5, "Portugal"),
        (37., 0., "Kenya"),
        (139.7, 35.75, "Japan"),
        (133., -25., "Australia"),
        (-47., -15., "Brazil"),
        (-19., 65., "Iceland"),
        (-120., 55., "Canada"),
        (75., 20., "India"),
    ] {
        let id = shade
            .hit(LonLat::new(lon, lat))
            .unwrap_or_else(|| panic!("missing {name}"));
        let region = shade.region(id).unwrap();
        assert_eq!(region.name(), name);
        assert_eq!(shade.count(id).unwrap().total, 1, "{name}");
        if name == "Japan" {
            filter.area = Some(AreaFilter::Region {
                property: "location".into(),
                region,
            });
        }
    }
    let compiled = compile(&filter, &Output::Count).unwrap();
    let result = compiled.read(&session, options).wait().unwrap();
    assert_eq!(result.rows[0][0], relatitor_core::result::Value::Integer(1));

    let states = index(Level::State).unwrap();
    let state = states.assign(LonLat::new(-104.99, 39.74)).unwrap();
    assert_eq!(states.name(state.feature), "Colorado");
}

#[test]
fn coastline_hole_and_shared_border_assign_each_point_once() {
    let square = |x: f64, y: f64, size: f64| {
        vec![[x, y], [x + size, y], [x + size, y + size], [x, y + size]]
    };
    let feature = |name: &str, parts| Feature {
        name: Some(name.into()),
        parts,
        bbox: [0.; 4],
        min_zoom: 0.,
    };
    let layer = Layer {
        name: "countries".into(),
        kind: Kind::Polygon,
        features: vec![
            feature("West", vec![square(0., 0., 2.), square(0.5, 0.5, 1.)]),
            feature("East", vec![square(2., 0., 2.)]),
        ],
    };
    let tier = DrawTier {
        tier: Tier {
            layers: vec![layer],
        },
        ..Default::default()
    };
    let index = Arc::new(Index::new(Arc::new(tier), Level::Country).unwrap());
    let point = |x, y| LonLat::new(x, y);
    assert_eq!(
        index.assign(point(2., 0.9)),
        Some(Assigned {
            feature: 0,
            near: false
        })
    );
    assert_eq!(
        index.assign(point(2.001, 1.)),
        Some(Assigned {
            feature: 1,
            near: false
        })
    );
    assert!(index.assign(point(1., 1.)).is_none());
    let mut tally = Tally::new(index);
    for p in [
        point(0.1, 0.1),
        point(-0.02, 1.),
        point(-0.08, 1.),
        point(2.2, 1.),
    ] {
        tally.add(p)
    }
    let shaded = tally.finish();
    assert_eq!((shaded.total, shaded.near, shaded.unassigned), (4, 1, 1));
    let west = shaded.count(0).unwrap();
    assert_eq!((west.total, west.near), (2, 1));
    assert!(shaded.region(0).unwrap().contains(point(-0.02, 1.)));
    assert_eq!(
        [0, 1, 4, 5, 19, 20, 99, 100].map(band),
        [0, 1, 1, 2, 2, 3, 3, 4]
    );
}

#[test]
fn the_last_page_contributes_to_the_count_after_a_region_click() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("coastal");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        let mut conn = db.connect().unwrap();
        conn.query("UNWIND range(1,2050) AS i CREATE (:Place {name:'inside',location:point({longitude:37.0,latitude:0.0})})").unwrap();
        conn.query(
            "CREATE (:Place {name:'outside',location:point({longitude:-8.0,latitude:39.5})})",
        )
        .unwrap();
        db.checkpoint().unwrap();
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let mut filter = Filter::label("Place");
    let world = Tally::new(index(Level::Country).unwrap()).finish();
    let kenya = world.hit(LonLat::new(37., 0.)).unwrap();
    filter.area = Some(AreaFilter::Region {
        property: "location".into(),
        region: world.region(kenya).unwrap(),
    });
    let statements = MapStatements::for_lens(
        &filter,
        "location",
        &PlaceWeight::Degree,
        Some(Level::Country),
    )
    .unwrap();
    let result = load_with_regions(&session, statements, RunOptions::background(), index)
        .wait()
        .unwrap();
    let shade = result.shading.unwrap();
    assert_eq!(shade.total, 2050);
    assert_eq!(shade.count(kenya).unwrap().total, 2050);
}

#[test]
fn primary_and_alternate_area_names_resolve_to_the_expected_labels() {
    use relatitor_core::basemap::names::match_places;
    let at = LonLat::new(-84., 33.);
    let hits = match_places(
        [
            ("1", "United States", at),
            ("2", "Georgia", at),
            ("3", "Colorado", at),
            ("4", "Unknown", at),
            ("5", "United States of America", at),
            ("6", "Deutschland", at),
        ],
        index,
    );
    assert_eq!(hits.len(), 5);
    assert_eq!(hits["1"].level, Level::Country);
    assert_eq!(hits["1"].name, "United States of America");
    assert!(hits["1"].alternate && !hits["5"].alternate);
    assert_eq!(hits["1"].label, hits["5"].label);
    assert_ne!(hits["1"].label, at);
    assert!(hits["1"].conflict.is_none());
    assert_eq!(
        hits["2"].level,
        Level::Country,
        "country before a same-named state"
    );
    assert_eq!(hits["2"].conflict.as_ref().unwrap().stored, at);
    assert_eq!(hits["3"].level, Level::State);
    assert_eq!(
        hits["3"].conflict.as_ref().unwrap().country.as_deref(),
        Some("United States of America")
    );
    assert_eq!(hits["6"].name, "Germany");
}

#[test]
fn every_pinned_alias_group_names_its_tier_c_outline() {
    let countries = index(Level::Country).unwrap();
    let states = index(Level::State).unwrap();
    for row in include_str!("../../../assets/basemap/aliases.tsv").lines() {
        let mut fields = row.split('\t');
        let layer = match fields.next().unwrap() {
            "countries" => &countries,
            "admin1" => &states,
            _ => panic!("unexpected alias layer"),
        };
        let feature = fields.next().unwrap().parse().unwrap();
        assert_eq!(layer.name(feature), fields.next().unwrap());
    }
}

#[test]
fn matching_never_modifies_the_input_bundle() {
    let Some(source) = support::fixture_rl("typed") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("places.rl");
    let before = std::fs::read(source).unwrap();
    std::fs::write(&path, &before).unwrap();
    {
        let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
        let statements = MapStatements::for_lens(
            &Filter::label("Place"),
            "location",
            &PlaceWeight::Degree,
            None,
        )
        .unwrap();
        let result = load_with_regions(&session, statements, RunOptions::background(), index)
            .wait()
            .unwrap();
        let place = result
            .places
            .iter()
            .find(|p| p.caption == "Nairobi")
            .unwrap();
        assert_eq!(result.matches[&place.id].name, "Nairobi");
    }
    assert!(
        std::fs::read(&path).unwrap() == before,
        "the source bundle changed"
    );
}
