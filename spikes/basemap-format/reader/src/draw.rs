//! The drawing proxy. The app's map renderer does not exist yet (#48), so
//! "time to draw" is measured on this stand-in: Web Mercator projection,
//! viewport culling by feature bounding box, path building with tiny-skia,
//! and optionally rasterizing the paths with tiny-skia. GPUI will draw
//! differently; the proxy shows how much geometry a view touches and what
//! that costs on the CPU.
use std::f64::consts::PI;

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::model::{Kind, Tier};

pub const TILE: f64 = 256.0;
const MAX_LAT: f64 = 85.051_128_779_806_59;

#[derive(Debug, Clone, Copy)]
pub struct View {
    pub lon: f64,
    pub lat: f64,
    pub zoom: f64,
    pub width: u32,
    pub height: u32,
}

/// Web Mercator in world pixels at a zoom: x right, y down.
pub fn project(lon: f64, lat: f64, zoom: f64) -> [f64; 2] {
    let size = TILE * zoom.exp2();
    let lat = lat.clamp(-MAX_LAT, MAX_LAT).to_radians();
    let x = (lon + 180.0) / 360.0 * size;
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / PI) / 2.0 * size;
    [x, y]
}

pub fn unproject(x: f64, y: f64, zoom: f64) -> [f64; 2] {
    let size = TILE * zoom.exp2();
    let lon = x / size * 360.0 - 180.0;
    let n = PI - 2.0 * PI * y / size;
    let lat = n.sinh().atan().to_degrees();
    [lon, lat]
}

impl View {
    /// The view's bounds in degrees: [min lon, min lat, max lon, max lat].
    pub fn bounds(&self) -> [f64; 4] {
        let [cx, cy] = project(self.lon, self.lat, self.zoom);
        let (hw, hh) = (f64::from(self.width) / 2.0, f64::from(self.height) / 2.0);
        let [w, n] = unproject(cx - hw, cy - hh, self.zoom);
        let [e, s] = unproject(cx + hw, cy + hh, self.zoom);
        [w, s, e, n]
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub features: usize,
    pub vertices: usize,
    pub paths: usize,
}

/// Layers in drawing order (docs/design/basemap.md, "Drawing"), with how
/// each is drawn. Admin-1 polygons are for shading and are not drawn here.
const ORDER: &[(&str, bool)] = &[
    ("countries", true),
    ("lakes", true),
    ("rivers", false),
    ("admin2", false),
    ("admin1_lines", false),
    ("countries", false),
    ("roads", false),
    ("places", false),
];

fn intersects(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
}

/// Draws one view of a tier. With a pixmap the paths are rasterized into it;
/// without, they are only built.
pub fn draw(tier: &Tier, view: &View, mut pixmap: Option<&mut Pixmap>) -> Stats {
    let mut stats = Stats::default();
    let bounds = view.bounds();
    let [cx, cy] = project(view.lon, view.lat, view.zoom);
    let (ox, oy) = (
        cx - f64::from(view.width) / 2.0,
        cy - f64::from(view.height) / 2.0,
    );
    let size = TILE * view.zoom.exp2();
    let to_screen = |p: [f64; 2]| -> (f32, f32) {
        let lat = p[1].clamp(-MAX_LAT, MAX_LAT).to_radians();
        let x = (p[0] + 180.0) / 360.0 * size - ox;
        let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / PI) / 2.0 * size - oy;
        (x as f32, y as f32)
    };
    if let Some(pm) = pixmap.as_deref_mut() {
        pm.fill(Color::from_rgba8(214, 228, 240, 255));
    }
    for &(lname, fill) in ORDER {
        let Some(layer) = tier.layer(lname) else {
            continue;
        };
        if lname == "roads" && view.zoom < 5.0 {
            continue;
        }
        let mut pb = PathBuilder::new();
        for f in &layer.features {
            if f64::from(f.min_zoom) > view.zoom || !intersects(f.bbox, bounds) {
                continue;
            }
            stats.features += 1;
            for part in &f.parts {
                stats.vertices += part.len();
                match layer.kind {
                    Kind::Point => {
                        let (x, y) = to_screen(part[0]);
                        pb.push_circle(x, y, 2.0);
                    }
                    Kind::Line | Kind::Polygon => {
                        let mut it = part.iter();
                        let Some(&first) = it.next() else { continue };
                        let (x, y) = to_screen(first);
                        pb.move_to(x, y);
                        for &p in it {
                            let (x, y) = to_screen(p);
                            pb.line_to(x, y);
                        }
                        if layer.kind == Kind::Polygon {
                            pb.close();
                        }
                    }
                }
            }
        }
        let Some(path) = pb.finish() else { continue };
        stats.paths += 1;
        if let Some(pm) = pixmap.as_deref_mut() {
            let mut paint = Paint {
                anti_alias: true,
                ..Paint::default()
            };
            let (rgb, width) = match (lname, fill) {
                ("countries", true) => ([245, 242, 235], 0.0),
                ("lakes", _) => ([214, 228, 240], 0.0),
                ("rivers", _) => ([150, 190, 225], 0.8),
                ("admin2", _) => ([200, 200, 200], 0.5),
                ("admin1_lines", _) => ([170, 170, 170], 0.7),
                ("countries", false) => ([120, 120, 120], 1.0),
                ("roads", _) => ([230, 160, 90], 0.8),
                _ => ([60, 60, 60], 0.0),
            };
            paint.set_color_rgba8(rgb[0], rgb[1], rgb[2], 255);
            if fill || layer.kind == Kind::Point {
                pm.fill_path(
                    &path,
                    &paint,
                    FillRule::EvenOdd,
                    Transform::identity(),
                    None,
                );
            } else {
                let stroke = Stroke {
                    width,
                    ..Stroke::default()
                };
                pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Feature, Layer, bbox_of};

    #[test]
    fn projection_round_trips_and_has_known_points() {
        let [x, y] = project(0.0, 0.0, 0.0);
        assert!((x - 128.0).abs() < 1e-9 && (y - 128.0).abs() < 1e-9);
        let [x, y] = project(-180.0, MAX_LAT, 1.0);
        assert!(x.abs() < 1e-9 && y.abs() < 1e-6);
        let [lon, lat] = unproject(
            project(2.35, 48.85, 8.0)[0],
            project(2.35, 48.85, 8.0)[1],
            8.0,
        );
        assert!((lon - 2.35).abs() < 1e-9 && (lat - 48.85).abs() < 1e-9);
    }

    fn square(lon: f64, lat: f64, mz: f32) -> Feature {
        let parts = vec![vec![
            [lon, lat],
            [lon + 1.0, lat],
            [lon + 1.0, lat + 1.0],
            [lon, lat + 1.0],
            [lon, lat],
        ]];
        Feature {
            bbox: bbox_of(&parts),
            parts,
            min_zoom: mz,
            name: None,
        }
    }

    #[test]
    fn culls_by_viewport_and_min_zoom() {
        let tier = Tier {
            layers: vec![Layer {
                name: "countries".into(),
                kind: Kind::Polygon,
                features: vec![
                    square(0.0, 0.0, 0.0),
                    square(100.0, 0.0, 0.0),
                    square(0.5, 0.5, 9.0),
                ],
            }],
        };
        let view = View {
            lon: 0.5,
            lat: 0.5,
            zoom: 6.0,
            width: 400,
            height: 300,
        };
        let s = draw(&tier, &view, None);
        // Drawn twice (fill, then outline), only the first square each time.
        assert_eq!(s.features, 2);
        assert_eq!(s.vertices, 10);
        let mut pm = Pixmap::new(400, 300).unwrap();
        assert_eq!(draw(&tier, &view, Some(&mut pm)), s);
    }
}
