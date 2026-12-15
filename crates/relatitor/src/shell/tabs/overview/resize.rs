//! The schema graph's lower edge occupies the gap above the catalog, outside
//! the native graph view. Resizing only changes layout, preserving zoom and pan.

use gpui::{
    AccessibleAction, AnyElement, ClickEvent, Context, DragMoveEvent, EmptyView, MouseButton,
    MouseUpEvent, Orientation, Role, ScrollHandle, Window, div, prelude::*, px,
};
use relatitor_core::shell::DatabaseId;

use crate::shell::{EDGE_STEP, Shell};
use crate::theme::ActiveTheme;
use crate::ui::interaction::focus_ring;
use crate::ui::split_panel::{self, GrowFirst, ShrinkFirst};
use crate::ui::tooltip::Tooltip;

pub(super) const DEFAULT_HEIGHT: f32 = 280.;
const MIN_HEIGHT: f32 = 180.;
// The grip follows the header and graph in the scrolling Overview. Reveal
// just the grip so it stays reachable even if the graph exceeds the viewport.
const GRIP_ITEM: usize = 2;
const GRIP: &str = "overview-schema-resize";
const HINT: &str = "Drag or use the arrow keys to resize. Double-click or press Enter to reset.";

struct GraphEdge(DatabaseId);

pub(super) fn panel(
    id: DatabaseId,
    preferred: f32,
    slot: AnyElement,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> (impl IntoElement + use<>, impl IntoElement + use<>) {
    // Leave room for the window chrome and the grip even on a small screen.
    // Shrinking the window temporarily doesn't replace the preferred height.
    let max = (f32::from(window.viewport_size().height) * 0.7)
        .round()
        .max(DEFAULT_HEIGHT);
    let height = preferred.min(max);
    let set = move |shell: &mut Shell,
                    value: f32,
                    reveal: Option<&ScrollHandle>,
                    cx: &mut Context<Shell>| {
        let value = value.round().clamp(MIN_HEIGHT, max);
        if let Some(tab) = shell.overview.get_mut(id) {
            if let Some(scroll) = reveal {
                scroll.scroll_to_item(GRIP_ITEM);
            }
            if tab.graph_height != value || reveal.is_some() {
                tab.graph_height = value;
                cx.notify();
            }
        }
    };
    let step = |by: f32| {
        let scroll = scroll.clone();
        cx.listener(move |shell, _: &(), _, cx| {
            if let Some(tab) = shell.overview.get(id) {
                set(shell, tab.graph_height.min(max) + by, Some(&scroll), cx);
            }
        })
    };
    let (increment, decrement) = (step(EDGE_STEP), step(-EDGE_STEP));
    let (grow, shrink) = (step(EDGE_STEP), step(-EDGE_STEP));

    // Measure from the press, including its offset within the grip. Also
    // handle release directly for quick drags with coalesced move events.
    let origin = window.use_keyed_state((GRIP, id.get()), cx, |_, _| None::<(f32, f32)>);
    let start = origin.clone();
    let release = || {
        let origin = origin.clone();
        let scroll = scroll.clone();
        cx.listener(move |shell, event: &MouseUpEvent, _, cx| {
            if let Some((press, initial)) = origin.update(cx, |value, _| value.take()) {
                let delta = f32::from(event.position.y) - press;
                if delta != 0. || initial != height {
                    set(shell, initial + delta, Some(&scroll), cx);
                }
            }
        })
    };
    let reset_scroll = scroll.clone();
    let theme = cx.theme();
    let ring = focus_ring(theme);
    let accent = theme.accent;
    let grip = div()
        .id(GRIP)
        .debug_selector(|| GRIP.into())
        .group(GRIP)
        .flex_none()
        .w_full()
        .h(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_row_resize()
        .role(Role::Splitter)
        .aria_orientation(Orientation::Horizontal)
        .aria_label("Schema graph height")
        .aria_description(HINT)
        .aria_numeric_value(height.into())
        .aria_min_numeric_value(MIN_HEIGHT.into())
        .aria_max_numeric_value(max.into())
        .aria_numeric_value_step(EDGE_STEP.into())
        .tooltip(Tooltip::text(HINT, None))
        .tab_index(0)
        .key_context(split_panel::CONTEXT)
        .focus_visible(move |style| style.shadow(ring))
        .on_action(move |_: &GrowFirst, window, cx| grow(&(), window, cx))
        .on_action(move |_: &ShrinkFirst, window, cx| shrink(&(), window, cx))
        .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| {
            increment(&(), window, cx)
        })
        .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| {
            decrement(&(), window, cx)
        })
        .on_click(cx.listener(move |shell, event: &ClickEvent, _, cx| {
            if matches!(event, ClickEvent::Mouse(click) if click.down.click_count == 2)
                || event.is_keyboard()
            {
                set(shell, DEFAULT_HEIGHT, Some(&reset_scroll), cx);
            }
        }))
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            start.update(cx, |state, _| {
                *state = Some((f32::from(event.position.y), height))
            });
        })
        .on_mouse_up(MouseButton::Left, release())
        .on_mouse_up_out(MouseButton::Left, release())
        .on_drag(GraphEdge(id), |_, _, _, cx| cx.new(|_| EmptyView))
        .on_drag_move::<GraphEdge>(cx.listener(
            move |shell, event: &DragMoveEvent<GraphEdge>, _, cx| {
                if event.drag(cx).0 == id
                    && let Some((press, initial)) = *origin.read(cx)
                {
                    set(
                        shell,
                        initial + (f32::from(event.event.position.y) - press),
                        None,
                        cx,
                    );
                }
            },
        ))
        .child(
            div()
                .w(px(48.))
                .h(px(4.))
                .rounded_full()
                .bg(theme.muted)
                .group_hover(GRIP, move |style| style.bg(accent)),
        );

    let graph = div()
        .debug_selector(|| "overview-schema-graph".into())
        .flex_none()
        .h(px(height))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .overflow_hidden()
        .child(slot);
    (graph, grip)
}
