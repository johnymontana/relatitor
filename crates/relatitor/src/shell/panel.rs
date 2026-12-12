//! The side panels: the sidebar on the left and the inspector (or Ask) on the
//! right. Each has an edge that the pointer drags and the keyboard moves.
//!
//! The edge sits inside the panel, at the side that faces the main content, so it
//! never overlaps the graph surface: the web view takes the pointer wherever it is
//! drawn. A focused edge answers the arrow keys in the `SplitDivider` key context
//! the split panel component already binds (ADR-0010).

use gpui::{
    AnyElement, Context, DragMoveEvent, Empty, Render, Stateful, Window, div, prelude::*, px,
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
    /// its middle, half a grip inside the panel, so the edge does not jump when a
    /// drag starts.
    pub fn width_at(self, x: f32, left: f32, right: f32) -> f32 {
        match self {
            Side::Left => x - left - RAIL_WIDTH + GRIP / 2.,
            Side::Right => right - x + GRIP / 2.,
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
        .child(edge(side, &theme, cx))
}

/// The grip along a panel's inner edge.
fn edge(side: Side, theme: &Theme, cx: &mut Context<Shell>) -> AnyElement {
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
    div()
        .id(side.edge_selector())
        .debug_selector(move || side.edge_selector().into())
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(GRIP))
        .map(|this| match side {
            Side::Left => this.right_0(),
            Side::Right => this.left_0(),
        })
        .tab_index(0)
        .key_context(split_panel::CONTEXT)
        .cursor_col_resize()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .focus_visible(move |s| s.shadow(ring))
        .on_action(
            cx.listener(move |this, _: &GrowFirst, _, cx| {
                this.nudge_panel(side, toward_content, cx)
            }),
        )
        .on_action(cx.listener(move |this, _: &ShrinkFirst, _, cx| {
            this.nudge_panel(side, -toward_content, cx)
        }))
        .on_drag(DraggedEdge(side), |_, _, _, cx| cx.new(|_| DragGhost))
        .into_any_element()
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
        assert_eq!(
            Side::Left.width_at(300., 0., 1280.),
            300. - RAIL_WIDTH + GRIP / 2.
        );
        assert_eq!(Side::Right.width_at(1000., 0., 1280.), 280. + GRIP / 2.);
    }
}
