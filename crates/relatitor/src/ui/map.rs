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
//!
//! Search areas (issue #50, ADR-0023): with the Box or Circle tool
//! ([`MapView::set_tool`]) a press-drag draws a box from corner to corner, or
//! a circle from its centre, instead of panning. The area shown
//! ([`MapView::set_area`]) is drawn with the selection treatment and a light
//! wash, with small square handles: a drag that starts on a corner, an edge or
//! a circle's radius handle resizes it, and with a drawing tool a drag inside
//! it moves it. When the button comes up the view tells its owner the new
//! shape ([`MapEvent::AreaChanged`]); Escape, bound in the [`CONTEXT`] key
//! context only (ADR-0010), drops a drawing under way
//! ([`MapEvent::AreaCancelled`]). The geometry is the core's
//! ([`relatitor_core::explore::area`]); the view builds no Cypher.
//! Lines (issue #51): when no dot is under the pointer, the line of an
//! [`OverlayShape::Arcs`](overlay::OverlayShape::Arcs) layer under it is, so
//! the same events carry lines too, as `(layer, line index)`.

pub mod basemap;
pub mod overlay;
pub mod tiers;
mod units;

use std::rc::Rc;

use gpui::{
    App, BorderStyle, Bounds, ClickEvent, Context, DispatchPhase, Entity, FocusHandle, IntoElement,
    KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, Pixels,
    Point, Render, ScrollEvent, SharedString, Window, actions, canvas, div, fill, point,
    prelude::*, px, quad, size,
};
use relatitor_core::basemap::geometry::{ZoomGeometry, frame};
use relatitor_core::basemap::projection::{
    GeoBox, LonLat, MAX_LATITUDE, WorldPoint, project, unproject,
};
use relatitor_core::basemap::scale::ScaleUnits;
use relatitor_core::basemap::viewport::{MAX_ZOOM, ScreenPoint, Viewport};
use relatitor_core::explore::area::{
    self, HANDLE_SIZE, Handle, Shape, box_from_drag, circle_from, drag_handle, hit_handle,
};
use relatitor_core::explore::lines::line_hit;
use relatitor_core::explore::map::hit;

use crate::icons::Icon;
use crate::theme::{ActiveTheme, Theme, with_alpha};

use super::button::Button;
use basemap::BasemapState;
use overlay::{
    OverlayColour, OverlayLayer, OverlayShape, arcs_on_screen, dots_on_screen, occupied_rects,
    overlays_box, paint_layer,
};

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

/// The key context of the map view: Escape cancels a drawing in it only.
pub const CONTEXT: &str = "MapView";

/// The id of the search area's own layer.
pub const AREA_LAYER: &str = "search-area";
pub const REGION_LAYER: &str = "regions";

actions!(
    map,
    [
        /// Drop the box or circle being drawn or dragged.
        CancelDrawing,
    ]
);

/// Escape, in the map's context (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("escape", CancelDrawing, Some(CONTEXT))]
}

/// What a press-drag on the map does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapTool {
    /// Pans; a click selects. The area's corner, edge and radius handles
    /// still resize it.
    #[default]
    Select,
    /// Draws a box from corner to corner.
    Box,
    /// Draws a circle from its centre.
    Circle,
    Polygon,
}

/// A shape being drawn or dragged, until the button comes up.
#[derive(Debug, Clone, PartialEq)]
enum Drawing {
    /// A new shape from the press, in world coordinates (x not wrapped, so a
    /// drag over the antimeridian is seen).
    New { from: WorldPoint },
    /// A handle of the shape shown when the press came, from where.
    Handle {
        handle: Handle,
        original: Shape,
        from: LonLat,
    },
}

/// What the map tells its owner about the dots under the pointer.
#[derive(Debug, Clone, PartialEq)]
pub enum MapEvent {
    /// The pointer moved onto a dot, or off every dot.
    Hover(Option<DotRef>),
    /// A click that was not a drag, on a dot or on none.
    Click(Option<DotRef>),
    /// A box or circle was drawn, moved or resized: the shape when the button
    /// came up (issue #50).
    AreaChanged(Shape),
    /// Escape dropped the shape being drawn or dragged; the area is as it was.
    AreaCancelled,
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
    highlights: Rc<Vec<basemap::Highlight>>,
    shading: Option<std::sync::Arc<relatitor_core::basemap::regions::Shading>>,
    /// The basemap's geometry and what is being built.
    basemap: BasemapState,
    scale_units: ScaleUnits,
    /// The pointer's last position while the map is being dragged.
    drag: Option<Point<Pixels>>,
    /// Where the left button went down on the map, until it comes up.
    press: Option<Point<Pixels>>,
    /// The dot or line and its tooltip anchor on the copy under the pointer.
    hovered: Option<(DotRef, ScreenPoint)>,
    /// Where the map was last painted, in window coordinates.
    bounds: Option<Bounds<Pixels>>,
    /// What a press-drag does.
    tool: MapTool,
    /// The search area shown, with a drawing under way in place of the one
    /// set.
    area: Option<Shape>,
    /// The area the owner set, to go back to when a drawing is cancelled.
    set_area: Option<Shape>,
    /// The shape being drawn or dragged.
    drawing: Option<Drawing>,
    vertices: Vec<LonLat>,
    area_error: Option<String>,
    focus: FocusHandle,
    /// The point markers' centres at the last paint, for tests.
    #[cfg(test)]
    painted_points: Rc<std::cell::RefCell<Vec<Point<Pixels>>>>,
    /// The basemap labels and the scale bar at the last paint, for tests.
    #[cfg(test)]
    painted_labels: Rc<std::cell::RefCell<Vec<basemap::PlacedLabel>>>,
    #[cfg(test)]
    painted_scale: Rc<std::cell::RefCell<Option<String>>>,
    /// Each arc's start, control point and end at the last paint, in window
    /// coordinates, for tests (issue #51).
    #[cfg(test)]
    painted_arcs: Rc<std::cell::RefCell<Vec<ArcControl>>>,
}

/// An arc's start, control point and end, in window coordinates.
#[cfg(test)]
pub type ArcControl = (Point<Pixels>, Point<Pixels>, Point<Pixels>);

impl MapView {
    /// A map showing the whole world, with no overlays.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            viewport: Viewport::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1),
            sized: false,
            pending_fit: None,
            fit_box: None,
            overlays: Rc::new(Vec::new()),
            highlights: Default::default(),
            shading: None,
            basemap: BasemapState::default(),
            scale_units: units::system_scale_units(),
            drag: None,
            press: None,
            hovered: None,
            bounds: None,
            tool: MapTool::Select,
            area: None,
            set_area: None,
            drawing: None,
            vertices: Vec::new(),
            area_error: None,
            focus: cx.focus_handle(),
            #[cfg(test)]
            painted_points: Rc::default(),
            #[cfg(test)]
            painted_labels: Rc::default(),
            #[cfg(test)]
            painted_scale: Rc::default(),
            #[cfg(test)]
            painted_arcs: Rc::default(),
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
        self.set_layers(overlays, None, Vec::new(), cx);
    }

    pub fn set_layers(
        &mut self,
        overlays: Vec<OverlayLayer>,
        shading: Option<std::sync::Arc<relatitor_core::basemap::regions::Shading>>,
        highlights: Vec<basemap::Highlight>,
        cx: &mut Context<Self>,
    ) {
        if self.shading.is_some() || shading.is_some() {
            self.hovered = None;
        }
        self.highlights = Rc::new(highlights);
        self.shading = shading;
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

    /// What a press-drag does now.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn tool(&self) -> MapTool {
        self.tool
    }

    /// Sets what a press-drag does. A drawing under way is dropped.
    pub fn set_tool(&mut self, tool: MapTool, cx: &mut Context<Self>) {
        if self.tool != tool {
            self.tool = tool;
            self.vertices.clear();
            self.area_error = None;
            self.drawing = None;
            self.area = self.set_area.clone();
            cx.notify();
        }
    }

    /// The search area shown: the one set, or the shape being drawn.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn area(&self) -> Option<Shape> {
        self.area.clone()
    }

    /// Whether a shape is being drawn or dragged.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_drawing(&self) -> bool {
        self.drawing.is_some() || !self.vertices.is_empty()
    }

    /// Shows `area` as the search area, or none. A drawing under way keeps
    /// its shape until it ends.
    pub fn set_area(&mut self, area: Option<Shape>, cx: &mut Context<Self>) {
        if self.set_area == area {
            return;
        }
        self.set_area = area.clone();
        if self.drawing.is_none() {
            self.area = area;
        }
        cx.notify();
    }

    /// A press at `position` with the left button: starts dragging a handle
    /// of the area, drawing a new shape, or panning.
    fn pressed(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.start_drag(position);
        if self.tool == MapTool::Polygon {
            window.focus(&self.focus, cx);
            if !self.vertices.is_empty() {
                return;
            }
        }
        let at = self.local(position);
        let handle = self
            .area
            .as_ref()
            .and_then(|shape| hit_handle(shape, &self.viewport, at))
            .filter(|h| match self.tool {
                MapTool::Select => *h != Handle::Move,
                MapTool::Polygon => matches!(h, Handle::Vertex(_)),
                MapTool::Box | MapTool::Circle => true,
            });
        self.drawing = match (handle, self.area.clone()) {
            (Some(handle), Some(original)) => Some(Drawing::Handle {
                handle,
                original,
                from: self.viewport.screen_to_lonlat(at),
            }),
            _ if matches!(self.tool, MapTool::Box | MapTool::Circle) => Some(Drawing::New {
                from: self.viewport.screen_to_world(at),
            }),
            _ => None,
        };
        if self.drawing.is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// The shape a drawing gives with the pointer at `at`, in view pixels.
    fn drawn_shape(&self, drawing: Drawing, at: ScreenPoint) -> Option<Shape> {
        match drawing {
            Drawing::New { from } => {
                let start = unproject(from);
                let to = unproject(self.viewport.screen_to_world(at));
                match self.tool {
                    MapTool::Box => Some(Shape::Box(box_from_drag(start, to))),
                    MapTool::Circle => Some(circle_from(start, to)),
                    MapTool::Select | MapTool::Polygon => None,
                }
            }
            Drawing::Handle {
                handle,
                original,
                from,
            } => Some(drag_handle(
                &original,
                handle,
                from,
                self.viewport.screen_to_lonlat(at),
            )),
        }
    }

    /// The pointer moved with a drawing under way: the shape follows it.
    fn draw_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drawing) = self.drawing.clone() else {
            return;
        };
        let at = self.local(position);
        if let Some(shape) = self.drawn_shape(drawing, at) {
            self.area = Some(shape);
            cx.notify();
        }
    }

    /// The button came up with a drawing under way: a drag gives the owner
    /// the new shape; a press that hardly moved changes nothing.
    fn finish_drawing(&mut self, position: Point<Pixels>, moved: bool, cx: &mut Context<Self>) {
        let Some(drawing) = self.drawing.take() else {
            return;
        };
        let shape = moved
            .then(|| self.drawn_shape(drawing, self.local(position)))
            .flatten();
        match shape {
            Some(shape) => self.accept_shape(shape, cx),
            None => self.area = self.set_area.clone(),
        }
        cx.notify();
    }

    fn accept_shape(&mut self, shape: Shape, cx: &mut Context<Self>) {
        self.area_error = None;
        if let Shape::Polygon(points) = &shape {
            let ring: Vec<_> = points.iter().map(|v| (v.lon, v.lat)).collect();
            if let Err(reason) = relatitor_core::explore::polygon::Ring::new(&ring) {
                self.area = self.set_area.clone();
                self.area_error = Some(format!("Cannot apply this area because {reason}."));
                cx.notify();
                return;
            }
        }
        self.area = Some(shape.clone());
        cx.emit(MapEvent::AreaChanged(shape));
        cx.notify();
    }

    /// The first click of a double-click already added the final vertex.
    pub fn close_polygon(&mut self, cx: &mut Context<Self>) {
        if self.tool != MapTool::Polygon || self.vertices.is_empty() {
            return;
        }
        if self.vertices.len() < 3 {
            self.area_error = Some("Add at least three vertices to close the polygon.".into());
            cx.notify();
            return;
        }
        let points = std::mem::take(&mut self.vertices);
        self.accept_shape(Shape::Polygon(points), cx);
    }

    /// Escape: drops the drawing under way, if any, and shows the area set.
    pub fn cancel_drawing(&mut self, cx: &mut Context<Self>) {
        if self.drawing.take().is_some() || !self.vertices.is_empty() || self.area_error.is_some() {
            self.vertices.clear();
            self.area_error = None;
            self.drag = None;
            self.press = None;
            self.area = self.set_area.clone();
            cx.emit(MapEvent::AreaCancelled);
            cx.notify();
        }
    }

    /// The dot or line under the pointer.
    pub fn hovered(&self) -> Option<&DotRef> {
        self.hovered.as_ref().map(|(target, _)| target)
    }

    /// The tooltip anchor in view pixels, on the copy the pointer hit.
    pub fn hover_anchor(&self) -> Option<ScreenPoint> {
        self.hovered.as_ref().map(|(_, at)| *at)
    }

    /// The dot or line at `position` in window coordinates, on any copy.
    pub fn dot_at(&self, position: Point<Pixels>) -> Option<DotRef> {
        self.hit_at(position).map(|(target, _)| target)
    }

    fn hit_at(&self, position: Point<Pixels>) -> Option<(DotRef, ScreenPoint)> {
        let bounds = self.bounds?;
        if !bounds.contains(&position) {
            return None;
        }
        let at = self.local(position);
        let on_screen = dots_on_screen(&self.overlays, &self.viewport);
        let points: Vec<(f64, f64, f32)> = on_screen.iter().map(|(_, _, p)| *p).collect();
        if let Some(found) = hit(&points, (at.x, at.y)) {
            let (layer, dot, (x, y, _)) = on_screen[found];
            return Some((
                (self.overlays[layer].id.clone(), dot),
                ScreenPoint::new(x, y),
            ));
        }
        // Under the dots, a line between places (issue #51).
        let arcs = arcs_on_screen(&self.overlays, &self.viewport);
        let curves: Vec<(Vec<(f64, f64)>, f32)> =
            arcs.iter().map(|(_, _, p, w)| (p.clone(), *w)).collect();
        let Some(found) = line_hit(&curves, (at.x, at.y)) else {
            if self.tool != MapTool::Select {
                return None;
            }
            let id = self
                .shading
                .as_ref()?
                .hit(self.viewport.screen_to_lonlat(at))?;
            return Some(((REGION_LAYER.into(), id), at));
        };
        let (layer, arc, points, _) = &arcs[found];
        let (x, y) = points[points.len() / 2];
        // A clipped curve may have its midpoint outside the viewport.
        let anchor = if (0. ..=self.viewport.width()).contains(&x)
            && (0. ..=self.viewport.height()).contains(&y)
        {
            ScreenPoint::new(x, y)
        } else {
            at
        };
        Some(((self.overlays[*layer].id.clone(), *arc), anchor))
    }

    /// The pointer moved: unless the map is being dragged, tells the owner
    /// when the dot, line or visible copy under it changes.
    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if (self.drag.is_some() || self.drawing.is_some()) && event.dragging() {
            return;
        }
        let over = self.hit_at(event.position);
        if over != self.hovered {
            self.hovered = over;
            cx.emit(MapEvent::Hover(self.hovered().cloned()));
            cx.notify();
        }
    }

    /// The left button came up: a press that hardly moved is a click.
    fn released(&mut self, position: Point<Pixels>, double: bool, cx: &mut Context<Self>) {
        self.end_drag();
        let Some(pressed) = self.press.take() else {
            // A drawing cancelled by Escape ends here.
            self.drawing = None;
            return;
        };
        let moved = position - pressed;
        let slop = px(CLICK_SLOP);
        let click = moved.x.abs() <= slop && moved.y.abs() <= slop;
        if click && self.tool == MapTool::Polygon && self.drawing.is_none() {
            if double {
                self.close_polygon(cx);
            } else {
                self.area_error = None;
                self.vertices
                    .push(self.viewport.screen_to_lonlat(self.local(position)));
                cx.notify();
            }
            return;
        }
        self.finish_drawing(position, !click, cx);
        if click {
            cx.emit(MapEvent::Click(self.dot_at(position)));
        }
    }

    fn drag_to(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(last) = self.drag else { return };
        if !event.dragging() {
            self.drag = None;
            return;
        }
        if self.drawing.is_some() {
            self.drag = Some(event.position);
            self.draw_to(event.position, cx);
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

    /// Each arc's start, control point and end at the last paint, in window
    /// coordinates.
    #[cfg(test)]
    pub fn painted_arcs(&self) -> Vec<ArcControl> {
        self.painted_arcs.borrow().clone()
    }
}

/// The overlay layer a search area is drawn as: the selection colour with a
/// light wash and a dashed outline.
pub fn area_layer(shape: Shape) -> OverlayLayer {
    let shape = match shape {
        Shape::Polygon(vertices) => OverlayShape::Area(vec![vertices]),
        Shape::Box(bbox) => OverlayShape::SearchBox(bbox),
        Shape::Circle { centre, metres } => OverlayShape::SearchCircle { centre, metres },
    };
    OverlayLayer::new(AREA_LAYER, shape, OverlayColour::Selection)
}

/// Paints the handles of `shape`: small squares in the selection colour with
/// a ring in the ground colour, on every copy of the world that shows them.
fn paint_handles(
    shape: &Shape,
    viewport: &Viewport,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
) {
    let half = HANDLE_SIZE / 2.;
    let side = px(HANDLE_SIZE as f32);
    for (_, at) in area::handles(shape, viewport) {
        for offset in viewport.copy_offsets(at.x - half, at.x + half) {
            let corner =
                bounds.origin + point(px((at.x + offset - half) as f32), px((at.y - half) as f32));
            window.paint_quad(quad(
                Bounds::new(corner, size(side, side)),
                px(1.),
                theme.select,
                px(1.),
                theme.ground,
                BorderStyle::Solid,
            ));
        }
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
        let shading = self.shading.clone();
        let highlights = self.highlights.clone();
        let area = if self.vertices.is_empty() {
            self.area.clone()
        } else {
            Some(Shape::Polygon(self.vertices.clone()))
        };
        let unfinished = !self.vertices.is_empty();
        let widths = self.basemap.widths();
        let scale_units = self.scale_units;
        #[cfg(test)]
        let (painted, painted_labels, painted_scale) = (
            self.painted_points.clone(),
            self.painted_labels.clone(),
            self.painted_scale.clone(),
        );
        #[cfg(test)]
        let painted_arcs = self.painted_arcs.clone();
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
                        let mut frame = frame(geometry, &viewport);
                        basemap::paint_layers(
                            &frame,
                            bounds,
                            &theme,
                            window,
                            shading.as_deref(),
                            &viewport,
                        );
                        basemap::paint_matches(
                            &highlights,
                            &mut frame,
                            &viewport,
                            bounds,
                            &theme,
                            window,
                            shading.is_none(),
                        );
                        let occupied = occupied_rects(&overlays, &viewport);
                        basemap::paint_labels(
                            &frame, &occupied, &widths, bounds, &theme, window, cx,
                        )
                    });
                    if let Some(shape) = area.as_ref() {
                        let layer = match shape {
                            Shape::Polygon(points) if unfinished => OverlayLayer::new(
                                AREA_LAYER,
                                OverlayShape::Line(points.clone()),
                                OverlayColour::Selection,
                            ),
                            _ => area_layer(shape.clone()),
                        };
                        paint_layer(&layer, &viewport, bounds, &theme, window);
                    }
                    let mut centres = Vec::new();
                    for layer in overlays.iter() {
                        centres.extend(paint_layer(layer, &viewport, bounds, &theme, window));
                    }
                    if let Some(shape) = area {
                        paint_handles(&shape, &viewport, bounds, &theme, window);
                    }
                    let scale = basemap::paint_furniture(
                        &viewport,
                        scale_units,
                        bounds,
                        &theme,
                        window,
                        cx,
                    );
                    #[cfg(test)]
                    {
                        *painted.borrow_mut() = centres;
                        *painted_labels.borrow_mut() = labels.unwrap_or_default();
                        *painted_scale.borrow_mut() = scale.map(|s| s.label);
                        let window_at =
                            |(x, y): (f64, f64)| bounds.origin + point(px(x as f32), px(y as f32));
                        *painted_arcs.borrow_mut() = overlay::arc_controls(&overlays, &viewport)
                            .into_iter()
                            .map(|(a, c, b)| (window_at(a), window_at(c), window_at(b)))
                            .collect();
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
                        let _ = weak.update(cx, |map, cx| {
                            map.released(event.position, event.click_count == 2, cx)
                        });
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
        let drawing_tool = self.tool != MapTool::Select;
        div()
            .id("map")
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .on_action(cx.listener(|map, _: &CancelDrawing, _, cx| map.cancel_drawing(cx)))
            .relative()
            .size_full()
            .overflow_hidden()
            .when(drawing_tool, |map| map.cursor_crosshair())
            .when(!drawing_tool && pointing, |map| map.cursor_pointer())
            .when(!drawing_tool && !pointing, |map| map.cursor_grab())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|map, event: &MouseDownEvent, window, cx| {
                    map.pressed(event.position, window, cx)
                }),
            )
            .on_scroll(cx.listener(|map, event: &ScrollEvent, _, cx| map.scroll(event, cx)))
            .on_pinch(cx.listener(|map, event: &PinchEvent, _, cx| map.pinch(event, cx)))
            .child(map)
            .child(controls)
            .when(self.area_error.is_some() || self.tool == MapTool::Polygon, |map| {
                let hint = self.area_error.clone().unwrap_or_else(|| {
                    format!("{} vertices · Click to add · Double-click or Enter to close · Esc to cancel",self.vertices.len())
                });
                map.child(crate::typography::SMALL.apply(div()).absolute().top(px(8.)).left(px(8.))
                    .debug_selector(|| "map-polygon-hint".into())
                    .when(self.area_error.is_some(),|d| d.debug_selector(|| "map-polygon-error".into()))
                    .bg(with_alpha(theme.raised,0.95)).px(px(8.)).py(px(4.)).rounded(px(5.))
                    .text_color(if self.area_error.is_some() {theme.warn} else {theme.text}).child(hint))
            })
    }
}

#[cfg(test)]
mod tests;
