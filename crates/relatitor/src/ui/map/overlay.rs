//! The map's data layers: points, lines, areas and search shapes, kept in
//! longitudes and latitudes and projected again at every paint, so they stay
//! on their map coordinates through pan, zoom and resize.
//!
//! Colours are role tokens (ADR-0016): a label slot's fill (ADR-0017), the
//! selection colour or the neutral label fill. Areas and search shapes are a
//! wash of their colour under an outline; search shapes have a dashed outline,
//! so they read as a query and not as data.

use gpui::{
    BorderStyle, Bounds, PathBuilder, Pixels, Rgba, SharedString, Window, point, px, quad, size,
};
use relatitor_core::basemap::projection::{GeoBox, LonLat, circle_ring};
use relatitor_core::basemap::viewport::{ScreenPoint, Viewport};

use crate::theme::{Theme, with_alpha};

/// The radius of a point marker, in logical pixels.
pub const POINT_RADIUS: f32 = 5.;
/// The width of a line, and of an area's outline.
const LINE_WIDTH: f32 = 2.;
const OUTLINE_WIDTH: f32 = 1.5;
/// How strongly an area, and a search shape, is washed with its colour.
const AREA_WASH: f32 = 0.28;
const SEARCH_WASH: f32 = 0.12;
/// The dashes of a search shape's outline: on, off.
const SEARCH_DASH: [f32; 2] = [5., 4.];
/// How many points a search circle is drawn with.
const CIRCLE_SEGMENTS: usize = 72;

/// What a layer draws, in longitudes and latitudes (degrees).
#[derive(Debug, Clone, PartialEq)]
pub enum OverlayShape {
    /// A marker at each point.
    Points(Vec<LonLat>),
    /// A line through the points in order.
    Line(Vec<LonLat>),
    /// A filled area: an outer ring, then any holes.
    Area(Vec<Vec<LonLat>>),
    /// A search box, as a `WITHIN` box query would draw it.
    SearchBox(GeoBox),
    /// A search circle of `metres` around `centre`, as a distance query would
    /// draw it.
    SearchCircle { centre: LonLat, metres: f64 },
}

impl OverlayShape {
    /// Every position the shape covers, for fitting the view to it.
    pub fn extent(&self) -> Vec<LonLat> {
        match self {
            OverlayShape::Points(points) | OverlayShape::Line(points) => points.clone(),
            OverlayShape::Area(rings) => rings.iter().flatten().copied().collect(),
            OverlayShape::SearchBox(b) => {
                vec![LonLat::new(b.west, b.north), LonLat::new(b.east, b.south)]
            }
            OverlayShape::SearchCircle { centre, metres } => {
                circle_ring(*centre, *metres, CIRCLE_SEGMENTS)
            }
        }
    }
}

/// Which role colour a layer is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayColour {
    /// A label's colour slot, from 0 (ADR-0017). Slots past the eighth share
    /// the neutral.
    LabelSlot(u32),
    /// The selection colour.
    Selection,
    /// The neutral label colour, for context drawn under the data.
    Muted,
}

impl OverlayColour {
    /// The colour in `theme`.
    pub fn resolve(self, theme: &Theme) -> Rgba {
        match self {
            OverlayColour::LabelSlot(slot) => theme.label(slot as usize).fill,
            OverlayColour::Selection => theme.select,
            OverlayColour::Muted => theme.c_other,
        }
    }
}

/// One data layer: an id for the owner, a shape and a colour. Layers draw in
/// the order they are given, above the backdrop.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayLayer {
    pub id: SharedString,
    pub shape: OverlayShape,
    pub colour: OverlayColour,
}

impl OverlayLayer {
    pub fn new(id: impl Into<SharedString>, shape: OverlayShape, colour: OverlayColour) -> Self {
        Self {
            id: id.into(),
            shape,
            colour,
        }
    }
}

/// The box around every layer, the short way round; `None` with no layers.
pub fn overlays_box(layers: &[OverlayLayer]) -> Option<GeoBox> {
    GeoBox::around(layers.iter().flat_map(|layer| layer.shape.extent()))
}

/// The boxes, in view pixels, that the basemap's labels must keep off: every
/// point marker of every layer, on every copy of the world that shows it.
/// Lines, areas and search shapes are large and drawn translucent, so labels
/// may sit over them.
pub fn occupied_rects(layers: &[OverlayLayer], viewport: &Viewport) -> Vec<[f64; 4]> {
    let r = f64::from(POINT_RADIUS) + 1.5;
    let mut out = Vec::new();
    for layer in layers {
        if let OverlayShape::Points(points) = &layer.shape {
            for &p in points {
                let s = viewport.lonlat_to_screen(p);
                for offset in viewport.copy_offsets(s.x - r, s.x + r) {
                    let x = s.x + offset;
                    out.push([x - r, s.y - r, x + r, s.y + r]);
                }
            }
        }
    }
    out
}

/// Paints `layer` in the view at `bounds`, every copy of the world that shows
/// it. Returns the centres of the point markers painted on the copy nearest
/// the centre, in window coordinates, for tests.
pub fn paint_layer(
    layer: &OverlayLayer,
    viewport: &Viewport,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
) -> Vec<gpui::Point<Pixels>> {
    let colour = layer.colour.resolve(theme);
    let at = |s: ScreenPoint, offset: f64| {
        bounds.origin + point(px((s.x + offset) as f32), px(s.y as f32))
    };
    let mut centres = Vec::new();
    match &layer.shape {
        OverlayShape::Points(points) => {
            let r = f64::from(POINT_RADIUS);
            for &p in points {
                let s = viewport.lonlat_to_screen(p);
                centres.push(at(s, 0.));
                for offset in viewport.copy_offsets(s.x - r, s.x + r) {
                    let radius = px(POINT_RADIUS);
                    let corner = at(s, offset) - point(radius, radius);
                    window.paint_quad(quad(
                        Bounds::new(corner, size(radius * 2., radius * 2.)),
                        radius,
                        colour,
                        px(1.5),
                        theme.ground,
                        BorderStyle::Solid,
                    ));
                }
            }
        }
        OverlayShape::Line(points) => {
            let path = viewport.path_to_screen(points);
            for offset in offsets(viewport, &path) {
                stroke(
                    &path, offset, false, LINE_WIDTH, None, colour, bounds, window,
                );
            }
        }
        OverlayShape::Area(rings) => {
            let rings: Vec<Vec<ScreenPoint>> = rings
                .iter()
                .map(|ring| viewport.path_to_screen(ring))
                .collect();
            let all: Vec<ScreenPoint> = rings.iter().flatten().copied().collect();
            for offset in offsets(viewport, &all) {
                fill(
                    &rings,
                    offset,
                    with_alpha(colour, AREA_WASH),
                    bounds,
                    window,
                );
                for ring in &rings {
                    stroke(
                        ring,
                        offset,
                        true,
                        OUTLINE_WIDTH,
                        None,
                        colour,
                        bounds,
                        window,
                    );
                }
            }
        }
        OverlayShape::SearchBox(bbox) => {
            let (tl, br) = viewport.box_to_screen(*bbox);
            let ring = vec![
                tl,
                ScreenPoint::new(br.x, tl.y),
                br,
                ScreenPoint::new(tl.x, br.y),
            ];
            for offset in viewport.copy_offsets(tl.x, br.x) {
                search_shape(&ring, offset, colour, bounds, window);
            }
        }
        OverlayShape::SearchCircle { centre, metres } => {
            let ring = viewport.path_to_screen(&circle_ring(*centre, *metres, CIRCLE_SEGMENTS));
            for offset in offsets(viewport, &ring) {
                search_shape(&ring, offset, colour, bounds, window);
            }
        }
    }
    centres
}

/// The world copies at which a run of screen points shows.
fn offsets(viewport: &Viewport, points: &[ScreenPoint]) -> Vec<f64> {
    let (min, max) = points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.x), hi.max(p.x))
        });
    viewport.copy_offsets(min, max)
}

fn to_window(
    points: &[ScreenPoint],
    offset: f64,
    bounds: Bounds<Pixels>,
) -> Vec<gpui::Point<Pixels>> {
    points
        .iter()
        .map(|s| bounds.origin + point(px((s.x + offset) as f32), px(s.y as f32)))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn stroke(
    points: &[ScreenPoint],
    offset: f64,
    closed: bool,
    width: f32,
    dash: Option<&[f32]>,
    colour: Rgba,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    if points.len() < 2 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(width));
    if let Some(dash) = dash {
        let dash: Vec<Pixels> = dash.iter().map(|d| px(*d)).collect();
        builder = builder.dash_array(&dash);
    }
    builder.add_polygon(&to_window(points, offset, bounds), closed);
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

fn fill(
    rings: &[Vec<ScreenPoint>],
    offset: f64,
    colour: Rgba,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let mut builder = PathBuilder::fill();
    let mut any = false;
    for ring in rings.iter().filter(|ring| ring.len() >= 3) {
        builder.add_polygon(&to_window(ring, offset, bounds), true);
        any = true;
    }
    if !any {
        return;
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

fn search_shape(
    ring: &[ScreenPoint],
    offset: f64,
    colour: Rgba,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    fill(
        std::slice::from_ref(&ring.to_vec()),
        offset,
        with_alpha(colour, SEARCH_WASH),
        bounds,
        window,
    );
    stroke(
        ring,
        offset,
        true,
        OUTLINE_WIDTH,
        Some(&SEARCH_DASH),
        colour,
        bounds,
        window,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_come_from_the_label_slots_and_the_roles() {
        let theme = Theme::dark();
        assert_eq!(OverlayColour::LabelSlot(0).resolve(&theme), theme.c1);
        assert_eq!(OverlayColour::LabelSlot(7).resolve(&theme), theme.c8);
        assert_eq!(OverlayColour::LabelSlot(12).resolve(&theme), theme.c_other);
        assert_eq!(OverlayColour::Selection.resolve(&theme), theme.select);
        assert_eq!(OverlayColour::Muted.resolve(&theme), theme.c_other);
    }

    #[test]
    fn the_box_around_the_layers_covers_every_shape() {
        let layers = vec![
            OverlayLayer::new(
                "cities",
                OverlayShape::Points(vec![LonLat::new(-3.7, 40.4), LonLat::new(2.2, 41.4)]),
                OverlayColour::LabelSlot(0),
            ),
            OverlayLayer::new(
                "search",
                OverlayShape::SearchCircle {
                    centre: LonLat::new(-9.1, 38.7),
                    metres: 100_000.,
                },
                OverlayColour::Selection,
            ),
        ];
        let b = overlays_box(&layers).expect("a box");
        assert!(b.west < -9.1 - 0.9 && b.east >= 2.2, "{b:?}");
        assert!(b.south < 38.7 - 0.8 && b.north >= 41.4, "{b:?}");
        assert!(overlays_box(&[]).is_none());
    }

    #[test]
    fn point_markers_occupy_their_boxes() {
        let layers = vec![
            OverlayLayer::new(
                "cities",
                OverlayShape::Points(vec![LonLat::new(-3.7, 40.4)]),
                OverlayColour::LabelSlot(0),
            ),
            OverlayLayer::new(
                "route",
                OverlayShape::Line(vec![LonLat::new(-9., 38.), LonLat::new(2., 41.)]),
                OverlayColour::LabelSlot(1),
            ),
        ];
        let mut v = Viewport::new(640., 360.);
        v.fit(GeoBox::new(-10., 36., 4., 44.), 20.);
        let rects = occupied_rects(&layers, &v);
        assert_eq!(rects.len(), 1);
        let s = v.lonlat_to_screen(LonLat::new(-3.7, 40.4));
        let r = rects[0];
        assert!(
            r[0] < s.x && r[2] > s.x && r[1] < s.y && r[3] > s.y,
            "{r:?}"
        );
    }
}
