//! Popovers: a floating panel beside a trigger, for a few settings or details,
//! such as the query toolbar's Params.
//!
//! ```ignore
//! Popover::new("params", self.params_open)
//!     .trigger(
//!         Button::new("params-button", "Params").on_click(cx.listener(|this, _, _, cx| {
//!             this.params_open = !this.params_open;
//!             cx.notify();
//!         })),
//!     )
//!     .content(popover_panel(cx.theme()).child(SectionCaption::new("Parameters")))
//!     .on_dismiss(cx.listener(|this, _, _, cx| {
//!         this.params_open = false;
//!         cx.notify();
//!     }))
//! ```
//!
//! The popover is controlled: its owner keeps whether it is open. GPUI draws the
//! panel in a deferred layer above the rest of the window. The panel never covers
//! its trigger while there is room for it: it opens below the trigger, lined up
//! with its left edge and [`GAP`] away, and flips above the trigger when it does
//! not fit below but fits above. It slides sideways to stay [`MARGIN`] inside the
//! window. Only when it fits on neither side does it take the side with more room
//! and slide back into the window, over part of the trigger. [`place_panel`] is
//! that rule, and is unit-tested; the popover measures its trigger and its panel
//! in the frame being drawn and applies it.
//!
//! A click outside the panel or Escape, while the focus is in the trigger or the
//! panel, dismisses it. The click outside is taken by the dismissal and does not
//! also reach what is under it, so clicking the trigger again closes the popover
//! rather than reopening it, and a click on the graph page only closes it.
//!
//! Over the graph page, popovers are GPUI elements on macOS only (ADR-0011).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Display, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    KeyBinding, LayoutId, Pixels, Point, Position, Size, Style, Window, actions, canvas, deferred,
    div, point, prelude::*, px,
};

use crate::theme::Theme;
use crate::typography::BODY;

use super::interaction::overlay_shadow;

actions!(
    popover,
    [
        /// Close the popover.
        Dismiss
    ]
);

/// The key context of a popover and its trigger.
pub const CONTEXT: &str = "Popover";

/// Escape dismisses, in the popover's context only (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    vec![KeyBinding::new("escape", Dismiss, Some(CONTEXT))]
}

/// The width of a popover panel, from the design brief's `.popover`.
pub const PANEL_WIDTH: f32 = 232.;

/// The space between the trigger and the panel, in logical pixels.
pub const GAP: f32 = 4.;

/// The least space between the panel and the window's edges, in logical pixels.
pub const MARGIN: f32 = 8.;

/// The panel's box, for building a popover's content. The gallery also draws it
/// in place to show an open popover without a click.
pub fn popover_panel(theme: &Theme) -> Div {
    BODY.apply(div())
        .flex()
        .flex_col()
        .gap(px(7.))
        .w(px(PANEL_WIDTH))
        .p(px(10.))
        .rounded(px(8.))
        .bg(theme.ground)
        .text_color(theme.text)
        .border_1()
        .border_color(theme.line_strong)
        .shadow(overlay_shadow(theme))
}

/// Which side of its trigger a panel opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelSide {
    Below,
    Above,
}

/// Where a panel goes: its top-left corner in window coordinates, and its side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub origin: Point<Pixels>,
    pub side: PanelSide,
}

/// Places a panel of size `panel` beside `trigger`, in a window of size `window`.
/// See the module documentation for the rule. `gap` is the space between the
/// trigger and the panel; `margin` the least space left to the window's edges.
pub fn place_panel(
    trigger: Bounds<Pixels>,
    panel: Size<Pixels>,
    window: Size<Pixels>,
    gap: Pixels,
    margin: Pixels,
) -> Placement {
    let below = trigger.bottom() + gap;
    let above = trigger.top() - gap - panel.height;
    let room_below = window.height - margin - below;
    let room_above = trigger.top() - gap - margin;
    let side = if panel.height <= room_below {
        PanelSide::Below
    } else if panel.height <= room_above {
        PanelSide::Above
    } else if room_below >= room_above {
        PanelSide::Below
    } else {
        PanelSide::Above
    };
    let mut y = match side {
        PanelSide::Below => below,
        PanelSide::Above => above,
    };
    // Only a panel that fits on neither side moves here, over part of the trigger.
    // One taller than the window keeps its top edge in view.
    y = y.min(window.height - margin - panel.height).max(margin);
    // Lined up with the trigger's left edge, then kept inside the window. One wider
    // than the window keeps its left edge in view.
    let x = trigger
        .left()
        .min(window.width - margin - panel.width)
        .max(margin);
    Placement {
        origin: point(x, y),
        side,
    }
}

type DismissHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// The trigger's bounds in the frame being drawn, written when the trigger is laid
/// out and read when the panel, drawn later in a deferred layer, is placed.
type TriggerBounds = Rc<Cell<Option<Bounds<Pixels>>>>;

/// A trigger and, when open, its floating panel. See the module documentation.
#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    open: bool,
    trigger: Option<AnyElement>,
    content: Option<AnyElement>,
    on_dismiss: Option<DismissHandler>,
}

impl Popover {
    pub fn new(id: impl Into<ElementId>, open: bool) -> Self {
        Self {
            id: id.into(),
            open,
            trigger: None,
            content: None,
            on_dismiss: None,
        }
    }

    /// What opens the popover, usually a button whose click toggles it.
    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    /// The panel's content. Build it on [`popover_panel`].
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Called when a click outside or Escape asks to close the popover.
    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Popover {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let dismiss = self.on_dismiss;
        let open = self.open;
        let trigger_bounds = TriggerBounds::default();
        div()
            .id(self.id)
            .relative()
            .flex()
            .flex_col()
            .items_start()
            .flex_none()
            .key_context(CONTEXT)
            .when_some(dismiss.clone().filter(|_| open), |this, handler| {
                this.on_action(move |_: &Dismiss, window, cx| handler(window, cx))
            })
            .children(self.trigger)
            .when(open, |this| {
                // The popover's own box holds only the trigger: the panel's layer
                // is taken out of the flow, so this measures the trigger.
                let measured = trigger_bounds.clone();
                let measure = canvas(
                    move |bounds, _, _| measured.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full();
                let panel = div()
                    .children(self.content)
                    .when_some(dismiss, |this, handler| {
                        this.on_mouse_down_out(move |_, window, cx| {
                            handler(window, cx);
                            cx.stop_propagation();
                        })
                    });
                this.child(measure).child(
                    deferred(PanelLayer {
                        trigger: trigger_bounds,
                        panel: panel.into_any_element(),
                    })
                    .with_priority(1),
                )
            })
    }
}

/// The panel's layer: lays the panel out at its own size, then moves it to where
/// [`place_panel`] puts it beside the trigger.
struct PanelLayer {
    trigger: TriggerBounds,
    panel: AnyElement,
}

impl Element for PanelLayer {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let panel = self.panel.request_layout(window, cx);
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            ..Style::default()
        };
        (window.request_layout(style, [panel], cx), panel)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        panel: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let size = window.layout_bounds(*panel).size;
        // The trigger is laid out before any deferred layer, so its bounds are
        // this frame's. Without them, the panel opens where its layer is.
        let trigger = self.trigger.get().unwrap_or(Bounds {
            origin: bounds.origin,
            size: Size::default(),
        });
        // On Linux the client inset is the window's transparent shadow.
        let margin = px(MARGIN) + window.client_inset().unwrap_or_default();
        let placement = place_panel(trigger, size, window.viewport_size(), px(GAP), margin);
        let offset = placement.origin - bounds.origin;
        let offset = point(offset.x.round(), offset.y.round());
        window.with_element_offset(offset, |window| self.panel.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.panel.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Modifiers, MouseButton, TestAppContext, VisualTestContext, size};

    use crate::theme;
    use relatitor_core::settings::ThemeChoice;

    #[test]
    fn escape_is_bound_only_in_the_popover_context() {
        for binding in key_bindings() {
            assert_eq!(binding.predicate().expect("a context").to_string(), CONTEXT);
        }
    }

    fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    fn place(trigger: Bounds<Pixels>, panel: (f32, f32), window: (f32, f32)) -> Placement {
        place_panel(
            trigger,
            size(px(panel.0), px(panel.1)),
            size(px(window.0), px(window.1)),
            px(GAP),
            px(MARGIN),
        )
    }

    fn covers(trigger: Bounds<Pixels>, placement: Placement, panel: (f32, f32)) -> bool {
        trigger.intersects(&Bounds::new(
            placement.origin,
            size(px(panel.0), px(panel.1)),
        ))
    }

    #[test]
    fn a_panel_with_room_opens_below_its_trigger_on_its_left_edge() {
        let trigger = bounds(100., 100., 80., 28.);
        let placed = place(trigger, (232., 200.), (800., 600.));
        assert_eq!(placed.side, PanelSide::Below);
        assert_eq!(placed.origin, point(px(100.), px(132.)));
        assert!(!covers(trigger, placed, (232., 200.)));
    }

    #[test]
    fn a_panel_with_no_room_below_flips_above() {
        let trigger = bounds(100., 500., 80., 28.);
        let placed = place(trigger, (232., 200.), (800., 600.));
        assert_eq!(placed.side, PanelSide::Above);
        assert_eq!(placed.origin, point(px(100.), px(296.)));
        assert!(!covers(trigger, placed, (232., 200.)));
    }

    #[test]
    fn a_panel_that_just_fits_below_stays_below() {
        // 128 + 4 + 460 = 592, the window's height less the margin.
        let trigger = bounds(100., 100., 80., 28.);
        let placed = place(trigger, (232., 460.), (800., 600.));
        assert_eq!(placed.side, PanelSide::Below);
        assert_eq!(placed.origin.y, px(132.));
    }

    #[test]
    fn a_panel_that_fits_nowhere_takes_the_side_with_more_room() {
        let panel = (232., 500.);
        // 88 px above, 460 px below: below, slid up into the window.
        let high = place(bounds(100., 100., 80., 28.), panel, (800., 600.));
        assert_eq!(high.side, PanelSide::Below);
        assert_eq!(high.origin.y, px(92.));
        // 460 px above, 88 px below: above, slid down into the window.
        let low = place(bounds(100., 472., 80., 28.), panel, (800., 600.));
        assert_eq!(low.side, PanelSide::Above);
        assert_eq!(low.origin.y, px(MARGIN));
    }

    #[test]
    fn a_panel_stays_inside_the_side_margins() {
        let near_right = place(bounds(700., 100., 80., 28.), (232., 100.), (800., 600.));
        assert_eq!(near_right.origin.x, px(800. - MARGIN - 232.));
        let near_left = place(bounds(2., 100., 80., 28.), (232., 100.), (800., 600.));
        assert_eq!(near_left.origin.x, px(MARGIN));
    }

    #[test]
    fn a_panel_larger_than_the_window_keeps_its_top_left_in_view() {
        let placed = place(bounds(100., 100., 80., 28.), (500., 900.), (400., 600.));
        assert_eq!(placed.origin, point(px(MARGIN), px(MARGIN)));
    }

    /// A popover held open with its trigger at `at`, in a test window.
    struct Held {
        at: Point<Pixels>,
        open: bool,
        dismissed: usize,
        behind: usize,
    }

    impl Render for Held {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("behind")
                .size_full()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.behind += 1),
                )
                .child(
                    div().absolute().left(self.at.x).top(self.at.y).child(
                        Popover::new("held", self.open)
                            .trigger(
                                div()
                                    .debug_selector(|| "TRIGGER".into())
                                    .w(px(80.))
                                    .h(px(28.)),
                            )
                            .content(
                                div()
                                    .debug_selector(|| "PANEL".into())
                                    .w(px(PANEL_WIDTH))
                                    .h(px(160.)),
                            )
                            .on_dismiss({
                                let this = cx.entity().downgrade();
                                move |_, cx| {
                                    this.update(cx, |this, cx| {
                                        this.open = false;
                                        this.dismissed += 1;
                                        cx.notify();
                                    })
                                    .ok();
                                }
                            }),
                    ),
                )
        }
    }

    fn open_at(
        at: Point<Pixels>,
        cx: &mut TestAppContext,
    ) -> (gpui::Entity<Held>, &mut VisualTestContext) {
        cx.update(|cx| theme::init_for_tests(ThemeChoice::Dark, cx));
        let (view, cx) = cx.add_window_view(|_, _| Held {
            at,
            open: true,
            dismissed: 0,
            behind: 0,
        });
        cx.simulate_resize(size(px(800.), px(600.)));
        cx.run_until_parked();
        (view, cx)
    }

    fn drawn(cx: &mut VisualTestContext) -> (Bounds<Pixels>, Bounds<Pixels>) {
        let trigger = cx.debug_bounds("TRIGGER").expect("the trigger is drawn");
        let panel = cx.debug_bounds("PANEL").expect("the panel is drawn");
        (trigger, panel)
    }

    #[gpui::test]
    fn the_open_panel_is_drawn_below_its_trigger(cx: &mut TestAppContext) {
        let (_, cx) = open_at(point(px(100.), px(100.)), cx);
        let (trigger, panel) = drawn(cx);
        assert!(!trigger.intersects(&panel), "{trigger:?} {panel:?}");
        assert_eq!(panel.origin, point(px(100.), px(132.)));
    }

    #[gpui::test]
    fn near_the_bottom_edge_the_panel_is_drawn_above(cx: &mut TestAppContext) {
        let (_, cx) = open_at(point(px(100.), px(540.)), cx);
        let (trigger, panel) = drawn(cx);
        assert!(!trigger.intersects(&panel), "{trigger:?} {panel:?}");
        assert_eq!(panel.bottom(), px(536.));
    }

    #[gpui::test]
    fn a_click_outside_dismisses_and_goes_no_further(cx: &mut TestAppContext) {
        let (view, cx) = open_at(point(px(100.), px(100.)), cx);
        cx.simulate_mouse_down(
            point(px(600.), px(500.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        cx.run_until_parked();
        let (dismissed, behind) = view.read_with(cx, |held, _| (held.dismissed, held.behind));
        assert_eq!(dismissed, 1);
        assert_eq!(
            behind, 0,
            "the closing click also reached the element behind"
        );
        // Closed, the next click reaches what is behind.
        cx.simulate_mouse_down(
            point(px(600.), px(500.)),
            MouseButton::Left,
            Modifiers::none(),
        );
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |held, _| held.behind), 1);
    }
}
