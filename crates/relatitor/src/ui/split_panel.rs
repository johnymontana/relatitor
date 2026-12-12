//! Split panels: two panes with a divider between them that the pointer can drag
//! and the keyboard can move.
//!
//! ```ignore
//! // Once, in the owner's constructor:
//! let split = cx.new(|_| SplitState::new(Axis::Horizontal, 0.3));
//! // In render:
//! SplitPanel::new("query-split", &self.split)
//!     .first(sidebar)
//!     .second(results)
//! ```
//!
//! The divider's position lives in a [`SplitState`] entity so that it survives
//! redraws; the owner can save [`SplitState::fraction`]. The divider is a tab stop;
//! with the focus on it, the arrow keys move it, bound in the `SplitDivider` key
//! context only (ADR-0010). Neither pane is made smaller than [`MIN_PANE`].

use gpui::{
    App, AppContext as _, Axis, Bounds, Context, ElementId, Empty, Entity, KeyBinding, Pixels,
    Point, Render, Rgba, Window, actions, div, prelude::*, px, relative,
};

use crate::theme::{ActiveTheme, Theme, with_alpha};

use super::interaction::{DISABLED_OPACITY, Interaction, focus_ring};

actions!(
    split_panel,
    [
        /// Move the divider toward the start: the first pane shrinks.
        ShrinkFirst,
        /// Move the divider toward the end: the first pane grows.
        GrowFirst,
    ]
);

/// The key context of a focused divider.
pub const CONTEXT: &str = "SplitDivider";

/// How far one arrow key moves the divider, as a fraction of the whole.
pub const KEY_STEP: f32 = 0.05;

/// The smallest a pane may be, in logical pixels.
pub const MIN_PANE: f32 = 80.;

/// The width of the divider's grip, which is wider than the line it draws.
pub const GRIP: f32 = 7.;

/// The arrow keys, in the divider's context (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    vec![
        KeyBinding::new("left", ShrinkFirst, context),
        KeyBinding::new("up", ShrinkFirst, context),
        KeyBinding::new("right", GrowFirst, context),
        KeyBinding::new("down", GrowFirst, context),
    ]
}

/// Where a split's divider sits.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitState {
    axis: Axis,
    /// The first pane's share of the whole, from 0 to 1.
    fraction: f32,
    /// The size of the whole at the last drag, to keep panes above the minimum.
    extent: Option<f32>,
}

impl SplitState {
    /// Panes side by side ([`Axis::Horizontal`]) or stacked ([`Axis::Vertical`]),
    /// the first taking `fraction` of the whole.
    pub fn new(axis: Axis, fraction: f32) -> Self {
        Self {
            axis,
            fraction: fraction.clamp(0., 1.),
            extent: None,
        }
    }

    /// The first pane's share of the whole.
    pub fn fraction(&self) -> f32 {
        self.fraction
    }

    /// The fraction that puts the divider at `position` within `bounds`, keeping
    /// both panes at least [`MIN_PANE`] when there is room.
    pub fn fraction_at(axis: Axis, position: Point<Pixels>, bounds: Bounds<Pixels>) -> f32 {
        let (offset, extent) = match axis {
            Axis::Horizontal => (position.x - bounds.left(), bounds.size.width),
            Axis::Vertical => (position.y - bounds.top(), bounds.size.height),
        };
        clamp_fraction(
            f32::from(offset) / f32::from(extent).max(1.),
            f32::from(extent),
        )
    }

    /// Moves the divider to `position`.
    pub fn drag_to(&mut self, position: Point<Pixels>, bounds: Bounds<Pixels>) {
        self.fraction = Self::fraction_at(self.axis, position, bounds);
        self.extent = Some(f32::from(match self.axis {
            Axis::Horizontal => bounds.size.width,
            Axis::Vertical => bounds.size.height,
        }));
    }

    /// Moves the divider by `delta`, a fraction of the whole.
    pub fn nudge(&mut self, delta: f32) {
        let extent = self.extent.unwrap_or(0.);
        self.fraction = clamp_fraction(self.fraction + delta, extent);
    }
}

/// `fraction` kept inside 0 to 1, and inside the range that leaves both panes
/// [`MIN_PANE`] of `extent` when the whole is big enough for that.
pub fn clamp_fraction(fraction: f32, extent: f32) -> f32 {
    let fraction = fraction.clamp(0., 1.);
    if extent < MIN_PANE * 2. + GRIP {
        return fraction;
    }
    let min = MIN_PANE / extent;
    fraction.clamp(min, 1. - min)
}

/// The colour of the divider's line in `state`.
pub fn divider_colour(state: Interaction, theme: &Theme) -> Rgba {
    match state {
        Interaction::Rest | Interaction::Focused | Interaction::Disabled => theme.line,
        Interaction::Hover => theme.line_strong,
        Interaction::Pressed => theme.accent,
    }
}

/// What is dragged while the divider moves: the split it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DraggedDivider(gpui::EntityId);

/// An empty view to stand for the divider while it is dragged.
struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Two panes and a divider. See the module documentation for an example.
#[derive(IntoElement)]
pub struct SplitPanel {
    id: ElementId,
    state: Entity<SplitState>,
    first: Option<gpui::AnyElement>,
    second: Option<gpui::AnyElement>,
    disabled: bool,
    preview: Option<Interaction>,
}

impl SplitPanel {
    pub fn new(id: impl Into<ElementId>, state: &Entity<SplitState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            first: None,
            second: None,
            disabled: false,
            preview: None,
        }
    }

    pub fn first(mut self, pane: impl IntoElement) -> Self {
        self.first = Some(pane.into_any_element());
        self
    }

    pub fn second(mut self, pane: impl IntoElement) -> Self {
        self.second = Some(pane.into_any_element());
        self
    }

    /// A fixed divider that cannot be moved.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws the divider held in one state, taking no input (the gallery).
    pub fn preview(mut self, state: Interaction) -> Self {
        self.preview = Some(state);
        self
    }
}

impl RenderOnce for SplitPanel {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (axis, fraction) = {
            let state = self.state.read(cx);
            (state.axis, state.fraction)
        };
        let horizontal = axis == Axis::Horizontal;
        let live = !self.disabled && self.preview.is_none();
        let state_shown = if self.disabled {
            Interaction::Disabled
        } else {
            self.preview.unwrap_or(Interaction::Rest)
        };
        let split_id = self.state.entity_id();

        // The first pane takes its share of the whole; the second takes what is
        // left after the divider.
        let pane = |content: Option<gpui::AnyElement>, share: Option<f32>| {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .map(|this| match (horizontal, share) {
                    (true, Some(share)) => this.h_full().flex_none().w(relative(share)),
                    (false, Some(share)) => this.w_full().flex_none().h(relative(share)),
                    (true, None) => this.h_full().flex_1(),
                    (false, None) => this.w_full().flex_1(),
                })
                .children(content)
        };

        let line_colour = divider_colour(state_shown, &theme);
        let line = div()
            .map(|this| {
                if horizontal {
                    this.w(px(1.)).h_full()
                } else {
                    this.h(px(1.)).w_full()
                }
            })
            .bg(line_colour);
        let divider = div()
            .id("divider")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .map(|this| {
                if horizontal {
                    this.w(px(GRIP)).h_full()
                } else {
                    this.h(px(GRIP)).w_full()
                }
            })
            .rounded(px(2.))
            .child(line)
            .when(state_shown == Interaction::Focused, |this| {
                this.shadow(focus_ring(&theme))
            })
            .when(state_shown == Interaction::Disabled, |this| {
                this.opacity(DISABLED_OPACITY)
            })
            .when(
                state_shown == Interaction::Hover || state_shown == Interaction::Pressed,
                |this| this.bg(with_alpha(line_colour, 0.25)),
            );
        let divider = if live {
            let state = self.state.clone();
            let shrink = self.state.clone();
            let ring = focus_ring(&theme);
            let hover = with_alpha(divider_colour(Interaction::Hover, &theme), 0.25);
            let pressed = with_alpha(divider_colour(Interaction::Pressed, &theme), 0.5);
            divider
                .tab_index(0)
                .key_context(CONTEXT)
                .map(|this| {
                    if horizontal {
                        this.cursor_col_resize()
                    } else {
                        this.cursor_row_resize()
                    }
                })
                .hover(move |s| s.bg(hover))
                .active(move |s| s.bg(pressed))
                .focus_visible(move |s| s.shadow(ring))
                .on_action(move |_: &GrowFirst, _, cx| {
                    state.update(cx, |state, cx| {
                        state.nudge(KEY_STEP);
                        cx.notify();
                    })
                })
                .on_action(move |_: &ShrinkFirst, _, cx| {
                    shrink.update(cx, |state, cx| {
                        state.nudge(-KEY_STEP);
                        cx.notify();
                    })
                })
                .on_drag(DraggedDivider(split_id), |_, _, _, cx| {
                    cx.new(|_| DragGhost)
                })
        } else {
            divider
        };

        let state = self.state.clone();
        div()
            .id(self.id)
            .size_full()
            .flex()
            .when(!horizontal, |this| this.flex_col())
            .on_drag_move::<DraggedDivider>(move |event, _, cx| {
                if event.drag(cx).0 != split_id {
                    return;
                }
                let (position, bounds) = (event.event.position, event.bounds);
                state.update(cx, |state, cx| {
                    state.drag_to(position, bounds);
                    cx.notify();
                });
            })
            .child(pane(self.first, Some(fraction)))
            .child(divider)
            .child(pane(self.second, None))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    fn bounds(width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(100.), px(50.)), size(px(width), px(height)))
    }

    #[test]
    fn dragging_sets_the_fraction_from_the_pointer() {
        let whole = bounds(400., 300.);
        let at = |x: f32, y: f32| point(px(x), px(y));
        assert_eq!(
            SplitState::fraction_at(Axis::Horizontal, at(300., 0.), whole),
            0.5
        );
        assert_eq!(
            SplitState::fraction_at(Axis::Vertical, at(0., 140.), whole),
            0.3
        );
    }

    #[test]
    fn panes_keep_their_minimum_size() {
        let whole = bounds(400., 300.);
        let left = SplitState::fraction_at(Axis::Horizontal, point(px(90.), px(0.)), whole);
        assert_eq!(left, MIN_PANE / 400.);
        let right = SplitState::fraction_at(Axis::Horizontal, point(px(999.), px(0.)), whole);
        assert_eq!(right, 1. - MIN_PANE / 400.);
        // Too small for two minimum panes: only the 0 to 1 range holds.
        assert_eq!(clamp_fraction(0.01, 100.), 0.01);
        assert_eq!(clamp_fraction(1.5, 100.), 1.);
    }

    #[test]
    fn keys_nudge_the_divider() {
        let mut state = SplitState::new(Axis::Horizontal, 0.5);
        state.drag_to(point(px(300.), px(0.)), bounds(400., 300.));
        state.nudge(KEY_STEP);
        assert!((state.fraction() - 0.55).abs() < 1e-6);
        for _ in 0..20 {
            state.nudge(KEY_STEP);
        }
        assert_eq!(state.fraction(), 1. - MIN_PANE / 400.);
    }

    #[test]
    fn the_divider_shows_hover_and_drag() {
        for theme in [Theme::dark(), Theme::light()] {
            let rest = divider_colour(Interaction::Rest, &theme);
            assert_ne!(rest, divider_colour(Interaction::Hover, &theme));
            assert_eq!(divider_colour(Interaction::Pressed, &theme), theme.accent);
        }
    }

    #[test]
    fn arrows_are_bound_only_in_the_divider_context() {
        for binding in key_bindings() {
            assert_eq!(binding.predicate().expect("a context").to_string(), CONTEXT);
        }
    }
}
