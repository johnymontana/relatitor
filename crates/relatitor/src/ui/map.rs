//! The map element (issue #48): a Web Mercator view that pans with a drag,
//! zooms with the scroll wheel, a trackpad pinch or its + and − buttons, and
//! fits a box with its Fit button. Data layers go on top through
//! [`MapView::set_overlays`] ([`overlay`]).
//!
//! The maths is the core's ([`relatitor_core::basemap::viewport`]); this file
//! only turns events into viewport calls and paints. The view keeps its centre
//! when it is resized.
//!
//! What is drawn, bottom to top: the sea (`--m-sea`) and a graticule
//! (`--m-b2`), the Natural Earth basemap for the zoom ([`basemap`], issue
//! #333: land, lakes, rivers, borders, roads, place dots and labels), the
//! overlays, then the scale bar and the credit. The tiers are embedded in the
//! binary ([`tiers`]) and decoded off the UI thread; until the tier a zoom
//! needs has loaded, a coarser one is drawn, or only the sea and graticule.
//!
//! Pinch: gpui 0.3.0 delivers a trackpad pinch on macOS as a `PinchEvent`
//! (from `magnifyWithEvent:`), and the map zooms about the pinch's centre.
//!
//! Dots (issue #49): the view tells its owner which dot of a
//! [`OverlayShape::Dots`](overlay::OverlayShape::Dots) layer is under the
//! pointer ([`MapEvent::Hover`]) and which was clicked ([`MapEvent::Click`]),
//! with the core's hit test. A press that moves less than [`CLICK_SLOP`]
//! before the button comes up is a click, not a drag.

pub mod basemap;
pub mod overlay;
pub mod tiers;

use std::rc::Rc;

use gpui::{
    App, Bounds, ClickEvent, Context, DispatchPhase, Entity, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels, Point, Render, ScrollEvent,
    SharedString, Window, canvas, div, fill, point, prelude::*, px, size,
};
use relatitor_core::basemap::geometry::{ZoomGeometry, frame};
use relatitor_core::basemap::projection::{GeoBox, LonLat, MAX_LATITUDE, WorldPoint, project};
use relatitor_core::basemap::viewport::{MAX_ZOOM, ScreenPoint, Viewport};
use relatitor_core::explore::map::hit;

use crate::icons::Icon;
use crate::theme::{ActiveTheme, Theme, with_alpha};

use super::button::Button;
use basemap::BasemapState;
use overlay::{OverlayLayer, dots_on_screen, occupied_rects, overlays_box, paint_layer};

/// The view's size before it is first laid out.
const DEFAULT_SIZE: (f64, f64) = (640., 360.);
/// The room left around a box that is fitted, in logical pixels.
pub const FIT_PADDING: f64 = 24.;
/// How far a pixel of scrolling zooms: 100 pixels is one zoom level.
const ZOOM_PER_PIXEL: f64 = 0.01;
/// The height of a line of scrolling, for wheels that report lines.
const SCROLL_LINE: f32 = 25.;
/// How far, in logical pixels, a press may move and still be a click.
pub const CLICK_SLOP: f32 = 3.;

/// A dot of a Dots layer: the layer's id and the dot's index in it.
pub type DotRef = (SharedString, usize);

/// What the map tells its owner about the dots under the pointer.
#[derive(Debug, Clone, PartialEq)]
pub enum MapEvent {
    /// The pointer moved onto a dot, or off every dot.
    Hover(Option<DotRef>),
    /// A click that was not a drag, on a dot or on none.
    Click(Option<DotRef>),
}

impl gpui::EventEmitter<MapEvent> for MapView {}

/// The map element's state: the viewport, the overlays and the drag.
pub struct MapView {
    viewport: Viewport,
    /// Whether the viewport has the view's real size yet.
    sized: bool,
    /// A box to fit as soon as the view knows its size.
    pending_fit: Option<GeoBox>,
    /// What the Fit button shows; the overlays' box, or the world, if unset.
    fit_box: Option<GeoBox>,
    overlays: Rc<Vec<OverlayLayer>>,
    /// The basemap's geometry and what is being built.
    basemap: BasemapState,
    /// The pointer's last position while the map is being dragged.
    drag: Option<Point<Pixels>>,
    /// Where the left button went down on the map, until it comes up.
    press: Option<Point<Pixels>>,
    /// The dot under the pointer.
    hovered: Option<DotRef>,
    /// Where the map was last painted, in window coordinates.
    bounds: Option<Bounds<Pixels>>,
    /// The point markers' centres at the last paint, for tests.
    #[cfg(test)]
    painted_points: Rc<std::cell::RefCell<Vec<Point<Pixels>>>>,
    /// The basemap labels and the scale bar at the last paint, for tests.
    #[cfg(test)]
    painted_labels: Rc<std::cell::RefCell<Vec<basemap::PlacedLabel>>>,
    #[cfg(test)]
    painted_scale: Rc<std::cell::RefCell<Option<String>>>,
}

impl MapView {
    /// A map showing the whole world, with no overlays.
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            viewport: Viewport::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1),
            sized: false,
            pending_fit: None,
            fit_box: None,
            overlays: Rc::new(Vec::new()),
            basemap: BasemapState::default(),
            drag: None,
            press: None,
            hovered: None,
            bounds: None,
            #[cfg(test)]
            painted_points: Rc::default(),
            #[cfg(test)]
            painted_labels: Rc::default(),
            #[cfg(test)]
            painted_scale: Rc::default(),
        }
    }

    pub fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    /// Where the map was last painted, in window coordinates.
    // Used by the Map lens (issue #49) and the tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.bounds
    }

    /// Replaces the data layers. They draw in order, above the backdrop.
    pub fn set_overlays(&mut self, overlays: Vec<OverlayLayer>, cx: &mut Context<Self>) {
        self.overlays = Rc::new(overlays);
        cx.notify();
    }

    // Used by the Map lens (issue #49) and the tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn overlays(&self) -> &[OverlayLayer] {
        &self.overlays
    }

    /// Shows `centre` at `zoom` (clamped to the viewport's range), as a
    /// scripted view change does. Before layout the view waits for its size,
    /// as [`MapView::fit`] does.
    pub fn set_view(&mut self, centre: LonLat, zoom: f64, cx: &mut Context<Self>) {
        let point = GeoBox::new(centre.lon, centre.lat, centre.lon, centre.lat);
        if self.sized {
            // A box with no size fits at the largest zoom, centred on it.
            self.viewport.fit(point, 0.);
            self.viewport.zoom_by_step(zoom - MAX_ZOOM);
        } else {
            self.pending_fit = Some(point);
        }
        cx.notify();
    }

    /// Whether the basemap drawn is the tier and zoom the view wants, rather
    /// than a coarser or older one shown while it loads.
    pub fn basemap_ready(&self) -> bool {
        self.basemap.is_ready(&self.viewport)
    }

    /// The basemap geometry drawn now, if any.
    // Used by the tests and the gallery's readout.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn basemap_geometry(&self) -> Option<std::sync::Arc<ZoomGeometry>> {
        self.basemap.geometry()
    }

    /// Sets the box the Fit button shows. `None` fits the overlays, or the
    /// world when there are none.
    // Used by the Map lens (issue #49) and the tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_fit_box(&mut self, bbox: Option<GeoBox>) {
        self.fit_box = bbox;
    }

    /// The box the Fit button shows.
    pub fn fit_target(&self) -> GeoBox {
        self.fit_box
            .or_else(|| overlays_box(&self.overlays))
            .unwrap_or(GeoBox::WORLD)
    }

    /// Shows `bbox` with [`FIT_PADDING`] around it. Before the view is laid
    /// out the fit waits for its size.
    pub fn fit(&mut self, bbox: GeoBox, cx: &mut Context<Self>) {
        if self.sized {
            self.viewport.fit(bbox, FIT_PADDING);
        } else {
            self.pending_fit = Some(bbox);
        }
        cx.notify();
    }

    /// Zooms a whole step in or out about the middle of the view.
    pub fn zoom_by_step(&mut self, step: f64, cx: &mut Context<Self>) {
        self.viewport.zoom_by_step(step);
        cx.notify();
    }

    /// The view's size, from layout. The first size replaces the default and
    /// shows the world, or the box asked for before; later sizes keep the
    /// centre.
    fn set_bounds(&mut self, bounds: Bounds<Pixels>) {
        self.bounds = Some(bounds);
        let (width, height) = (
            f64::from(bounds.size.width / px(1.)),
            f64::from(bounds.size.height / px(1.)),
        );
        if !self.sized {
            self.sized = true;
            self.viewport = Viewport::new(width, height);
            if let Some(bbox) = self.pending_fit.take() {
                self.viewport.fit(bbox, FIT_PADDING);
            }
        } else if (width, height) != (self.viewport.width(), self.viewport.height()) {
            self.viewport.resize(width, height);
        }
    }

    /// A window position as a position in the view.
    fn local(&self, position: Point<Pixels>) -> ScreenPoint {
        let origin = self.bounds.map(|b| b.origin).unwrap_or_default();
        ScreenPoint::new(
            f64::from((position.x - origin.x) / px(1.)),
            f64::from((position.y - origin.y) / px(1.)),
        )
    }

    fn start_drag(&mut self, position: Point<Pixels>) {
        self.drag = Some(position);
        self.press = Some(position);
    }

    /// The dot under the pointer.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn hovered(&self) -> Option<&DotRef> {
        self.hovered.as_ref()
    }

    /// The dot at `position`, in window coordinates: the one painted on top,
    /// on any copy of the world. `None` outside the map or over no dot.
    pub fn dot_at(&self, position: Point<Pixels>) -> Option<DotRef> {
        let bounds = self.bounds?;
        if !bounds.contains(&position) {
            return None;
        }
        let at = self.local(position);
        let on_screen = dots_on_screen(&self.overlays, &self.viewport);
        let points: Vec<(f64, f64, f32)> = on_screen.iter().map(|(_, _, p)| *p).collect();
        let found = hit(&points, (at.x, at.y))?;
        let (layer, dot, _) = on_screen[found];
        Some((self.overlays[layer].id.clone(), dot))
    }

    /// The pointer moved: unless the map is being dragged, tells the owner
    /// when it moved onto another dot or off every dot.
    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.drag.is_some() && event.dragging() {
            return;
        }
        let over = self.dot_at(event.position);
        if over != self.hovered {
            self.hovered = over.clone();
            cx.emit(MapEvent::Hover(over));
            cx.notify();
        }
    }

    /// The left button came up: a press that hardly moved is a click.
    fn released(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.end_drag();
        let Some(pressed) = self.press.take() else {
            return;
        };
        let moved = position - pressed;
        let slop = px(CLICK_SLOP);
        if moved.x.abs() <= slop && moved.y.abs() <= slop {
            cx.emit(MapEvent::Click(self.dot_at(position)));
        }
    }

    fn drag_to(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(last) = self.drag else { return };
        if !event.dragging() {
            self.drag = None;
            return;
        }
        let delta = event.position - last;
        self.drag = Some(event.position);
        self.viewport
            .pan_by(f64::from(delta.x / px(1.)), f64::from(delta.y / px(1.)));
        cx.notify();
    }

    fn end_drag(&mut self) {
        self.drag = None;
    }

    fn scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let dy = event.delta.pixel_delta(px(SCROLL_LINE)).y;
        let delta = f64::from(dy / px(1.)) * ZOOM_PER_PIXEL;
        if delta == 0. {
            return;
        }
        let at = self.local(event.position);
        self.viewport.zoom_about(at.x, at.y, delta);
        cx.notify();
    }

    fn pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        let factor = 1. + f64::from(event.delta);
        if factor <= 0. {
            return;
        }
        let at = self.local(event.position);
        self.viewport.zoom_about(at.x, at.y, factor.log2());
        cx.notify();
    }

    /// The point markers' centres at the last paint, in window coordinates.
    #[cfg(test)]
    pub fn painted_points(&self) -> Vec<Point<Pixels>> {
        self.painted_points.borrow().clone()
    }

    /// The basemap labels placed at the last paint.
    #[cfg(test)]
    pub fn painted_labels(&self) -> Vec<basemap::PlacedLabel> {
        self.painted_labels.borrow().clone()
    }

    /// The scale bar's label at the last paint.
    #[cfg(test)]
    pub fn painted_scale(&self) -> Option<String> {
        self.painted_scale.borrow().clone()
    }
}

/// The graticule's spacing in degrees at `zoom`: wider apart zoomed out.
pub fn graticule_step(zoom: f64) -> f64 {
    match zoom {
        z if z < 2. => 30.,
        z if z < 4. => 10.,
        z if z < 6. => 5.,
        _ => 1.,
    }
}

/// Paints the sea and the graticule, under the land.
fn paint_ground(viewport: &Viewport, bounds: Bounds<Pixels>, theme: &Theme, window: &mut Window) {
    window.paint_quad(fill(bounds, theme.m_sea));
    let step = graticule_step(viewport.zoom());
    let line = theme.m_b2;
    // Meridians: the world point's x is not wrapped, so every copy of the
    // world in view gets its lines.
    let left = viewport.screen_to_world(ScreenPoint::new(0., 0.)).x * 360. - 180.;
    let right = viewport
        .screen_to_world(ScreenPoint::new(viewport.width(), 0.))
        .x
        * 360.
        - 180.;
    let top = viewport.world_to_screen(WorldPoint::new(0., 0.)).y.max(0.);
    let bottom = viewport
        .world_to_screen(WorldPoint::new(0., 1.))
        .y
        .min(viewport.height());
    let mut k = (left / step).ceil();
    while k * step <= right {
        let x = viewport
            .world_to_screen(project(LonLat::new(k * step, 0.)))
            .x;
        window.paint_quad(fill(
            Bounds::new(
                bounds.origin + point(px(x as f32), px(top as f32)),
                size(px(1.), px((bottom - top) as f32)),
            ),
            line,
        ));
        k += 1.;
    }
    let mut lat = -(MAX_LATITUDE / step).floor() * step;
    while lat <= MAX_LATITUDE {
        let y = viewport.world_to_screen(project(LonLat::new(0., lat))).y;
        if (0. ..=viewport.height()).contains(&y) {
            window.paint_quad(fill(
                Bounds::new(
                    bounds.origin + point(px(0.), px(y as f32)),
                    size(bounds.size.width, px(1.)),
                ),
                line,
            ));
        }
        lat += step;
    }
}

impl Render for MapView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let entity: Entity<MapView> = cx.entity();
        let overlays = self.overlays.clone();
        let widths = self.basemap.widths();
        #[cfg(test)]
        let (painted, painted_labels, painted_scale) = (
            self.painted_points.clone(),
            self.painted_labels.clone(),
            self.painted_scale.clone(),
        );
        let paint_theme = theme.clone();
        let map = canvas(
            {
                let entity = entity.clone();
                move |bounds, _window: &mut Window, cx: &mut App| {
                    entity.update(cx, |map, cx| {
                        map.set_bounds(bounds);
                        basemap::prepare(map, cx);
                        (map.viewport, map.basemap.geometry())
                    })
                }
            },
            move |bounds,
                  (viewport, geometry): (Viewport, Option<std::sync::Arc<ZoomGeometry>>),
                  window,
                  cx| {
                let theme = paint_theme;
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    paint_ground(&viewport, bounds, &theme, window);
                    let labels = geometry.as_deref().map(|geometry| {
                        let frame = frame(geometry, &viewport);
                        basemap::paint_layers(&frame, bounds, &theme, window);
                        let occupied = occupied_rects(&overlays, &viewport);
                        basemap::paint_labels(
                            &frame, &occupied, &widths, bounds, &theme, window, cx,
                        )
                    });
                    let mut centres = Vec::new();
                    for layer in overlays.iter() {
                        centres.extend(paint_layer(layer, &viewport, bounds, &theme, window));
                    }
                    let scale = basemap::paint_furniture(&viewport, bounds, &theme, window, cx);
                    #[cfg(test)]
                    {
                        *painted.borrow_mut() = centres;
                        *painted_labels.borrow_mut() = labels.unwrap_or_default();
                        *painted_scale.borrow_mut() = scale.map(|s| s.label);
                    }
                    #[cfg(not(test))]
                    let _ = (centres, labels, scale);
                });
                // Follow a drag outside the map too, until the button comes up.
                let weak = entity.downgrade();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = weak.update(cx, |map, cx| {
                            map.drag_to(event, cx);
                            map.pointer_moved(event, cx);
                        });
                    }
                });
                let weak = entity.downgrade();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        let _ = weak.update(cx, |map, cx| map.released(event.position, cx));
                    }
                });
            },
        )
        .size_full();
        let button = |id: &'static str, icon: Icon, label: &'static str, step: Option<f64>| {
            let handler = cx.listener(move |map: &mut MapView, _: &ClickEvent, _, cx| match step {
                Some(step) => map.zoom_by_step(step, cx),
                None => {
                    let target = map.fit_target();
                    map.fit(target, cx);
                }
            });
            div()
                .debug_selector(move || id.to_owned())
                .child(Button::icon_only(id, icon, label).on_click(handler))
        };
        let controls = div()
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(6.))
            .bg(with_alpha(theme.raised, 0.92))
            .border_1()
            .border_color(theme.line)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(button("map-zoom-in", Icon::ZoomIn, "Zoom in", Some(1.)))
            .child(button("map-zoom-out", Icon::ZoomOut, "Zoom out", Some(-1.)))
            .child(button("map-fit", Icon::Fit, "Fit", None));
        let pointing = self.hovered.is_some();
        div()
            .id("map")
            .relative()
            .size_full()
            .overflow_hidden()
            .when(pointing, |map| map.cursor_pointer())
            .when(!pointing, |map| map.cursor_grab())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|map, event: &MouseDownEvent, _, _| map.start_drag(event.position)),
            )
            .on_scroll(cx.listener(|map, event: &ScrollEvent, _, cx| map.scroll(event, cx)))
            .on_pinch(cx.listener(|map, event: &PinchEvent, _, cx| map.pinch(event, cx)))
            .child(map)
            .child(controls)
    }
}

#[cfg(test)]
mod tests;
