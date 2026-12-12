//! The spike's command line. Run from spikes/basemap-format/reader with
//! `cargo run --release -- <command>`; paths are relative to where it runs.
//!
//!   convert <topo.json> <out.rbt> <grid> [layer,layer,...]
//!   layer-sizes <topo.json> <grid> <layer,layer,...>
//!   bench <out dir> <runs> <layer,layer,...>
//!   render <tier.rbt> <out.png> <lon> <lat> <zoom>
//!   render-gaps <per-feature.json> <topology.json> <out.png> <lon> <lat> <zoom>
use std::error::Error;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use basemap_format_spike::draw::{self, View};
use basemap_format_spike::model::{Kind, Tier};
use basemap_format_spike::{geojson, rbt, topojson, write};
use flate2::read::GzDecoder;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

type Res<T> = Result<T, Box<dyn Error>>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("convert") if args.len() >= 4 => convert(&args[1], &args[2], &args[3], args.get(4)),
        Some("layer-sizes") if args.len() == 4 => layer_sizes(&args[1], &args[2], &args[3]),
        Some("bench") if args.len() == 4 => bench(&args[1], &args[2], &args[3]),
        Some("render") if args.len() == 6 => render(&args[1], &args[2], &args[3..6]),
        Some("render-gaps") if args.len() == 7 => {
            render_gaps(&args[1], &args[2], &args[3], &args[4..7])
        }
        _ => {
            eprintln!(
                "usage: convert <topo.json> <out.rbt> <grid> [layers] | layer-sizes <topo.json> <grid> <layers> | \
                 bench <out dir> <runs> <layers> | render <tier.rbt> <out.png> <lon> <lat> <zoom> | \
                 render-gaps <per-feature.json> <topology.json> <out.png> <lon> <lat> <zoom>"
            );
            std::process::exit(2);
        }
    };
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn list(s: &str) -> Vec<String> {
    s.split(',')
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .collect()
}

fn read_json(path: &str) -> Res<serde_json::Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn convert(input: &str, output: &str, grid: &str, layers: Option<&String>) -> Res<()> {
    let topo = read_json(input)?;
    let mut layers = layers.map(|l| list(l));
    if let Some(wanted) = &mut layers {
        // Skip layers this tier does not have (roads in A, counties in A, B).
        let objects = topo["objects"].as_object().ok_or("no objects")?;
        wanted.retain(|l| objects.contains_key(l));
    }
    let opts = write::Options {
        grid: grid.parse()?,
        layers,
    };
    let (bytes, report) = write::convert(&topo, &opts)?;
    fs::write(output, &bytes)?;
    println!(
        "{output}: {} bytes; strings {}, arcs {} ({} arcs, {} points)",
        report.total, report.header_and_strings, report.arcs, report.arc_count, report.point_count
    );
    for (name, n, b) in &report.layers {
        println!("  {name}: {n} features, {b} bytes of references and attributes");
    }
    Ok(())
}

/// For each layer: its size alone (with only the arcs it uses), and what it
/// adds to the others (the total minus the total without it).
fn layer_sizes(input: &str, grid: &str, layers: &str) -> Res<()> {
    let topo = read_json(input)?;
    let grid: f64 = grid.parse()?;
    let objects = topo["objects"].as_object().ok_or("no objects")?;
    let all: Vec<String> = list(layers)
        .into_iter()
        .filter(|l| objects.contains_key(l))
        .collect();
    let size = |ls: Vec<String>| -> Res<(usize, usize)> {
        let (b, _) = write::convert(
            &topo,
            &write::Options {
                grid,
                layers: Some(ls.clone()),
            },
        )?;
        Ok((b.len(), gz(&b)?.len()))
    };
    let (total, total_gz) = size(all.clone())?;
    println!("{input} at grid {grid}: all listed layers {total} bytes ({total_gz} gzipped)");
    println!("layer | alone | alone gz | adds to the rest | adds gz");
    for l in &all {
        let (alone, alone_gz) = size(vec![l.clone()])?;
        let rest: Vec<String> = all.iter().filter(|x| *x != l).cloned().collect();
        let (without, without_gz) = if rest.is_empty() { (0, 0) } else { size(rest)? };
        println!(
            "{l} | {alone} | {alone_gz} | {} | {}",
            total - without,
            total_gz as i64 - without_gz as i64
        );
    }
    Ok(())
}

fn gz(bytes: &[u8]) -> Res<Vec<u8>> {
    use std::io::Write;
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    e.write_all(bytes)?;
    Ok(e.finish()?)
}

fn gunzip(bytes: &[u8]) -> Res<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(bytes).read_to_end(&mut out)?;
    Ok(out)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Runs `f` `runs` times and returns the median in milliseconds and the last
/// result.
fn time<T>(runs: usize, mut f: impl FnMut() -> Res<T>) -> Res<(f64, T)> {
    let mut times = Vec::with_capacity(runs);
    let mut last = None;
    for _ in 0..runs {
        let t = Instant::now();
        let r = f()?;
        times.push(t.elapsed().as_secs_f64() * 1000.0);
        last = Some(r);
    }
    Ok((median(times), last.expect("runs > 0")))
}

fn load_geojson(dir: &Path, layers: &[String]) -> Res<Tier> {
    let mut files = Vec::new();
    for l in layers {
        let p = dir.join(format!("{l}.json.gz"));
        if p.exists() {
            files.push((l.clone(), gunzip(&fs::read(p)?)?));
        }
    }
    Ok(geojson::load(&files)?)
}

fn bench(out: &str, runs: &str, layers: &str) -> Res<()> {
    let out = PathBuf::from(out);
    let runs: usize = runs.parse()?;
    let layers = list(layers);
    println!(
        "Load: read the file(s), gunzip if .gz, decode into the common model. Median of {runs} runs, ms.\n"
    );
    println!("tier | candidate | bytes | load ms | vertices");
    println!("---|---|---|---|---");
    let mut tiers = Vec::new();
    for t in ["A", "B", "C"] {
        let geo_dir = out.join("geojson").join(t);
        let geo_bytes: u64 = layers
            .iter()
            .filter_map(|l| fs::metadata(geo_dir.join(format!("{l}.json.gz"))).ok())
            .map(|m| m.len())
            .sum();
        let (ms, tier) = time(runs, || load_geojson(&geo_dir, &layers))?;
        println!(
            "{t} | (a) GeoJSON, gzipped | {geo_bytes} | {ms:.1} | {}",
            tier.vertex_count()
        );

        for (label, file, zipped) in [
            (
                "(b) TopoJSON",
                out.join("topojson").join(format!("{t}.json")),
                false,
            ),
            (
                "(b) TopoJSON, gzipped",
                out.join("topojson").join(format!("{t}.json.gz")),
                true,
            ),
        ] {
            let bytes = fs::metadata(&file)?.len();
            let (ms, tier) = time(runs, || {
                let b = fs::read(&file)?;
                let b = if zipped { gunzip(&b)? } else { b };
                Ok(topojson::load(&b)?)
            })?;
            println!(
                "{t} | {label} | {bytes} | {ms:.1} | {}",
                tier.vertex_count()
            );
        }

        let file = out.join("rbt").join(format!("{t}.rbt"));
        let bytes = fs::metadata(&file)?.len();
        let (ms_topo, _) = time(runs, || Ok(rbt::read(&fs::read(&file)?)?))?;
        let (ms, tier) = time(runs, || Ok(rbt::load(&fs::read(&file)?)?))?;
        println!(
            "{t} | (c) RBT1 | {bytes} | {ms:.1} ({ms_topo:.1} to the topology, the rest joining arcs) | {}",
            tier.vertex_count()
        );
        let zfile = out.join("rbt").join(format!("{t}.rbt.gz"));
        let zbytes = fs::metadata(&zfile)?.len();
        let (ms, _) = time(runs, || Ok(rbt::load(&gunzip(&fs::read(&zfile)?)?)?))?;
        println!(
            "{t} | (c) RBT1, gzipped | {zbytes} | {ms:.1} | {}",
            tier.vertex_count()
        );
        tiers.push(tier);
    }

    let views = [
        (
            "world view, tier A",
            0usize,
            View {
                lon: 0.0,
                lat: 20.0,
                zoom: 2.5,
                width: 1440,
                height: 900,
            },
        ),
        (
            "zoom 8, New York, tier C",
            2,
            View {
                lon: -74.0,
                lat: 40.7,
                zoom: 8.0,
                width: 1440,
                height: 900,
            },
        ),
        (
            "zoom 8, Paris, tier C",
            2,
            View {
                lon: 2.35,
                lat: 48.85,
                zoom: 8.0,
                width: 1440,
                height: 900,
            },
        ),
        (
            "zoom 5, Europe, tier B",
            1,
            View {
                lon: 10.0,
                lat: 50.0,
                zoom: 5.0,
                width: 1440,
                height: 900,
            },
        ),
    ];
    println!(
        "\nDraw proxy, 1440 x 900 px, from the decoded model (the same for every format). Median of {runs} runs, ms.\n"
    );
    println!("view | features | vertices | project, cull, build paths | and rasterize (tiny-skia)");
    println!("---|---|---|---|---");
    for (label, ti, view) in views {
        let tier = &tiers[ti];
        let (ms_paths, stats) = time(runs, || Ok(draw::draw(tier, &view, None)))?;
        let mut pm = Pixmap::new(view.width, view.height).ok_or("pixmap")?;
        let (ms_raster, _) = time(runs, || Ok(draw::draw(tier, &view, Some(&mut pm))))?;
        println!(
            "{label} | {} | {} | {ms_paths:.2} | {ms_raster:.2}",
            stats.features, stats.vertices
        );
    }
    Ok(())
}

fn render(input: &str, output: &str, at: &[String]) -> Res<()> {
    let tier = rbt::load(&fs::read(input)?)?;
    let view = View {
        lon: at[0].parse()?,
        lat: at[1].parse()?,
        zoom: at[2].parse()?,
        width: 1440,
        height: 900,
    };
    let mut pm = Pixmap::new(view.width, view.height).ok_or("pixmap")?;
    let stats = draw::draw(&tier, &view, Some(&mut pm));
    pm.save_png(output)?;
    println!(
        "{output}: {} features, {} vertices",
        stats.features, stats.vertices
    );
    Ok(())
}

/// Two panels of one place: countries simplified per feature (left) and with
/// the topology step (right). Each country is filled half transparent, so an
/// overlap shows darker and a gap shows the white background.
fn render_gaps(per_feature: &str, topology: &str, output: &str, at: &[String]) -> Res<()> {
    let (w, h) = (720u32, 900u32);
    let view = View {
        lon: at[0].parse()?,
        lat: at[1].parse()?,
        zoom: at[2].parse()?,
        width: w,
        height: h,
    };
    let mut pm = Pixmap::new(w * 2, h).ok_or("pixmap")?;
    for (panel, file) in [per_feature, topology].into_iter().enumerate() {
        let layer = geojson::load_layer("countries", &fs::read(file)?)?;
        let mut half = Pixmap::new(w, h).ok_or("pixmap")?;
        half.fill(Color::WHITE);
        let [cx, cy] = draw::project(view.lon, view.lat, view.zoom);
        let (ox, oy) = (cx - f64::from(w) / 2.0, cy - f64::from(h) / 2.0);
        let mut fill = Paint::default();
        fill.set_color_rgba8(30, 90, 200, 110);
        let mut line = Paint::default();
        line.set_color_rgba8(20, 20, 20, 255);
        for f in layer
            .features
            .iter()
            .filter(|f| f.parts.iter().all(|p| p.len() > 2) && layer.kind == Kind::Polygon)
        {
            let mut pb = PathBuilder::new();
            for ring in &f.parts {
                for (i, p) in ring.iter().enumerate() {
                    let [x, y] = draw::project(p[0], p[1], view.zoom);
                    let (x, y) = ((x - ox) as f32, (y - oy) as f32);
                    if i == 0 {
                        pb.move_to(x, y)
                    } else {
                        pb.line_to(x, y)
                    }
                }
                pb.close();
            }
            if let Some(path) = pb.finish() {
                half.fill_path(&path, &fill, FillRule::EvenOdd, Transform::identity(), None);
                half.stroke_path(
                    &path,
                    &line,
                    &Stroke {
                        width: 0.6,
                        ..Stroke::default()
                    },
                    Transform::identity(),
                    None,
                );
            }
        }
        let x = i32::try_from(w as usize * panel)?;
        pm.draw_pixmap(
            x,
            0,
            half.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    let mut sep = PathBuilder::new();
    sep.move_to(w as f32, 0.0);
    sep.line_to(w as f32, h as f32);
    let mut red = Paint::default();
    red.set_color_rgba8(200, 0, 0, 255);
    if let Some(p) = sep.finish() {
        pm.stroke_path(
            &p,
            &red,
            &Stroke {
                width: 2.0,
                ..Stroke::default()
            },
            Transform::identity(),
            None,
        );
    }
    pm.save_png(output)?;
    println!("{output}: left per feature, right topology");
    Ok(())
}
