//! The basemap's geometry ready to draw, cached per tier and integer zoom,
//! and the frame of it a view shows.
//!
//! [`build`] projects a decoded tier ([`DrawTier`]) to world pixels at an
//! integer zoom (the world [`TILE`] × 2^zoom pixels wide), keeps only the
//! features that can show below the next integer zoom, and simplifies every
//! line and ring in those pixels ([`super::simplify`]). It is slow (tier C
//! holds two million points) and runs off the UI thread; the result is kept
//! while the zoom stays in the same integer step.
//!
//! [`frame`] is the cheap part, run at every paint: it scales the cached
//! geometry to the view's zoom (by 2^(zoom − cache zoom)), moves it to the
//! view's centre, culls each world copy to the view, clips what is left to a
//! rectangle a little larger than the view, and returns the lines in view
//! pixels, layer by layer in drawing order. Clipping keeps the cost of a
//! frame bounded by what is on screen: at zoom 8 a coast such as Canada's
//! has far more points off screen than on.
//!
//! The geometry knows nothing of colours: the app reads those from the theme
//! at paint, so a theme change repaints without a rebuild.

use super::cull::{WorldRect, world_copies};
use super::labels::label_point;
use super::model::{Kind, Layer};
use super::outline::{DrawTier, Outline};
use super::projection::{LonLat, project};
use super::simplify::{simplify_ring, simplify_screen};
use super::tiers::{TIER_C_FROM_ZOOM, TierId, shows_from};
use super::viewport::{TILE, Viewport};

/// How close two kept vertices may be, in pixels at the cache's zoom. Drawn at
/// up to twice that zoom's scale, they stay within a pixel of each other.
pub const SIMPLIFY_PX: f64 = 0.5;
/// How far beyond the view's edges lines are kept, in pixels, so that a
/// stroke's width and joins do not show at the edge.
pub const CLIP_MARGIN_PX: f64 = 8.;
/// Roads whose `min_zoom` is below this are major roads, drawn stronger.
pub const MAJOR_ROAD_BELOW: f32 = 5.0;
/// Country names show below this zoom; from tier C the places take over.
pub const COUNTRY_LABELS_BELOW: f64 = TIER_C_FROM_ZOOM;

/// A layer of the basemap as it is drawn, bottom to top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayerRole {
    /// The countries, filled: the land.
    Land,
    /// Lakes, filled with the sea's colour.
    Lakes,
    Rivers,
    /// County lines (the United States only), from tier C.
    Admin2,
    /// State and province lines.
    Admin1,
    /// Country borders and coasts.
    Admin0,
    MinorRoads,
    MajorRoads,
}

impl LayerRole {
    /// Every layer, in drawing order.
    pub const ORDER: [LayerRole; 8] = [
        LayerRole::Land,
        LayerRole::Lakes,
        LayerRole::Rivers,
        LayerRole::Admin2,
        LayerRole::Admin1,
        LayerRole::Admin0,
        LayerRole::MinorRoads,
        LayerRole::MajorRoads,
    ];

    /// Whether the layer is filled (polygons) rather than stroked (lines).
    pub fn is_fill(self) -> bool {
        matches!(self, LayerRole::Land | LayerRole::Lakes)
    }
}

/// One feature's lines or rings in world pixels at the cache's zoom.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// The zoom from which it shows (roads held to zoom 5).
    pub shows_from: f32,
    /// `[min x, min y, max x, max y]` in world pixels.
    pub bbox: [f32; 4],
    pub parts: Vec<Vec<[f32; 2]>>,
}

/// One layer's shapes.
#[derive(Debug, Clone, PartialEq)]
pub struct GeoLayer {
    pub role: LayerRole,
    pub shapes: Vec<Shape>,
}

/// A labelled point: a populated place, or where a country's name goes.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelPoint {
    pub name: String,
    /// The position in world pixels.
    pub at: [f32; 2],
    pub min_zoom: f32,
    /// For a country, the width of its largest part's box in world pixels:
    /// its name shows only where it fits.
    pub span: f32,
}

/// A tier's geometry at one integer zoom.
#[derive(Debug, Clone, PartialEq)]
pub struct ZoomGeometry {
    pub tier: TierId,
    pub zoom: i32,
    /// The world's width in pixels at `zoom`.
    pub world_size: f64,
    /// In drawing order; a layer the tier lacks is absent.
    pub layers: Vec<GeoLayer>,
    pub places: Vec<LabelPoint>,
    pub countries: Vec<LabelPoint>,
}

impl ZoomGeometry {
    /// The number of points kept, over every layer.
    pub fn point_count(&self) -> usize {
        self.layers
            .iter()
            .flat_map(|l| &l.shapes)
            .flat_map(|s| &s.parts)
            .map(Vec::len)
            .sum()
    }

    pub fn layer(&self, role: LayerRole) -> Option<&GeoLayer> {
        self.layers.iter().find(|l| l.role == role)
    }
}

/// The integer zoom whose cache serves `zoom`.
pub fn cache_zoom(zoom: f64) -> i32 {
    if zoom.is_finite() {
        zoom.floor().clamp(0., 30.) as i32
    } else {
        0
    }
}

/// `[longitude, latitude]` in world pixels for a world `world_size` wide.
fn to_world_px(p: [f64; 2], world_size: f64) -> [f64; 2] {
    let w = project(LonLat::new(p[0], p[1]));
    [w.x * world_size, w.y * world_size]
}

fn bbox_f32(parts: &[Vec<[f32; 2]>]) -> [f32; 4] {
    let mut b = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for p in parts.iter().flatten() {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    b
}

fn narrow(points: Vec<[f64; 2]>) -> Vec<[f32; 2]> {
    points
        .into_iter()
        .map(|p| [p[0] as f32, p[1] as f32])
        .collect()
}

/// A shape from parts in degrees, projected and simplified, or `None` when
/// nothing of it is left.
pub(super) fn shape(
    parts: &[Vec<[f64; 2]>],
    closed: bool,
    shows_from: f32,
    world_size: f64,
) -> Option<Shape> {
    let mut out = Vec::new();
    for part in parts {
        let px: Vec<[f64; 2]> = part.iter().map(|&p| to_world_px(p, world_size)).collect();
        if closed {
            if let Some(ring) = simplify_ring(&px, SIMPLIFY_PX) {
                out.push(narrow(ring));
            }
        } else if px.len() >= 2 {
            out.push(narrow(simplify_screen(&px, SIMPLIFY_PX)));
        }
    }
    if out.is_empty() {
        return None;
    }
    Some(Shape {
        shows_from,
        bbox: bbox_f32(&out),
        parts: out,
    })
}

/// The shapes of `layer` that can show below `below_zoom`, optionally only
/// those `keep` accepts.
fn layer_shapes(
    layer: &Layer,
    world_size: f64,
    below_zoom: f32,
    keep: impl Fn(f32) -> bool,
) -> Vec<Shape> {
    let closed = layer.kind == Kind::Polygon;
    layer
        .features
        .iter()
        .filter_map(|f| {
            let from = shows_from(&layer.name, f.min_zoom);
            if from >= below_zoom || !keep(f.min_zoom) {
                return None;
            }
            shape(&f.parts, closed, from, world_size)
        })
        .collect()
}

fn outline_shapes(lines: &[Outline], world_size: f64, below_zoom: f32) -> Vec<Shape> {
    lines
        .iter()
        .filter(|o| o.min_zoom < below_zoom)
        .filter_map(|o| {
            shape(
                std::slice::from_ref(&o.points),
                false,
                o.min_zoom,
                world_size,
            )
        })
        .collect()
}

/// Projects and simplifies `draw` (tier `tier`) for drawing at integer zoom
/// `zoom` up to below `zoom + 1`.
pub fn build(draw: &DrawTier, tier: TierId, zoom: i32) -> ZoomGeometry {
    let world_size = TILE * f64::from(zoom).exp2();
    let below = zoom as f32 + 1.;
    let tier_data = &draw.tier;
    let mut layers = Vec::new();
    let mut push = |role: LayerRole, shapes: Vec<Shape>| {
        if !shapes.is_empty() {
            layers.push(GeoLayer { role, shapes });
        }
    };
    let all = |_: f32| true;
    for role in LayerRole::ORDER {
        let shapes = match role {
            LayerRole::Land => tier_data
                .layer("countries")
                .map(|l| layer_shapes(l, world_size, below, all)),
            LayerRole::Lakes => tier_data
                .layer("lakes")
                .map(|l| layer_shapes(l, world_size, below, all)),
            LayerRole::Rivers => tier_data
                .layer("rivers")
                .map(|l| layer_shapes(l, world_size, below, all)),
            LayerRole::Admin2 => Some(outline_shapes(&draw.admin2, world_size, below)),
            LayerRole::Admin1 => tier_data
                .layer("admin1_lines")
                .map(|l| layer_shapes(l, world_size, below, all)),
            LayerRole::Admin0 => Some(outline_shapes(&draw.admin0, world_size, below)),
            LayerRole::MinorRoads => tier_data
                .layer("roads")
                .map(|l| layer_shapes(l, world_size, below, |mz| mz >= MAJOR_ROAD_BELOW)),
            LayerRole::MajorRoads => tier_data
                .layer("roads")
                .map(|l| layer_shapes(l, world_size, below, |mz| mz < MAJOR_ROAD_BELOW)),
        };
        push(role, shapes.unwrap_or_default());
    }
    let places = tier_data
        .layer("places")
        .map(|l| {
            l.features
                .iter()
                .filter(|f| f.min_zoom < below)
                .filter_map(|f| {
                    let p = f.parts.first()?.first()?;
                    let at = to_world_px(*p, world_size);
                    Some(LabelPoint {
                        name: f.name.clone()?,
                        at: [at[0] as f32, at[1] as f32],
                        min_zoom: f.min_zoom,
                        span: 0.,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let countries = if f64::from(zoom) < COUNTRY_LABELS_BELOW {
        tier_data
            .layer("countries")
            .map(|l| {
                l.features
                    .iter()
                    .filter(|f| f.min_zoom < below)
                    .filter_map(|f| {
                        let at = label_point(&f.parts)?;
                        let largest = f.parts.iter().max_by(|a, b| {
                            super::labels::ring_area(a)
                                .abs()
                                .total_cmp(&super::labels::ring_area(b).abs())
                        })?;
                        let b = super::model::bbox_of(std::slice::from_ref(largest));
                        let span = (b[2] - b[0]) / 360. * world_size;
                        let px = to_world_px(at, world_size);
                        Some(LabelPoint {
                            name: f.name.clone()?,
                            at: [px[0] as f32, px[1] as f32],
                            min_zoom: f.min_zoom,
                            span: span as f32,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    ZoomGeometry {
        tier,
        zoom,
        world_size,
        layers,
        places,
        countries,
    }
}

/// How cached world pixels map to view pixels for one viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToScreen {
    /// View pixels per cached pixel: 2^(zoom − cache zoom).
    pub scale: f64,
    /// The view x of cached x 0 on copy 0.
    pub dx: f64,
    pub dy: f64,
    /// The world's width in view pixels: one copy to the next.
    pub copy_width: f64,
}

impl ToScreen {
    pub fn new(cache_world_size: f64, viewport: &Viewport) -> Self {
        let world = viewport.world_size();
        let centre = viewport.center();
        Self {
            scale: world / cache_world_size,
            dx: viewport.width() / 2. - centre.x * world,
            dy: viewport.height() / 2. - centre.y * world,
            copy_width: world,
        }
    }

    /// Cached point `p` on copy `copy`, in view pixels.
    pub fn apply(&self, p: [f32; 2], copy: i32) -> [f64; 2] {
        [
            f64::from(p[0]) * self.scale + self.dx + f64::from(copy) * self.copy_width,
            f64::from(p[1]) * self.scale + self.dy,
        ]
    }

    /// Whether a cached box shows within `rect` (`[left, top, right, bottom]`
    /// in view pixels) on copy `copy`.
    pub fn box_in(&self, bbox: [f32; 4], copy: i32, rect: [f64; 4]) -> bool {
        let a = self.apply([bbox[0], bbox[1]], copy);
        let b = self.apply([bbox[2], bbox[3]], copy);
        a[0] <= rect[2] && b[0] >= rect[0] && a[1] <= rect[3] && b[1] >= rect[1]
    }
}

/// Which side of the clip rectangle an edge clips against.
#[derive(Clone, Copy)]
enum Edge {
    Left(f64),
    Top(f64),
    Right(f64),
    Bottom(f64),
}

impl Edge {
    fn inside(self, p: [f64; 2]) -> bool {
        match self {
            Edge::Left(x) => p[0] >= x,
            Edge::Top(y) => p[1] >= y,
            Edge::Right(x) => p[0] <= x,
            Edge::Bottom(y) => p[1] <= y,
        }
    }

    fn cross(self, a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
        let along_x = |x: f64| {
            let t = (x - a[0]) / (b[0] - a[0]);
            [x, a[1] + t * (b[1] - a[1])]
        };
        let along_y = |y: f64| {
            let t = (y - a[1]) / (b[1] - a[1]);
            [a[0] + t * (b[0] - a[0]), y]
        };
        match self {
            Edge::Left(x) | Edge::Right(x) => along_x(x),
            Edge::Top(y) | Edge::Bottom(y) => along_y(y),
        }
    }
}

/// A ring clipped to `rect` (`[left, top, right, bottom]`), by
/// Sutherland–Hodgman: the part inside, with edges along the rectangle where
/// the ring was cut. `None` when nothing is inside. Good for filling; the
/// edges it adds along the rectangle are not meant to be stroked.
pub fn clip_ring(ring: &[[f64; 2]], rect: [f64; 4]) -> Option<Vec<[f64; 2]>> {
    let mut points = ring.to_vec();
    for edge in [
        Edge::Left(rect[0]),
        Edge::Top(rect[1]),
        Edge::Right(rect[2]),
        Edge::Bottom(rect[3]),
    ] {
        if points.is_empty() {
            return None;
        }
        let input = std::mem::take(&mut points);
        let mut previous = input[input.len() - 1];
        for &current in &input {
            match (edge.inside(previous), edge.inside(current)) {
                (true, true) => points.push(current),
                (true, false) => points.push(edge.cross(previous, current)),
                (false, true) => {
                    points.push(edge.cross(previous, current));
                    points.push(current);
                }
                (false, false) => {}
            }
            previous = current;
        }
    }
    (points.len() >= 3).then_some(points)
}

/// A line clipped to `rect`: the runs of segments that touch it. A segment is
/// kept whole when its box meets the rectangle, which is enough to keep paths
/// short without cutting segments.
pub fn clip_line(line: &[[f64; 2]], rect: [f64; 4]) -> Vec<Vec<[f64; 2]>> {
    let mut runs = Vec::new();
    let mut run: Vec<[f64; 2]> = Vec::new();
    for pair in line.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let meets = a[0].min(b[0]) <= rect[2]
            && a[0].max(b[0]) >= rect[0]
            && a[1].min(b[1]) <= rect[3]
            && a[1].max(b[1]) >= rect[1];
        if meets {
            if run.is_empty() {
                run.push(a);
            }
            run.push(b);
        } else if !run.is_empty() {
            runs.push(std::mem::take(&mut run));
        }
    }
    if run.len() >= 2 {
        runs.push(run);
    }
    runs
}

/// One layer of a frame: rings to fill or lines to stroke, in view pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameLayer {
    pub role: LayerRole,
    pub parts: Vec<Vec<[f64; 2]>>,
    /// For lakes, their shores as lines to stroke (the filled rings are
    /// clipped to the view, so they cannot be stroked themselves).
    pub outline: Vec<Vec<[f64; 2]>>,
    /// How many shapes were in view, over every copy.
    pub shapes: usize,
}

/// A labelled point in view.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameLabel {
    pub name: String,
    /// The position in view pixels.
    pub at: [f64; 2],
    pub min_zoom: f32,
    /// For a country, the width of its largest part in view pixels.
    pub span: f64,
}

/// What a view shows of the cached geometry: layers in drawing order, then the
/// places and country names in view.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Frame {
    pub layers: Vec<FrameLayer>,
    pub places: Vec<FrameLabel>,
    pub countries: Vec<FrameLabel>,
}

impl Frame {
    pub fn layer(&self, role: LayerRole) -> Option<&FrameLayer> {
        self.layers.iter().find(|l| l.role == role)
    }

    /// The number of points in every layer.
    pub fn point_count(&self) -> usize {
        self.layers
            .iter()
            .flat_map(|l| &l.parts)
            .map(Vec::len)
            .sum()
    }
}

/// The frame `viewport` shows of `geometry`, at the viewport's own zoom.
pub fn frame(geometry: &ZoomGeometry, viewport: &Viewport) -> Frame {
    let zoom = viewport.zoom();
    let to = ToScreen::new(geometry.world_size, viewport);
    let m = CLIP_MARGIN_PX;
    let rect = [-m, -m, viewport.width() + m, viewport.height() + m];
    let copies = world_copies(&WorldRect::of_view(viewport, m));
    let mut layers = Vec::new();
    for layer in &geometry.layers {
        let mut parts = Vec::new();
        let mut outline = Vec::new();
        let mut shapes = 0;
        for copy in copies.clone() {
            for shape in &layer.shapes {
                if f64::from(shape.shows_from) > zoom || !to.box_in(shape.bbox, copy, rect) {
                    continue;
                }
                shapes += 1;
                for part in &shape.parts {
                    let screen: Vec<[f64; 2]> = part.iter().map(|&p| to.apply(p, copy)).collect();
                    if layer.role.is_fill() {
                        parts.extend(clip_ring(&screen, rect));
                        if layer.role == LayerRole::Lakes {
                            outline.extend(clip_line(&screen, rect));
                        }
                    } else {
                        parts.extend(clip_line(&screen, rect));
                    }
                }
            }
        }
        if !parts.is_empty() {
            layers.push(FrameLayer {
                role: layer.role,
                parts,
                outline,
                shapes,
            });
        }
    }
    let in_view =
        |p: [f64; 2]| p[0] >= 0. && p[0] <= rect[2] - m && p[1] >= 0. && p[1] <= rect[3] - m;
    let labels = |points: &[LabelPoint]| {
        let mut out = Vec::new();
        for copy in copies.clone() {
            for point in points {
                if f64::from(point.min_zoom) > zoom {
                    continue;
                }
                let at = to.apply(point.at, copy);
                if in_view(at) {
                    out.push(FrameLabel {
                        name: point.name.clone(),
                        at,
                        min_zoom: point.min_zoom,
                        span: f64::from(point.span) * to.scale,
                    });
                }
            }
        }
        out
    };
    let countries = if zoom < COUNTRY_LABELS_BELOW {
        labels(&geometry.countries)
    } else {
        Vec::new()
    };
    Frame {
        layers,
        places: labels(&geometry.places),
        countries,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basemap::model::{Feature, Tier, bbox_of};

    fn feature(parts: Vec<Vec<[f64; 2]>>, min_zoom: f32, name: Option<&str>) -> Feature {
        Feature {
            bbox: bbox_of(&parts),
            parts,
            min_zoom,
            name: name.map(str::to_owned),
        }
    }

    fn square(west: f64, south: f64, size: f64) -> Vec<[f64; 2]> {
        vec![
            [west, south],
            [west + size, south],
            [west + size, south + size],
            [west, south + size],
            [west, south],
        ]
    }

    fn sample() -> DrawTier {
        DrawTier {
            tier: Tier {
                layers: vec![
                    Layer {
                        name: "countries".into(),
                        kind: Kind::Polygon,
                        features: vec![
                            feature(vec![square(-10., 36., 8.)], 0., Some("Iberia")),
                            feature(vec![square(170., -20., 10.)], 0., Some("Fiji")),
                            feature(vec![square(0., 0., 0.001)], 0., Some("Speck")),
                        ],
                    },
                    Layer {
                        name: "roads".into(),
                        kind: Kind::Line,
                        features: vec![
                            feature(vec![vec![[-9., 38.], [-3., 40.]]], 3., None),
                            feature(vec![vec![[-8., 37.], [-4., 39.]]], 6., None),
                        ],
                    },
                    Layer {
                        name: "places".into(),
                        kind: Kind::Point,
                        features: vec![
                            feature(vec![vec![[-3.7, 40.4]]], 2., Some("Madrid")),
                            feature(vec![vec![[-8.6, 41.1]]], 5., Some("Porto")),
                        ],
                    },
                ],
            },
            admin0: Vec::new(),
            admin2: Vec::new(),
        }
    }

    #[test]
    fn the_cache_zoom_is_the_integer_below() {
        assert_eq!(cache_zoom(0.), 0);
        assert_eq!(cache_zoom(2.99), 2);
        assert_eq!(cache_zoom(6.), 6);
        assert_eq!(cache_zoom(-1.), 0);
        assert_eq!(cache_zoom(f64::NAN), 0);
    }

    #[test]
    fn build_keeps_what_shows_below_the_next_zoom() {
        let draw = sample();
        let g = build(&draw, TierId::B, 4);
        assert_eq!(g.world_size, 4096.);
        // A country smaller than a pixel is dropped.
        assert_eq!(g.layer(LayerRole::Land).unwrap().shapes.len(), 2);
        // Roads are held to zoom 5, so at zoom 4 none can show before zoom 5.
        assert!(g.layer(LayerRole::MajorRoads).is_none());
        let g5 = build(&draw, TierId::B, 5);
        let major = g5.layer(LayerRole::MajorRoads).unwrap();
        assert_eq!(major.shapes.len(), 1);
        assert_eq!(major.shapes[0].shows_from, 5.);
        assert!(g5.layer(LayerRole::MinorRoads).is_none());
        let g6 = build(&draw, TierId::C, 6);
        assert_eq!(g6.layer(LayerRole::MinorRoads).unwrap().shapes.len(), 1);
        // Places below the next zoom; countries only below tier C.
        assert_eq!(g.places.len(), 1);
        assert_eq!(g5.places.len(), 2);
        assert_eq!(g.countries.len(), 3);
        assert!(g6.countries.is_empty());
    }

    #[test]
    fn a_frame_shows_only_what_is_in_view() {
        let draw = sample();
        let mut v = Viewport::new(640., 360.);
        v.fit(
            crate::basemap::projection::GeoBox::new(-20., 25., 20., 55.),
            0.,
        );
        let g = build(&draw, TierId::B, cache_zoom(v.zoom()));
        let f = frame(&g, &v);
        let land = f.layer(LayerRole::Land).unwrap();
        // Iberia, not Fiji on the far side of the world.
        assert_eq!(land.shapes, 1);
        for p in land.parts.iter().flatten() {
            assert!(p[0] >= -CLIP_MARGIN_PX - 1e-9 && p[0] <= 640. + CLIP_MARGIN_PX + 1e-9);
            assert!(p[1] >= -CLIP_MARGIN_PX - 1e-9 && p[1] <= 360. + CLIP_MARGIN_PX + 1e-9);
        }
        // Madrid shows; Porto's min_zoom is above this zoom.
        assert!(v.zoom() < 5.);
        assert_eq!(
            f.places.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["Madrid"]
        );
        let madrid = v.lonlat_to_screen(LonLat::new(-3.7, 40.4));
        let at = f.places[0].at;
        assert!((at[0] - madrid.x).abs() < 0.01 && (at[1] - madrid.y).abs() < 0.01);
    }

    #[test]
    fn a_frame_scales_the_cache_to_the_view_zoom() {
        let draw = sample();
        let mut v = Viewport::new(640., 360.);
        v.fit(
            crate::basemap::projection::GeoBox::new(-10., 36., -2., 44.),
            0.,
        );
        v.zoom_about(320., 180., 0.6);
        // A cache from the integer zoom below, and one from further below
        // (it lacks what shows from later zooms, but what it has is in place).
        for zoom in [cache_zoom(v.zoom()), 2] {
            let g = build(&draw, TierId::B, zoom);
            let f = frame(&g, &v);
            let madrid = v.lonlat_to_screen(LonLat::new(-3.7, 40.4));
            let at = f.places[0].at;
            assert!(
                (at[0] - madrid.x).abs() < 0.05 && (at[1] - madrid.y).abs() < 0.05,
                "{at:?} {madrid:?} at cache zoom {zoom}"
            );
        }
    }

    #[test]
    fn every_copy_of_the_world_in_view_is_drawn() {
        let draw = sample();
        // A wide view at the smallest zoom shows the world and parts of its
        // neighbours.
        let v = Viewport::new(1000., 360.);
        let g = build(&draw, TierId::A, cache_zoom(v.zoom()));
        let f = frame(&g, &v);
        let land = f.layer(LayerRole::Land).unwrap();
        // Iberia on the middle copy, Fiji on the middle copy and on the
        // western copy, whose east edge shows at the left.
        assert!(land.shapes >= 3, "{}", land.shapes);
    }

    #[test]
    fn rings_clip_to_the_rectangle() {
        let ring = vec![[-10., -10.], [10., -10.], [10., 10.], [-10., 10.]];
        let clipped = clip_ring(&ring, [0., 0., 5., 5.]).unwrap();
        for p in &clipped {
            assert!(
                (0. ..=5.).contains(&p[0]) && (0. ..=5.).contains(&p[1]),
                "{p:?}"
            );
        }
        assert!((crate::basemap::labels::ring_area(&clipped).abs() - 25.).abs() < 1e-9);
        assert_eq!(clip_ring(&ring, [20., 20., 30., 30.]), None);
        // A ring inside comes back whole.
        let inside = vec![[1., 1.], [2., 1.], [2., 2.]];
        assert_eq!(clip_ring(&inside, [0., 0., 5., 5.]), Some(inside.clone()));
    }

    #[test]
    fn lines_keep_the_segments_that_touch_the_rectangle() {
        let line = vec![
            [-20., 0.],
            [-10., 0.],
            [1., 1.],
            [2., 2.],
            [20., 20.],
            [30., 30.],
        ];
        let runs = clip_line(&line, [0., 0., 5., 5.]);
        assert_eq!(runs, vec![vec![[-10., 0.], [1., 1.], [2., 2.], [20., 20.]]]);
        assert!(clip_line(&line, [100., 100., 101., 101.]).is_empty());
    }
}
