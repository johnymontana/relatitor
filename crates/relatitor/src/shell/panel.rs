//! The side panels: the sidebar on the left and the inspector (or Ask) on the
//! right. Each has an edge that the pointer drags and the keyboard moves.
//!
//! The inspector's edge sits inside its panel, at the side that faces the main
//! content. The sidebar's edge straddles the dividing line, half inside the sidebar
//! and half over the content, so a press just right of the line still grabs it
//! (issue #123). It is painted after the content, as a deferred element whose
//! hitbox occludes what is under it, so GPUI routes that press to the edge and not
//! to the graph surface's web view, as it does for a popup over the graph
//! (ADR-0011). Its keyboard stop is a separate element inside the sidebar, under
//! the grip's inner half, so the tab order is the same as the inspector's. A
//! focused edge answers the arrow keys in the `SplitDivider` key
//! context the split panel component already binds (ADR-0010).

use gpui::{
    AnyElement, Context, DragMoveEvent, Empty, Render, Stateful, Window, deferred, div, prelude::*,
    px,
};
use relatitor_core::shell::RAIL_WIDTH;

use crate::theme::{ActiveTheme, Theme, with_alpha};
use crate::ui::interaction::focus_ring;
use crate::ui::split_panel::{self, GrowFirst, ShrinkFirst};

use super::{EDGE_STEP, Shell};

/// Which side panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// The sidebar, between the rail and the content.
    Left,
    /// The inspector or the Ask panel, at the window's right.
    Right,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Left => "sidebar",
            Side::Right => "right-panel",
        }
    }

    /// The debug selector of the panel's edge, for tests.
    pub fn edge_selector(self) -> &'static str {
        match self {
            Side::Left => "sidebar-edge",
            Side::Right => "right-panel-edge",
        }
    }

    /// The width the panel takes when its edge is dragged to `x`, in a body whose
    /// left and right edges are `left` and `right`. The pointer holds the grip at
    /// its middle, so the edge does not jump when a drag starts: the sidebar's grip
    /// is centred on the dividing line, and the inspector's lies half a grip inside
    /// its panel.
    pub fn width_at(self, x: f32, left: f32, right: f32) -> f32 {
        match self {
            Side::Left => x - left - RAIL_WIDTH,
            Side::Right => right - x + GRIP / 2.,
        }
    }

    /// How far the grip's outer side lies past the panel's own edge: half a grip
    /// over the content for the sidebar, none for the inspector.
    pub fn grip_overhang(self) -> f32 {
        match self {
            Side::Left => GRIP / 2.,
            Side::Right => 0.,
        }
    }
}

/// How wide the edge's grip is.
pub const GRIP: f32 = 6.;

/// What is dragged while an edge moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DraggedEdge(Side);

/// An empty view to stand for the edge while it is dragged.
struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// A side panel `width` wide holding `content`, with a draggable edge.
pub fn side_panel(
    side: Side,
    width: f32,
    content: AnyElement,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    div()
        .id(side.name())
        .debug_selector(move || side.name().into())
        .relative()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(width))
        .h_full()
        .bg(theme.ground)
        .map(|this| match side {
            Side::Left => this.border_r_1(),
            Side::Right => this.border_l_1(),
        })
        .border_color(theme.line)
        .child(
            div()
                .id("panel-content")
                .flex()
                .flex_col()
                .size_full()
                .overflow_y_scroll()
                .child(content),
        )
        .children(edge(side, &theme, cx))
}

/// The grip along a panel's inner edge: one element for the pointer and the
/// keyboard, or for the sidebar two (see the module documentation).
fn edge(side: Side, theme: &Theme, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let hover = with_alpha(theme.line_strong, 0.6);
    let pressed = with_alpha(theme.accent, 0.5);
    let ring = focus_ring(theme);
    // Arrow keys move the edge as they move a split divider: right and down widen
    // the pane before it, which is the sidebar on the left and the content on the
    // right.
    let toward_content = match side {
        Side::Left => EDGE_STEP,
        Side::Right => -EDGE_STEP,
    };
    let keys = |id: &'static str, cx: &mut Context<Shell>| {
        div()
            .id(id)
            .absolute()
            .top_0()
            .bottom_0()
            .tab_index(0)
            .key_context(split_panel::CONTEXT)
            .focus_visible(move |s| s.shadow(ring))
            .on_action(cx.listener(move |this, _: &GrowFirst, _, cx| {
                this.nudge_panel(side, toward_content, cx)
            }))
            .on_action(cx.listener(move |this, _: &ShrinkFirst, _, cx| {
                this.nudge_panel(side, -toward_content, cx)
            }))
    };
    let pointer = |grip: Stateful<gpui::Div>| {
        grip.debug_selector(move || side.edge_selector().into())
            .w(px(GRIP))
            .cursor_col_resize()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .on_drag(DraggedEdge(side), |_, _, _, cx| cx.new(|_| DragGhost))
    };
    match side {
        Side::Right => vec![pointer(keys(side.edge_selector(), cx).left_0()).into_any_element()],
        Side::Left => {
            // The keyboard's stop stays inside the panel, in the tab order where the
            // panel is. It lies under the inner half of the pointer's grip, which is
            // centred on the dividing line and painted after the content, taking the
            // pointer from it.
            let keyboard = keys("sidebar-edge-keys", cx)
                .right_0()
                .w(px(GRIP - side.grip_overhang()));
            let grip = pointer(
                div()
                    .id(side.edge_selector())
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-side.grip_overhang())),
            )
            .occlude();
            vec![
                keyboard.into_any_element(),
                deferred(grip).into_any_element(),
            ]
        }
    }
}

/// Lets the panels' edges be dragged anywhere over `body`, the row that holds the
/// rail, the panels and the content.
pub fn track_edge_drags(body: Stateful<gpui::Div>, cx: &mut Context<Shell>) -> Stateful<gpui::Div> {
    body.on_drag_move::<DraggedEdge>(cx.listener(
        |this, event: &DragMoveEvent<DraggedEdge>, _, cx| {
            let side = event.drag(cx).0;
            let bounds = event.bounds;
            let width = side.width_at(
                f32::from(event.event.position.x),
                f32::from(bounds.left()),
                f32::from(bounds.right()),
            );
            this.set_panel_width(side, width, cx);
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_an_edge_measures_the_panel_from_its_side() {
        // A body from x = 0 to x = 1280: the sidebar starts after the rail.
        assert_eq!(Side::Left.width_at(300., 0., 1280.), 300. - RAIL_WIDTH);
        assert_eq!(Side::Right.width_at(1000., 0., 1280.), 280. + GRIP / 2.);
    }

    #[test]
    fn a_press_at_the_grips_middle_keeps_the_width() {
        // The sidebar's grip is centred on its dividing line, the inspector's lies
        // inside its panel; either way a press at the grip's middle, with no
        // movement, leaves the width as it was.
        let (left, right, width) = (0., 1280., 280.);
        let line = left + RAIL_WIDTH + width;
        let middle = line + Side::Left.grip_overhang() - GRIP / 2.;
        assert_eq!(middle, line);
        assert_eq!(Side::Left.width_at(middle, left, right), width);
        let line = right - width;
        let middle = line - Side::Right.grip_overhang() + GRIP / 2.;
        assert_eq!(Side::Right.width_at(middle, left, right), width);
    }
}
