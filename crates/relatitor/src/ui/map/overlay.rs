//! The map's data layers: points, lines, areas and search shapes, kept in
//! longitudes and latitudes and projected again at every paint, so they stay
//! on their map coordinates through pan, zoom and resize.
//!
//! Colours are role tokens (ADR-0016): a label slot's fill (ADR-0017), the
//! selection colour or the neutral label fill. Areas and search shapes are a
//! wash of their colour under an outline; search shapes have a dashed outline,
//! so they read as a query and not as data.
//!
//! Dots (issue #49) are point markers each with its own radius: the largest
//! are painted first so smaller ones sit on top, each with a ring in the
//! ground colour so overlapping dots stay apart. A faded dot is drawn at
//! [`FADED_ALPHA`]; a selected one is painted last, with the selection ring
//! (ADR-0018).
//!
//! Arcs (issue #51) are lines between places: each a quadratic curve that
//! bends to the right of its direction, from its start to its end
//! ([`bend_control`]), so direction reads without arrowheads, with its own
//! width. Their screen positions are worked out again at every paint.

use gpui::{
    BorderStyle, Bounds, PathBuilder, Pixels, Rgba, SharedString, Window, point, px, quad, size,
};
use relatitor_core::basemap::projection::{GeoBox, LonLat, circle_ring};
use relatitor_core::basemap::viewport::{ScreenPoint, Viewport};
use relatitor_core::explore::lines::{ARC_SEGMENTS, arc_points};
use relatitor_core::explore::map::paint_order;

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
/// How strongly a faded dot is drawn: the dots outside a filter.
pub const FADED_ALPHA: f32 = 0.3;
/// The width of the ground-coloured ring around each dot.
const DOT_RING: f32 = 1.5;
/// The selection ring around a selected dot: its gap from the dot and its
/// width, and the width of the band under it.
const SELECT_GAP: f32 = 2.;
const SELECT_RING: f32 = 2.;
const SELECT_BAND: f32 = 2.;

/// One dot of a [`OverlayShape::Dots`] layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dot {
    pub at: LonLat,
    /// In logical pixels.
    pub radius: f32,
    /// Drawn faint: outside the filter.
    pub faded: bool,
    /// Drawn on top with the selection ring.
    pub selected: bool,
}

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
    /// A dot at each place, each with its own radius (issue #49).
    Dots(Vec<Dot>),
    /// A curved line between each pair of places, each with its own width,
    /// bending to the right of its direction (issue #51).
    Arcs(Vec<ArcLine>),
}

/// One line of an [`OverlayShape::Arcs`] layer: from a place to a place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcLine {
    pub from: LonLat,
    pub to: LonLat,
    /// In logical pixels.
    pub width: f32,
}

/// How strongly an arc is drawn, so crossing lines stay apart.
const ARC_ALPHA: f32 = 0.85;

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
            OverlayShape::Dots(dots) => dots.iter().map(|d| d.at).collect(),
            OverlayShape::Arcs(arcs) => arcs.iter().flat_map(|a| [a.from, a.to]).collect(),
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
/// point marker and dot of every layer, on every copy of the world that shows
/// it. Lines, areas and search shapes are large and drawn translucent, so
/// labels may sit over them.
pub fn occupied_rects(layers: &[OverlayLayer], viewport: &Viewport) -> Vec<[f64; 4]> {
    let mut out = Vec::new();
    let mut occupy = |p: LonLat, r: f64| {
        let s = viewport.lonlat_to_screen(p);
        for offset in viewport.copy_offsets(s.x - r, s.x + r) {
            let x = s.x + offset;
            out.push([x - r, s.y - r, x + r, s.y + r]);
        }
    };
    for layer in layers {
        match &layer.shape {
            OverlayShape::Points(points) => {
                for &p in points {
                    occupy(p, f64::from(POINT_RADIUS) + 1.5);
                }
            }
            OverlayShape::Dots(dots) => {
                for dot in dots {
                    occupy(dot.at, f64::from(dot.radius) + 1.5);
                }
            }
            _ => {}
        }
    }
    out
}

/// Every dot of the Dots layers in `layers` on screen, in view pixels, as
/// `(layer, dot, (x, y, radius))`, one entry for each copy of the world that
/// shows it, in the order they are painted: layer by layer, and in a layer
/// the largest first, the selected last. For the hit test.
pub fn dots_on_screen(
    layers: &[OverlayLayer],
    viewport: &Viewport,
) -> Vec<(usize, usize, (f64, f64, f32))> {
    let mut out = Vec::new();
    for (l, layer) in layers.iter().enumerate() {
        let OverlayShape::Dots(dots) = &layer.shape else {
            continue;
        };
        for i in dot_order(dots) {
            let dot = dots[i];
            let s = viewport.lonlat_to_screen(dot.at);
            let r = f64::from(dot.radius);
            for offset in viewport.copy_offsets(s.x - r, s.x + r) {
                out.push((l, i, (s.x + offset, s.y, dot.radius)));
            }
        }
    }
    out
}

/// The order a layer's dots are painted in: the largest first, then the
/// selected ones on top.
fn dot_order(dots: &[Dot]) -> Vec<usize> {
    let radii: Vec<f32> = dots.iter().map(|d| d.radius).collect();
    let order = paint_order(&radii);
    let (selected, rest): (Vec<usize>, Vec<usize>) =
        order.into_iter().partition(|&i| dots[i].selected);
    rest.into_iter().chain(selected).collect()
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
        OverlayShape::Dots(dots) => {
            for i in dot_order(dots) {
                let dot = dots[i];
                let s = viewport.lonlat_to_screen(dot.at);
                centres.push(at(s, 0.));
                let r = f64::from(dot.radius);
                let fill = if dot.faded {
                    with_alpha(colour, FADED_ALPHA)
                } else {
                    colour
                };
                for offset in viewport.copy_offsets(s.x - r, s.x + r) {
                    let centre = at(s, offset);
                    if dot.selected {
                        paint_selection(centre, dot.radius, theme, window);
                    }
                    let radius = px(dot.radius);
                    window.paint_quad(quad(
                        Bounds::new(
                            centre - point(radius, radius),
                            size(radius * 2., radius * 2.),
                        ),
                        radius,
                        fill,
                        px(DOT_RING),
                        theme.ground,
                        BorderStyle::Solid,
                    ));
                }
            }
        }
        OverlayShape::Arcs(arcs) => {
            let colour = with_alpha(colour, ARC_ALPHA);
            for arc in arcs {
                let points = arc_on_screen(arc, viewport);
                for offset in offsets(viewport, &points) {
                    stroke(
                        &points, offset, false, arc.width, None, colour, bounds, window,
                    );
                }
            }
        }
    }
    centres
}

/// One arc as screen points: the curve from its start to its end, the short
/// way round the world, as [`arc_points`] bends it.
fn arc_on_screen(arc: &ArcLine, viewport: &Viewport) -> Vec<ScreenPoint> {
    let ends = viewport.path_to_screen(&[arc.from, arc.to]);
    let (Some(from), Some(to)) = (ends.first(), ends.get(1)) else {
        return Vec::new();
    };
    arc_points((from.x, from.y), (to.x, to.y), ARC_SEGMENTS)
        .into_iter()
        .map(|(x, y)| ScreenPoint::new(x, y))
        .collect()
}

/// An arc on screen: its layer's index, its index in the layer, its points
/// in view pixels and its width.
pub type ArcOnScreen = (usize, usize, Vec<(f64, f64)>, f32);

/// Every arc of the Arcs layers in `layers` on screen, in view pixels, as
/// `(layer, arc, points, width)`, one entry for each copy of the world that
/// shows it, in the order they are painted. For the hit test.
pub fn arcs_on_screen(layers: &[OverlayLayer], viewport: &Viewport) -> Vec<ArcOnScreen> {
    let mut out = Vec::new();
    for (l, layer) in layers.iter().enumerate() {
        let OverlayShape::Arcs(arcs) = &layer.shape else {
            continue;
        };
        for (i, arc) in arcs.iter().enumerate() {
            let points = arc_on_screen(arc, viewport);
            for offset in offsets(viewport, &points) {
                let shifted = points.iter().map(|p| (p.x + offset, p.y)).collect();
                out.push((l, i, shifted, arc.width));
            }
        }
    }
    out
}

/// An arc's start, control point and end, in view pixels.
#[cfg(test)]
pub type ArcCurve = ((f64, f64), (f64, f64), (f64, f64));

/// The start, control point and end of every arc of `layers`, in view
/// pixels, on the copy of the world nearest the centre: the curve each is
/// painted with. For the tests that tell direction from the bend.
#[cfg(test)]
pub fn arc_controls(layers: &[OverlayLayer], viewport: &Viewport) -> Vec<ArcCurve> {
    let mut out = Vec::new();
    for layer in layers {
        let OverlayShape::Arcs(arcs) = &layer.shape else {
            continue;
        };
        for arc in arcs {
            let ends = viewport.path_to_screen(&[arc.from, arc.to]);
            if let (Some(from), Some(to)) = (ends.first(), ends.get(1)) {
                let (from, to) = ((from.x, from.y), (to.x, to.y));
                out.push((
                    from,
                    relatitor_core::explore::lines::bend_control(from, to),
                    to,
                ));
            }
        }
    }
    out
}

/// The selection ring around a dot of `radius` at `centre`: the selection
/// colour as a ring, over the halo band (yellow in the light theme, none in
/// the dark), as a selected node is drawn on the graph (ADR-0018).
fn paint_selection(centre: gpui::Point<Pixels>, radius: f32, theme: &Theme, window: &mut Window) {
    let band = px(radius + SELECT_GAP + SELECT_RING + SELECT_BAND);
    window.paint_quad(quad(
        Bounds::new(centre - point(band, band), size(band * 2., band * 2.)),
        band,
        theme.select_halo,
        px(0.),
        theme.select_halo,
        BorderStyle::Solid,
    ));
    let ring = px(radius + SELECT_GAP + SELECT_RING);
    window.paint_quad(quad(
        Bounds::new(centre - point(ring, ring), size(ring * 2., ring * 2.)),
        ring,
        with_alpha(theme.select, 0.),
        px(SELECT_RING),
        theme.select,
        BorderStyle::Solid,
    ));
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

    fn dot(lon: f64, lat: f64, radius: f32) -> Dot {
        Dot {
            at: LonLat::new(lon, lat),
            radius,
            faded: false,
            selected: false,
        }
    }

    #[test]
    fn dots_occupy_their_own_radius_and_paint_largest_first() {
        let mut selected = dot(2.2, 41.4, 3.);
        selected.selected = true;
        let layers = vec![OverlayLayer::new(
            "places",
            OverlayShape::Dots(vec![dot(-3.7, 40.4, 4.), dot(-9.1, 38.7, 12.), selected]),
            OverlayColour::LabelSlot(0),
        )];
        let mut v = Viewport::new(640., 360.);
        v.fit(GeoBox::new(-10., 36., 4., 44.), 20.);
        let rects = occupied_rects(&layers, &v);
        assert_eq!(rects.len(), 3);
        let widths: Vec<f64> = rects.iter().map(|r| r[2] - r[0]).collect();
        assert_eq!(widths, [11., 27., 9.]);
        // The largest first, the selected one last.
        let order: Vec<usize> = dots_on_screen(&layers, &v)
            .iter()
            .map(|(_, i, _)| *i)
            .collect();
        assert_eq!(order, [1, 0, 2]);
        let b = overlays_box(&layers).unwrap();
        assert!(b.west <= -9.1 && b.east >= 2.2);
    }

    #[test]
    fn arcs_run_between_their_places_and_bend_right() {
        let (lisbon, madrid) = (LonLat::new(-9.14, 38.72), LonLat::new(-3.70, 40.42));
        let layers = vec![OverlayLayer::new(
            "lines",
            OverlayShape::Arcs(vec![
                ArcLine {
                    from: lisbon,
                    to: madrid,
                    width: 2.,
                },
                ArcLine {
                    from: madrid,
                    to: lisbon,
                    width: 5.,
                },
            ]),
            OverlayColour::LabelSlot(0),
        )];
        let b = overlays_box(&layers).unwrap();
        assert!(b.west <= -9.14 && b.east >= -3.70, "{b:?}");
        // Arcs are large and translucent: labels may sit over them.
        let mut v = Viewport::new(640., 360.);
        v.fit(GeoBox::new(-10., 36., 4., 44.), 20.);
        assert!(occupied_rects(&layers, &v).is_empty());
        let on_screen = arcs_on_screen(&layers, &v);
        assert_eq!(on_screen.len(), 2);
        let (s_lisbon, s_madrid) = (v.lonlat_to_screen(lisbon), v.lonlat_to_screen(madrid));
        let (_, _, first, width) = &on_screen[0];
        assert_eq!(*width, 2.);
        assert_eq!(first.len(), ARC_SEGMENTS + 1);
        let close =
            |a: (f64, f64), b: ScreenPoint| (a.0 - b.x).abs() < 1e-6 && (a.1 - b.y).abs() < 1e-6;
        assert!(close(first[0], s_lisbon) && close(first[ARC_SEGMENTS], s_madrid));
        // The two directions bow to opposite sides of the chord.
        let controls = arc_controls(&layers, &v);
        let side = |(a, c, b): ((f64, f64), (f64, f64), (f64, f64))| {
            (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
        };
        assert!(side(controls[0]) > 0. && side(controls[1]) > 0.);
        assert!((controls[0].1.1 - controls[1].1.1).abs() > 1.);
    }
}
