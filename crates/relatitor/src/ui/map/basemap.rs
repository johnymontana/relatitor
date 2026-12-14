//! The basemap under the map's data (issue #333): the Natural Earth tier for
//! the zoom, drawn layer by layer, with labels, a scale bar and the credit.
//!
//! Layers, bottom to top (`docs/design/basemap.md`, "Drawing"): the sea
//! (`--m-sea`) and the graticule, the land (countries filled with `--m-land`),
//! lakes (`--m-sea`, outlined in `--m-river`), rivers (`--m-river`), county
//! lines (`--m-b2`), state lines (`--m-b1`, dashed), country borders and
//! coasts (`--m-b0`), minor and major roads (`--m-road2`, `--m-road`), then
//! place dots and labels. The map element paints its data above all of that,
//! and the scale bar and the credit last.
//!
//! The heavy work is off the UI thread: the tier is decoded once per process
//! ([`super::tiers`]) and its geometry is projected and simplified once per
//! integer zoom ([`geometry::build`]). Each paint only culls, scales, clips
//! ([`geometry::frame`]) and builds one path per layer. Colours are read from
//! the theme at paint, so a theme change repaints without a rebuild.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, AppContext, BorderStyle, Bounds, Context, Font, FontWeight, Hsla, PathBuilder, Pixels,
    Rgba, SharedString, TextAlign, TextRun, Window, font, point, px, quad, size,
};
use relatitor_core::basemap::geometry::{
    Frame, FrameLabel, LayerRole, ZoomGeometry, build, cache_zoom,
};
use relatitor_core::basemap::labels::{LabelCandidate, place_labels, place_priority};
use relatitor_core::basemap::scale::{ScaleBar, ScaleUnits, metres_per_pixel, scale_bar};
use relatitor_core::basemap::tiers::{TierId, tier_for_zoom};
use relatitor_core::basemap::viewport::Viewport;

use crate::theme::{Theme, with_alpha};
use crate::typography::{CAPTION, INTERFACE_FAMILY, MONO_FAMILY};

use super::MapView;
use super::tiers;

/// A cached geometry's tier and integer zoom.
pub type GeometryKey = (TierId, i32);

/// The text size of place names, in logical pixels.
const PLACE_SIZE: f32 = 11.;
/// The text size of country names.
const COUNTRY_SIZE: f32 = 10.;
/// A label's line height, as a multiple of its size.
const LABEL_LINE: f32 = 1.3;
/// The radius of a place's dot.
const DOT_RADIUS: f32 = 2.;
/// The gap between a place's dot and its name.
const DOT_GAP: f32 = 3.;
/// How far a label's halo reaches past its glyphs, in logical pixels. The
/// brief draws labels (`.m-clab`) with `paint-order: stroke` and a 2.4 px
/// round-joined stroke in `--m-land`; a stroke is centred on the outline, so
/// half of it, 1.2 px, shows outside the fill.
const HALO_RADIUS: f32 = 1.2;
/// The least room between two labels, and between a label and the data.
const LABEL_PADDING: f64 = 3.;
/// At most this many labels are considered in a frame, most important first,
/// so that a dense view stays cheap.
const MAX_CANDIDATES: usize = 600;
/// The longest the scale bar may be, in pixels.
const SCALE_MAX_PX: f64 = 100.;
/// How far the scale bar and the credit sit from the map's edges.
const FURNITURE_INSET: f32 = 8.;

/// How thick each line layer is drawn, in logical pixels.
fn stroke_width(role: LayerRole) -> f32 {
    match role {
        LayerRole::Rivers => 0.8,
        LayerRole::Admin2 => 0.5,
        LayerRole::Admin1 => 0.7,
        LayerRole::Admin0 => 0.8,
        LayerRole::MinorRoads => 0.6,
        LayerRole::MajorRoads => 0.9,
        LayerRole::Land | LayerRole::Lakes => 0.5,
    }
}

/// The theme's colour for a layer: the `--m-*` tokens (tokens.md).
pub fn layer_colour(role: LayerRole, theme: &Theme) -> Rgba {
    match role {
        LayerRole::Land => theme.m_land,
        LayerRole::Lakes => theme.m_sea,
        LayerRole::Rivers => theme.m_river,
        LayerRole::Admin2 => theme.m_b2,
        LayerRole::Admin1 => theme.m_b1,
        LayerRole::Admin0 => theme.m_b0,
        LayerRole::MinorRoads => theme.m_road2,
        LayerRole::MajorRoads => theme.m_road,
    }
}

/// What a map keeps of the basemap: the geometry it draws, the one being
/// built, and the measured widths of the names it has shaped.
#[derive(Default)]
pub struct BasemapState {
    geometry: Option<(GeometryKey, Arc<ZoomGeometry>)>,
    building: Option<GeometryKey>,
    /// The tiers this map has asked to decode.
    decoding: Vec<TierId>,
    widths: Rc<RefCell<HashMap<(SharedString, bool), f32>>>,
}

/// How far one cached geometry is from another, for choosing between them.
fn distance(a: GeometryKey, b: GeometryKey) -> i32 {
    (a.1 - b.1).abs() + 4 * (a.0.index() as i32 - b.0.index() as i32).abs()
}

/// The tier the zoom wants, or the finest coarser one that has loaded.
fn drawable(want: TierId) -> Option<(TierId, Arc<relatitor_core::basemap::outline::DrawTier>)> {
    let mut next = Some(want);
    while let Some(id) = next {
        if let Some(tier) = tiers::get(id) {
            return Some((id, tier));
        }
        next = id.coarser();
    }
    None
}

impl BasemapState {
    /// The geometry to draw now, if any has been built.
    pub fn geometry(&self) -> Option<Arc<ZoomGeometry>> {
        self.geometry.as_ref().map(|(_, g)| g.clone())
    }

    /// The tier and integer zoom the viewport wants.
    pub fn wanted(viewport: &Viewport) -> GeometryKey {
        (tier_for_zoom(viewport.zoom()), cache_zoom(viewport.zoom()))
    }

    /// Whether the geometry drawn is the one the viewport wants.
    pub fn is_ready(&self, viewport: &Viewport) -> bool {
        self.geometry.as_ref().map(|(k, _)| *k) == Some(Self::wanted(viewport))
    }

    /// The names' measured widths.
    pub fn widths(&self) -> Rc<RefCell<HashMap<(SharedString, bool), f32>>> {
        self.widths.clone()
    }
}

/// Starts what the viewport needs and is not there yet: the tier's decoding
/// and its geometry at the current integer zoom, both on the background
/// executor. Until they are ready the map keeps drawing what it has.
pub fn prepare(map: &mut MapView, cx: &mut Context<MapView>) {
    let (want, zoom) = BasemapState::wanted(&map.viewport);
    if tiers::get(want).is_none() && !map.basemap.decoding.contains(&want) {
        map.basemap.decoding.push(want);
        let decoding = cx.background_spawn(async move { tiers::load(want) });
        cx.spawn(async move |this, cx| {
            decoding.await;
            this.update(cx, |_, cx| cx.notify()).ok();
        })
        .detach();
    }
    let Some((tier, draw)) = drawable(want) else {
        return;
    };
    let key = (tier, zoom);
    let state = &mut map.basemap;
    if state.geometry.as_ref().map(|(k, _)| *k) == Some(key) || state.building == Some(key) {
        return;
    }
    state.building = Some(key);
    let building = cx.background_spawn(async move { build(&draw, tier, zoom) });
    cx.spawn(async move |this, cx| {
        let geometry = Arc::new(building.await);
        this.update(cx, |map, cx| {
            let state = &mut map.basemap;
            if state.building == Some(key) {
                state.building = None;
            }
            // Keep whichever is nearer what the view wants now: a newer build
            // may have overtaken this one.
            let (want, zoom) = BasemapState::wanted(&map.viewport);
            let wanted = (drawable(want).map_or(want, |(t, _)| t), zoom);
            let better = match &state.geometry {
                None => true,
                Some((current, _)) => distance(key, wanted) < distance(*current, wanted),
            };
            if better {
                state.geometry = Some((key, geometry));
            }
            cx.notify();
        })
        .ok();
    })
    .detach();
}

fn to_window(p: [f64; 2], bounds: Bounds<Pixels>) -> gpui::Point<Pixels> {
    bounds.origin + point(px(p[0] as f32), px(p[1] as f32))
}

/// Paints the basemap's layers of `frame`, bottom to top: one fill path or
/// one stroke path per layer.
pub fn paint_layers(
    frame: &Frame,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
    shading: Option<&relatitor_core::basemap::regions::Shading>,
    viewport: &Viewport,
) {
    for layer in &frame.layers {
        let colour = layer_colour(layer.role, theme);
        if layer.role.is_fill() {
            if layer.role == LayerRole::Land
                && let Some(shading) = shading
            {
                paint_fill(&layer.parts, theme.h0, bounds, window);
                for (rings, colour) in shading.frame(viewport).iter().zip(amounts(theme)) {
                    if !rings.is_empty() {
                        paint_fill(rings, colour, bounds, window);
                    }
                }
            } else {
                paint_fill(&layer.parts, colour, bounds, window);
            }
            if layer.role == LayerRole::Lakes {
                stroke(&layer.outline, 0.5, None, theme.m_river, bounds, window);
            }
        } else {
            let dash: Option<&[f32]> = (layer.role == LayerRole::Admin1).then_some(&[3., 1.6]);
            stroke(
                &layer.parts,
                stroke_width(layer.role),
                dash,
                colour,
                bounds,
                window,
            );
        }
    }
}

/// One lookup shared by the fills and the key in the Map lens.
pub fn amounts(theme: &Theme) -> [Rgba; 5] {
    [theme.h0, theme.h1, theme.h2, theme.h3, theme.h4]
}

fn paint_fill(rings: &[Vec<[f64; 2]>], colour: Rgba, bounds: Bounds<Pixels>, window: &mut Window) {
    let mut builder = PathBuilder::fill();
    for ring in rings {
        let points: Vec<_> = ring.iter().map(|&p| to_window(p, bounds)).collect();
        builder.add_polygon(&points, true);
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

fn stroke(
    runs: &[Vec<[f64; 2]>],
    width: f32,
    dash: Option<&[f32]>,
    colour: Rgba,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    if runs.is_empty() {
        return;
    }
    let mut builder = PathBuilder::stroke(px(width));
    if let Some(dash) = dash {
        let dash: Vec<Pixels> = dash.iter().map(|d| px(*d)).collect();
        builder = builder.dash_array(&dash);
    }
    for run in runs {
        let points: Vec<_> = run.iter().map(|&p| to_window(p, bounds)).collect();
        builder.add_polygon(&points, false);
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

/// The font of place names (`false`) or country names (`true`).
fn label_font(country: bool) -> Font {
    let mut f = font(INTERFACE_FAMILY);
    f.weight = if country {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::MEDIUM
    };
    f
}

fn label_size(country: bool) -> f32 {
    if country { COUNTRY_SIZE } else { PLACE_SIZE }
}

/// How a label's text is drawn: country names in capitals.
fn label_text(name: &str, country: bool) -> SharedString {
    if country {
        name.to_uppercase().into()
    } else {
        SharedString::from(name.to_owned())
    }
}

fn run(text: &str, font: Font, colour: Rgba) -> TextRun {
    TextRun {
        len: text.len(),
        font,
        color: Hsla::from(colour),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// The width of `name` as a label, shaped once and then remembered.
fn label_width(
    name: &str,
    country: bool,
    widths: &RefCell<HashMap<(SharedString, bool), f32>>,
    window: &mut Window,
) -> f32 {
    let key = (SharedString::from(name.to_owned()), country);
    if let Some(w) = widths.borrow().get(&key) {
        return *w;
    }
    let text = label_text(name, country);
    let shaped = window.text_system().shape_line(
        text.clone(),
        px(label_size(country)),
        &[run(&text, label_font(country), Rgba::default())],
        None,
    );
    let w = f32::from(shaped.width);
    widths.borrow_mut().insert(key, w);
    w
}

/// Where a label's halo copies go around its origin: the four cardinal and
/// the four diagonal directions, each `radius` away. Painted in the land
/// colour under the text, they stand in for the brief's round-joined stroke.
pub fn halo_offsets(radius: f32) -> [gpui::Point<Pixels>; 8] {
    let d = radius * std::f32::consts::FRAC_1_SQRT_2;
    [
        (radius, 0.),
        (d, d),
        (0., radius),
        (-d, d),
        (-radius, 0.),
        (-d, -d),
        (0., -radius),
        (d, -d),
    ]
    .map(|(x, y)| point(px(x), px(y)))
}

/// A label that was placed, for the tests.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLabel {
    pub name: String,
    pub country: bool,
    /// `[left, top, right, bottom]` in view pixels.
    pub rect: [f64; 4],
}

/// Places and paints the labels of `frame`: country names where they fit,
/// then places with a dot, keeping off each other and off `occupied` (the
/// data's boxes, in view pixels). Returns what was placed.
#[allow(clippy::too_many_arguments)]
pub fn paint_labels(
    frame: &Frame,
    occupied: &[[f64; 4]],
    widths: &RefCell<HashMap<(SharedString, bool), f32>>,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Vec<PlacedLabel> {
    // Countries first, largest first; then places by importance.
    let mut entries: Vec<(&FrameLabel, bool, f64)> = frame
        .countries
        .iter()
        .map(|l| (l, true, -1000. - l.span))
        .chain(
            frame
                .places
                .iter()
                .map(|l| (l, false, place_priority(l.min_zoom, &l.name))),
        )
        .collect();
    entries.sort_by(|a, b| a.2.total_cmp(&b.2));
    entries.truncate(MAX_CANDIDATES);
    let width_px = f64::from(bounds.size.width);
    let height_px = f64::from(bounds.size.height);
    let mut candidates = Vec::with_capacity(entries.len());
    let mut kept = Vec::with_capacity(entries.len());
    for (label, country, priority) in entries {
        let width = f64::from(label_width(&label.name, country, widths, window));
        let height = f64::from(label_size(country) * LABEL_LINE);
        let candidate = if country {
            if label.span < width + 4. {
                continue;
            }
            LabelCandidate {
                anchor: [label.at[0] - width / 2., label.at[1] - height / 2.],
                width,
                height,
                priority,
            }
        } else {
            let lead = f64::from(DOT_RADIUS * 2. + DOT_GAP);
            LabelCandidate {
                anchor: [
                    label.at[0] - f64::from(DOT_RADIUS),
                    label.at[1] - height / 2.,
                ],
                width: lead + width,
                height,
                priority,
            }
        };
        // A label is drawn whole or not at all.
        let r = candidate.rect();
        if r[0] < 0. || r[1] < 0. || r[2] > width_px || r[3] > height_px {
            continue;
        }
        candidates.push(candidate);
        kept.push((label, country));
    }
    let mut occupied = occupied.to_vec();
    occupied.extend(furniture_rects(width_px, height_px));
    let placed = place_labels(&candidates, &occupied, LABEL_PADDING);
    let mut out = Vec::with_capacity(placed.len());
    for i in placed {
        let (label, country) = kept[i];
        let c = candidates[i];
        let text_size = label_size(country);
        let line_height = px(text_size * LABEL_LINE);
        let text = label_text(&label.name, country);
        let (colour, text_left) = if country {
            (theme.muted, c.anchor[0])
        } else {
            let r = px(DOT_RADIUS);
            let centre = to_window(label.at, bounds);
            window.paint_quad(quad(
                Bounds::new(centre - point(r, r), size(r * 2., r * 2.)),
                r,
                theme.m_land,
                px(1.),
                theme.text,
                BorderStyle::Solid,
            ));
            (
                theme.text,
                c.anchor[0] + f64::from(DOT_RADIUS * 2. + DOT_GAP),
            )
        };
        // The halo first: the name in the land colour, shaped once and painted
        // at each offset, so it reads over roads and borders; then the name.
        let font = label_font(country);
        let halo = window.text_system().shape_line(
            text.clone(),
            px(text_size),
            &[run(&text, font.clone(), theme.m_land)],
            None,
        );
        let shaped = window.text_system().shape_line(
            text.clone(),
            px(text_size),
            &[run(&text, font, colour)],
            None,
        );
        let origin = to_window([text_left, c.anchor[1]], bounds);
        for offset in halo_offsets(HALO_RADIUS) {
            let _ = halo.paint(
                origin + offset,
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
        out.push(PlacedLabel {
            name: label.name.clone(),
            country,
            rect: c.rect(),
        });
    }
    out
}

/// The room the scale bar (bottom left) and the credit (bottom right) take,
/// in view pixels, kept free of labels. Generous: the credit is about 180
/// pixels wide and the scale bar at most [`SCALE_MAX_PX`] plus its padding.
pub fn furniture_rects(width: f64, height: f64) -> [[f64; 4]; 2] {
    let inset = f64::from(FURNITURE_INSET);
    [
        [0., height - inset - 24., inset + SCALE_MAX_PX + 12., height],
        [width - inset - 200., height - inset - 16., width, height],
    ]
}

/// Paints the scale bar at the bottom left and the credit at the bottom
/// right. Returns the scale bar, for the tests.
pub fn paint_furniture(
    viewport: &Viewport,
    units: ScaleUnits,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> Option<ScaleBar> {
    let inset = px(FURNITURE_INSET);
    let backing = with_alpha(theme.ground, 0.72);
    // The credit, in the caption style: capitals, letter-spaced, mono.
    let credit = CAPTION.transform(tiers::credit());
    let mut caption_font = font(MONO_FAMILY);
    caption_font.weight = CAPTION.weight;
    let caption_height = px(CAPTION.line_height_px());
    let tracking = px(CAPTION.tracking_px());
    let glyphs: Vec<_> = credit
        .chars()
        .map(|c| {
            let text = SharedString::from(c.to_string());
            window.text_system().shape_line(
                text.clone(),
                px(CAPTION.size),
                &[run(&text, caption_font.clone(), theme.muted)],
                None,
            )
        })
        .collect();
    let credit_width = glyphs.iter().map(|g| g.width).fold(px(0.), |a, b| a + b)
        + tracking * glyphs.len().saturating_sub(1) as f32;
    let pad = px(4.);
    let credit_box = Bounds::new(
        point(
            bounds.right() - inset - credit_width - pad * 2.,
            bounds.bottom() - inset - caption_height,
        ),
        size(credit_width + pad * 2., caption_height),
    );
    window.paint_quad(quad(
        credit_box,
        px(3.),
        backing,
        px(0.),
        theme.line,
        BorderStyle::Solid,
    ));
    let mut x = credit_box.origin.x + pad;
    for glyph in &glyphs {
        let _ = glyph.paint(
            point(x, credit_box.origin.y),
            caption_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
        x += glyph.width + tracking;
    }

    // The scale bar: its label above a line with end ticks.
    let bar = scale_bar(metres_per_pixel(viewport), SCALE_MAX_PX, units)?;
    let label_size = px(10.5);
    let label_height = px(14.);
    let text = SharedString::from(bar.label.clone());
    let shaped = window.text_system().shape_line(
        text.clone(),
        label_size,
        &[run(&text, font(INTERFACE_FAMILY), theme.muted)],
        None,
    );
    let length = px(bar.px as f32);
    let width = length.max(shaped.width) + pad * 2.;
    let height = label_height + px(7.);
    let left = bounds.left() + inset;
    let top = bounds.bottom() - inset - height;
    window.paint_quad(quad(
        Bounds::new(point(left, top), size(width, height)),
        px(3.),
        backing,
        px(0.),
        theme.line,
        BorderStyle::Solid,
    ));
    let _ = shaped.paint(
        point(left + pad, top),
        label_height,
        TextAlign::Left,
        None,
        window,
        cx,
    );
    let y = top + label_height + px(3.);
    let x0 = left + pad;
    let mut builder = PathBuilder::stroke(px(1.5));
    builder.add_polygon(
        &[
            point(x0, y - px(3.)),
            point(x0, y),
            point(x0 + length, y),
            point(x0 + length, y - px(3.)),
        ],
        false,
    );
    if let Ok(path) = builder.build() {
        window.paint_path(path, theme.m_b0);
    }
    Some(bar)
}

/// One area shared by one or more place nodes. Painting is read-only and
/// never changes the point used by spatial search or region counts.
pub struct Highlight {
    pub area: relatitor_core::basemap::names::AreaMatch,
    pub colour: super::overlay::OverlayColour,
    pub faded: bool,
}

/// The label uses the same anchor as lines and participates in the usual
/// collision checks with priority over the background's smaller labels.
pub fn paint_matches(
    highlights: &[Highlight],
    frame: &mut Frame,
    viewport: &Viewport,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
    fill: bool,
) {
    for h in highlights {
        if fill {
            let alpha = if h.faded { 0.08 } else { 0.35 };
            let rings = h.area.frame(viewport);
            if !rings.is_empty() {
                paint_fill(
                    &rings,
                    with_alpha(h.colour.resolve(theme), alpha),
                    bounds,
                    window,
                );
            }
        }
        let at = viewport.lonlat_to_screen(h.area.label);
        if at.y < 0. || at.y > viewport.height() {
            continue;
        }
        for offset in viewport.copy_offsets(at.x, at.x) {
            frame.countries.push(FrameLabel {
                name: h.area.name.into(),
                at: [at.x + offset, at.y],
                min_zoom: 0.,
                span: f64::MAX,
            });
        }
    }
}
