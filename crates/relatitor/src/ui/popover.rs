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
//! panel, dismisses it. When the popover opens without the focus in either, as
//! after a click on a control that takes no focus, the panel takes the focus
//! after the frame it opens in, so Escape still closes it; an owner that puts
//! the focus into the panel itself keeps it there, and an owner that keeps it in
//! the trigger, as the command palette keeps it in its search field, turns this
//! off with [`Popover::focus_on_open`]. When the panel took the focus on
//! opening, it gives the focus back on Escape, a click outside or a close by
//! the owner, provided the focus is still in the panel. An outside click only
//! dismisses the popover. Clicking the trigger again closes it, and a click on
//! the graph page does not reach the page.
//!
//! Over the graph page, popovers are GPUI elements on macOS only (ADR-0011).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Display, Div, Element, ElementId, Entity, FocusHandle,
    GlobalElementId, InspectorElementId, KeyBinding, LayoutId, Pixels, Point, Position, Size,
    Style, Window, actions, canvas, deferred, div, point, prelude::*, px,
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
    focus_on_open: bool,
    shrink_trigger: bool,
}

impl Popover {
    pub fn new(id: impl Into<ElementId>, open: bool) -> Self {
        Self {
            id: id.into(),
            open,
            trigger: None,
            content: None,
            on_dismiss: None,
            focus_on_open: true,
            shrink_trigger: false,
        }
    }

    /// Whether the panel takes the focus on the frame it opens (the default),
    /// when the owner has not put it in the panel. An owner that keeps the focus
    /// in the trigger, as the command palette keeps it in its search field,
    /// turns this off.
    pub fn focus_on_open(mut self, focus: bool) -> Self {
        self.focus_on_open = focus;
        self
    }

    /// Allow a flexible trigger to yield space to its siblings. The
    /// deferred panel still sizes independently of the trigger.
    pub fn shrink_trigger(mut self) -> Self {
        self.shrink_trigger = true;
        self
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

/// The panel's focus handle, kept across frames, whether the popover was open
/// in the last frame drawn, and where the focus was before the panel took it on
/// opening, to give it back on close (#185, #451).
struct PanelFocus {
    handle: FocusHandle,
    was_open: bool,
    restore_to: Option<FocusHandle>,
}

impl PanelFocus {
    fn restore(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(to) = self.restore_to.take()
            && self.handle.contains_focused(window, cx)
        {
            window.focus(&to, cx);
        }
    }
}

/// On the frame a popover opens, schedules moving the focus into its panel, so
/// that Escape reaches the popover even when the click that opened it did not
/// move the focus (#171). The move is deferred to the end of the effect cycle
/// that draws the frame, so the panel's handle is in the window's dispatch
/// tree by then. (`on_next_frame` would wait for the next frame request, which
/// GPUI's test platform never makes on its own.) The panel takes the focus only
/// if the focus is still where it was when the popover opened and not already
/// in the panel: an owner that put the focus into the panel itself, such as on
/// an input, keeps it.
///
/// Only when the panel itself takes the focus does it remember where the focus
/// was. When the owner closes it without a dismissal, the last frame's dispatch
/// tree still tells us whether the focus is inside the panel (#451).
fn update_panel_focus(
    id: &ElementId,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> (FocusHandle, Entity<PanelFocus>) {
    let state = window.use_keyed_state(id.clone(), cx, |_, cx| PanelFocus {
        handle: cx.focus_handle(),
        was_open: false,
        restore_to: None,
    });
    let (handle, opening) = state.update(cx, |state, cx| {
        let opening = open && !state.was_open;
        if !open && state.was_open {
            state.restore(window, cx);
        }
        state.was_open = open;
        (state.handle.clone(), opening)
    });
    if opening {
        let before = window.focused(cx);
        let panel = handle.clone();
        let remember = state.clone();
        window.defer(cx, move |window, cx| {
            if !panel.contains_focused(window, cx) && window.focused(cx) == before {
                if let Some(before) = before {
                    remember.update(cx, |state, _| state.restore_to = Some(before));
                }
                window.focus(&panel, cx);
            }
        });
    }
    (handle, state)
}

/// Wraps the owner's dismiss handler: when the panel took the focus on opening
/// and the focus is still in it, the focus first goes back where it was, then
/// the owner's handler runs, so an owner that moves the focus itself still wins.
fn restore_then(handler: DismissHandler, state: Entity<PanelFocus>) -> DismissHandler {
    Rc::new(move |window, cx| {
        state.update(cx, |state, cx| state.restore(window, cx));
        handler(window, cx);
    })
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.open;
        let trigger_bounds = TriggerBounds::default();
        let (panel_focus, focus_state) =
            update_panel_focus(&self.id, open && self.focus_on_open, window, cx);
        let dismiss = self
            .on_dismiss
            .map(|handler| restore_then(handler, focus_state));
        div()
            .id(self.id)
            .relative()
            .flex()
            .flex_col()
            .map(|this| {
                if self.shrink_trigger {
                    this.flex_initial().min_w_0().items_stretch()
                } else {
                    this.items_start().flex_none()
                }
            })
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
                    .track_focus(&panel_focus)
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

    /// How a test popover is opened.
    #[derive(Clone, Copy, PartialEq)]
    enum Opened {
        /// By its owner, with a trigger that takes no focus.
        FromOutside,
        /// By a click on a focusable button.
        ByButton,
        /// By its owner, which also focuses an input inside the panel.
        WithInputFocused,
    }

    /// A popover opened in one of the ways above, with Escape bound.
    struct Opener {
        how: Opened,
        open: bool,
        dismissed: usize,
        input: FocusHandle,
        /// Tracked by a box around the popover, to ask whether the focus is in
        /// its trigger or its panel.
        wrapper: FocusHandle,
        /// Tracked by a box outside the popover, to hold the focus before it
        /// opens.
        outside: FocusHandle,
    }

    impl Opener {
        fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            self.open = true;
            if self.how == Opened::WithInputFocused {
                window.focus(&self.input, cx);
            }
            cx.notify();
        }
    }

    impl Render for Opener {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let trigger = match self.how {
                Opened::ByButton => crate::ui::button::Button::new("opener", "Open")
                    .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)))
                    .into_any_element(),
                _ => div()
                    .debug_selector(|| "TRIGGER".into())
                    .w(px(80.))
                    .h(px(28.))
                    .into_any_element(),
            };
            let outside = div()
                .debug_selector(|| "OUTSIDE".into())
                .track_focus(&self.outside)
                .absolute()
                .left(px(600.))
                .top(px(40.))
                .w(px(80.))
                .h(px(28.));
            div().size_full().p(px(40.)).child(outside).child(
                div().track_focus(&self.wrapper).child(
                    Popover::new("opener-popover", self.open)
                        .trigger(trigger)
                        .content(
                            div()
                                .debug_selector(|| "PANEL".into())
                                .w(px(PANEL_WIDTH))
                                .h(px(120.))
                                .child(
                                    div()
                                        .debug_selector(|| "INPUT".into())
                                        .track_focus(&self.input)
                                        .h(px(24.)),
                                )
                                .child(
                                    div()
                                        .id("item")
                                        .tab_index(0)
                                        .debug_selector(|| "ITEM".into())
                                        .h(px(24.))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open = false;
                                            cx.notify();
                                        })),
                                ),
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

    fn opener(
        how: Opened,
        cx: &mut TestAppContext,
    ) -> (gpui::Entity<Opener>, &mut VisualTestContext) {
        cx.update(|cx| {
            theme::init_for_tests(ThemeChoice::Dark, cx);
            crate::ui::init(cx);
        });
        let (view, cx) = cx.add_window_view(|_, cx| Opener {
            how,
            open: false,
            dismissed: 0,
            input: cx.focus_handle(),
            wrapper: cx.focus_handle(),
            outside: cx.focus_handle(),
        });
        cx.simulate_resize(size(px(800.), px(600.)));
        cx.run_until_parked();
        (view, cx)
    }

    fn open_from_outside(view: &gpui::Entity<Opener>, cx: &mut VisualTestContext) {
        view.update_in(cx, |this, window, cx| this.open(window, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("PANEL").is_some(), "the panel is drawn");
    }

    fn press_escape(view: &gpui::Entity<Opener>, cx: &mut VisualTestContext) -> usize {
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        view.read_with(cx, |this, _| this.dismissed)
    }

    #[gpui::test]
    fn escape_closes_a_popover_opened_without_the_focus(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::FromOutside, cx);
        let focus = cx.update(|window, cx| window.focused(cx));
        assert!(focus.is_none(), "nothing has the focus before it opens");
        open_from_outside(&view, cx);
        assert_eq!(press_escape(&view, cx), 1);
        assert!(cx.debug_bounds("PANEL").is_none(), "closed");
    }

    #[gpui::test]
    fn escape_closes_a_popover_opened_by_a_button(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::ByButton, cx);
        // The button is the popover's trigger, at the wrapper's 40 px padding.
        cx.simulate_click(point(px(50.), px(50.)), Modifiers::none());
        cx.run_until_parked();
        assert!(
            view.read_with(cx, |this, _| this.open),
            "the button opens it"
        );
        let inside = view.read_with(cx, |this, _| this.wrapper.clone());
        let in_popover = cx.update(|window, cx| inside.contains_focused(window, cx));
        assert!(in_popover, "the focus is in the trigger or the panel");
        assert_eq!(press_escape(&view, cx), 1);
        assert!(cx.debug_bounds("PANEL").is_none(), "closed");
    }

    #[gpui::test]
    fn an_input_focused_by_the_owner_keeps_the_focus(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::WithInputFocused, cx);
        open_from_outside(&view, cx);
        // Two more frames, past the one in which the panel could take the focus.
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let input = view.read_with(cx, |this, _| this.input.clone());
        let kept = cx.update(|window, _| input.is_focused(window));
        assert!(kept, "the input keeps the focus");
        assert_eq!(press_escape(&view, cx), 1);
    }

    #[gpui::test]
    fn the_panel_takes_the_focus_only_when_it_opens(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::FromOutside, cx);
        open_from_outside(&view, cx);
        // The owner moves the focus elsewhere while the popover stays open.
        let elsewhere = view.read_with(cx, |this, _| this.wrapper.clone());
        cx.update(|window, cx| window.focus(&elsewhere, cx));
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let still = cx.update(|window, _| elsewhere.is_focused(window));
        assert!(still, "a later frame does not take the focus back");
    }

    /// Focuses the box outside the popover and returns its handle.
    fn focus_outside(view: &gpui::Entity<Opener>, cx: &mut VisualTestContext) -> FocusHandle {
        let outside = view.read_with(cx, |this, _| this.outside.clone());
        cx.update(|window, cx| window.focus(&outside, cx));
        cx.run_until_parked();
        assert!(cx.update(|window, _| outside.is_focused(window)));
        outside
    }

    /// Whether the panel itself has the focus: inside the wrapper, but neither
    /// the wrapper nor the input.
    fn panel_has_focus(view: &gpui::Entity<Opener>, cx: &mut VisualTestContext) -> bool {
        let (wrapper, input) =
            view.read_with(cx, |this, _| (this.wrapper.clone(), this.input.clone()));
        cx.update(|window, cx| {
            wrapper.contains_focused(window, cx)
                && !wrapper.is_focused(window)
                && !input.is_focused(window)
        })
    }

    #[gpui::test]
    fn escape_gives_the_focus_back_to_where_it_was(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::FromOutside, cx);
        let outside = focus_outside(&view, cx);
        open_from_outside(&view, cx);
        assert!(panel_has_focus(&view, cx), "the panel takes the focus");
        assert_eq!(press_escape(&view, cx), 1);
        assert!(cx.debug_bounds("PANEL").is_none(), "closed");
        let back = cx.update(|window, _| outside.is_focused(window));
        assert!(
            back,
            "the focus is back where it was before the popover opened"
        );
    }

    #[gpui::test]
    fn a_click_outside_gives_the_focus_back(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::FromOutside, cx);
        let outside = focus_outside(&view, cx);
        open_from_outside(&view, cx);
        assert!(panel_has_focus(&view, cx), "the panel takes the focus");
        // An empty point, far from the outside box, the trigger and the panel.
        cx.simulate_click(point(px(600.), px(500.)), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |this, _| this.dismissed), 1);
        let back = cx.update(|window, _| outside.is_focused(window));
        assert!(
            back,
            "the focus is back where it was before the popover opened"
        );
    }

    #[gpui::test]
    fn picking_an_item_gives_the_focus_back(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::FromOutside, cx);
        for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
            cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
            let outside = focus_outside(&view, cx);
            open_from_outside(&view, cx);
            assert!(panel_has_focus(&view, cx));
            let item = cx.debug_bounds("ITEM").expect("the item is drawn");
            cx.simulate_click(item.center(), Modifiers::none());
            cx.run_until_parked();
            assert!(cx.debug_bounds("PANEL").is_none(), "the item closed it");
            assert_eq!(view.read_with(cx, |this, _| this.dismissed), 0);
            assert!(
                cx.update(|window, _| outside.is_focused(window)),
                "{choice:?}"
            );
        }
    }

    #[gpui::test]
    fn the_owner_can_move_the_focus_when_closing(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::FromOutside, cx);
        let elsewhere = view.read_with(cx, |this, _| this.wrapper.clone());
        for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
            cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
            focus_outside(&view, cx);
            open_from_outside(&view, cx);
            assert!(panel_has_focus(&view, cx));
            view.update_in(cx, |this, window, cx| {
                this.open = false;
                window.focus(&elsewhere, cx);
                cx.notify();
            });
            cx.run_until_parked();
            assert!(cx.debug_bounds("PANEL").is_none());
            assert!(
                cx.update(|window, _| elsewhere.is_focused(window)),
                "{choice:?}"
            );
        }
    }

    #[gpui::test]
    fn an_input_focused_by_the_owner_gets_nothing_back(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::WithInputFocused, cx);
        let outside = focus_outside(&view, cx);
        open_from_outside(&view, cx);
        let input = view.read_with(cx, |this, _| this.input.clone());
        assert!(cx.update(|window, _| input.is_focused(window)));
        assert_eq!(press_escape(&view, cx), 1);
        let moved = cx.update(|window, _| outside.is_focused(window));
        assert!(!moved, "the popover does not move a focus its owner placed");
    }

    #[gpui::test]
    fn focus_moved_away_while_open_is_left_alone(cx: &mut TestAppContext) {
        let (view, cx) = opener(Opened::FromOutside, cx);
        let outside = focus_outside(&view, cx);
        open_from_outside(&view, cx);
        assert!(panel_has_focus(&view, cx), "the panel takes the focus");
        // The focus leaves the panel while the popover stays open.
        let elsewhere = view.read_with(cx, |this, _| this.wrapper.clone());
        cx.update(|window, cx| window.focus(&elsewhere, cx));
        cx.run_until_parked();
        cx.simulate_click(point(px(600.), px(500.)), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(view.read_with(cx, |this, _| this.dismissed), 1);
        let stayed = cx.update(|window, _| elsewhere.is_focused(window));
        assert!(stayed, "the focus stays where it was moved");
        assert!(!cx.update(|window, _| outside.is_focused(window)));
    }
}
