//! A virtualized list: it builds only the rows in view, so a list of 100,000 rows
//! costs what a screenful costs (issue #132).
//!
//! ```ignore
//! // Once, in the owner's constructor; the state keeps the scroll position.
//! let rows = VirtualListState::fixed(100_000, px(22.));
//! // In render:
//! VirtualList::new("properties", &self.rows, move |ix, _window, _cx| {
//!     div().child(format!("row {ix}")).into_any_element()
//! })
//! ```
//!
//! Rows are either all one height ([`RowHeight::Fixed`], drawn with GPUI's
//! `uniform_list`) or each as tall as it draws ([`RowHeight::Measured`], drawn with
//! GPUI's `list`, with no overdraw). The list knows nothing about what it shows: it
//! calls the row-drawing closure with a row index, for the rows in view only.
//!
//! The scroll position lives in the [`VirtualListState`], which the owner keeps
//! between renders; the owner tells it when the row count changes
//! ([`VirtualListState::set_count`]).
//!
//! Keys: the list is a tab stop. With the focus on it, Up and Down move one row,
//! Page Up and Page Down one screen, Home and End to either end. They are bound in
//! the `VirtualList` key context only (ADR-0010).
//!
//! GPUI's `uniform_list` measures one row each frame to learn the row height; the
//! list asks it to measure the first row in view, so no row outside the view is
//! built.
//!
//! Nested scrolling (issue #155): GPUI 0.3.0 gives a scroll event to every scroll
//! container under the pointer, so a list inside a scrolling panel would move both.
//! The list's root stops a mainly vertical scroll event once the rows have taken it:
//! the root registers its listener before the rows paint theirs, and the bubble
//! phase runs listeners in reverse order, so the rows scroll first. The event stops
//! even at the list's top or bottom; the panel does not take over. A mainly sideways
//! event goes on, so a scroller around the list, such as a [`super::virtual_table`]'s,
//! still gets it.

use std::{ops::Range, rc::Rc};

use gpui::{
    AnyElement, App, ElementId, EntityId, FocusHandle, KeyBinding, ListAlignment, ListOffset,
    ListState, Pixels, Point, UniformListScrollHandle, Window, actions, div, list, point,
    prelude::*, px, uniform_list,
};

use crate::theme::ActiveTheme;

use super::interaction::focus_ring;

actions!(
    virtual_list,
    [
        /// Scroll up one row.
        ScrollUp,
        /// Scroll down one row.
        ScrollDown,
        /// Scroll up one screen.
        PageUp,
        /// Scroll down one screen.
        PageDown,
        /// Scroll to the first row.
        ScrollToTop,
        /// Scroll to the last row.
        ScrollToBottom,
    ]
);

/// The key context of a focused list.
pub const CONTEXT: &str = "VirtualList";

/// The scrolling keys, in the list's context (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    vec![
        KeyBinding::new("up", ScrollUp, context),
        KeyBinding::new("down", ScrollDown, context),
        KeyBinding::new("pageup", PageUp, context),
        KeyBinding::new("pagedown", PageDown, context),
        KeyBinding::new("home", ScrollToTop, context),
        KeyBinding::new("end", ScrollToBottom, context),
    ]
}

/// How tall the rows are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RowHeight {
    /// Every row is this tall. The cheapest: nothing is measured.
    Fixed(Pixels),
    /// Each row is as tall as it draws. Rows are measured as they come into view.
    Measured,
}

/// The rows rendered in view for a scroll offset of `offset` pixels from the top,
/// a viewport `viewport` pixels tall, rows `row_height` tall and `count` rows: the
/// first row at least partly in view up to the last, which may be cut off.
pub fn visible_rows(offset: f32, viewport: f32, row_height: f32, count: usize) -> Range<usize> {
    if count == 0 || row_height <= 0. || viewport <= 0. {
        return 0..0;
    }
    let offset = offset.max(0.);
    let first = ((offset / row_height).floor() as usize).min(count);
    let end = (((offset + viewport) / row_height).ceil() as usize).min(count);
    first..end.max(first)
}

/// How many whole rows of `row_height` a viewport `viewport` tall shows: the
/// distance Page Up and Page Down move. Never less than one.
pub fn page_rows(viewport: f32, row_height: f32) -> usize {
    if row_height <= 0. {
        return 1;
    }
    ((viewport / row_height).floor() as usize).max(1)
}

/// The furthest a list can scroll, in pixels: its content less the viewport.
pub fn max_scroll(count: usize, row_height: f32, viewport: f32) -> f32 {
    (count as f32 * row_height - viewport).max(0.)
}

/// Whether a scroll of `delta` is mainly up or down: the list keeps it from the
/// scrollers around it. A mainly sideways one, or a diagonal at 45 degrees, goes on.
pub(super) fn mainly_vertical(delta: Point<Pixels>) -> bool {
    delta.y.abs() > delta.x.abs()
}

/// A movement the keys ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Rows(isize),
    Pages(isize),
    Top,
    Bottom,
}

#[derive(Clone)]
enum Scroll {
    Fixed {
        row_height: Pixels,
        handle: UniformListScrollHandle,
    },
    Measured(ListState),
}

/// A list's row count and scroll position. The owner keeps it between renders;
/// cloning it shares the scroll position.
#[derive(Clone)]
pub struct VirtualListState {
    count: usize,
    scroll: Scroll,
}

impl std::fmt::Debug for VirtualListState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VirtualListState")
            .field("count", &self.count)
            .field("row_height", &self.row_height())
            .field("first_visible", &self.first_visible())
            .finish()
    }
}

impl VirtualListState {
    /// A list of `count` rows, each as tall as `height` says.
    pub fn new(count: usize, height: RowHeight) -> Self {
        let scroll = match height {
            RowHeight::Fixed(row_height) => Scroll::Fixed {
                row_height,
                handle: UniformListScrollHandle::new(),
            },
            RowHeight::Measured => {
                Scroll::Measured(ListState::new(count, ListAlignment::Top, px(0.)))
            }
        };
        Self { count, scroll }
    }

    /// A list of `count` rows, each `row_height` tall.
    pub fn fixed(count: usize, row_height: Pixels) -> Self {
        Self::new(count, RowHeight::Fixed(row_height))
    }

    /// A list of `count` rows, each as tall as it draws.
    pub fn measured(count: usize) -> Self {
        Self::new(count, RowHeight::Measured)
    }

    /// Use an existing measured list so the owner can observe its live
    /// scrollbar geometry and give unmeasured rows a size hint.
    pub fn from_measured(state: &ListState) -> Self {
        Self {
            count: state.item_count(),
            scroll: Scroll::Measured(state.clone()),
        }
    }

    /// The number of rows.
    pub fn count(&self) -> usize {
        self.count
    }

    /// How tall the rows are.
    pub fn row_height(&self) -> RowHeight {
        match &self.scroll {
            Scroll::Fixed { row_height, .. } => RowHeight::Fixed(*row_height),
            Scroll::Measured(_) => RowHeight::Measured,
        }
    }

    /// Changes the number of rows, keeping the scroll position where it can.
    /// Rows already measured keep their heights: when a row's content changes,
    /// make a new state.
    pub fn set_count(&mut self, count: usize) {
        if let Scroll::Measured(state) = &self.scroll {
            let old = state.item_count();
            if count > old {
                state.splice(old..old, count - old);
            } else if count < old {
                state.splice(count..old, 0);
            }
        }
        self.count = count;
    }

    /// The first row at least partly in view, as of the last frame or the last
    /// scroll asked for.
    pub fn first_visible(&self) -> usize {
        let last = self.count.saturating_sub(1);
        match &self.scroll {
            Scroll::Fixed { row_height, handle } => {
                let height = f32::from(*row_height);
                if height <= 0. {
                    return 0;
                }
                let top = -f32::from(handle.0.borrow().base_handle.offset().y);
                ((top.max(0.) / height).floor() as usize).min(last)
            }
            Scroll::Measured(state) => state.logical_scroll_top().item_ix.min(last),
        }
    }

    /// Scrolls so that `row` is the first row in view, or as near the top as the
    /// end of the list allows.
    pub fn scroll_to(&self, row: usize) {
        let row = row.min(self.count.saturating_sub(1));
        match &self.scroll {
            Scroll::Fixed { row_height, .. } => {
                self.set_fixed_top(row as f32 * f32::from(*row_height));
            }
            Scroll::Measured(state) => state.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: px(0.),
            }),
        }
    }

    /// Keep an active descendant fully visible with the smallest scroll.
    pub fn reveal(&self, row: usize) {
        match &self.scroll {
            Scroll::Fixed { handle, .. } => {
                handle.scroll_to_item(row, gpui::ScrollStrategy::Nearest)
            }
            Scroll::Measured(state) => state.scroll_to_reveal_item(row),
        }
    }

    /// The height of the list's viewport at the last frame, or 0 before the first.
    pub fn viewport_height(&self) -> f32 {
        match &self.scroll {
            Scroll::Fixed { handle, .. } => {
                f32::from(handle.0.borrow().base_handle.bounds().size.height)
            }
            Scroll::Measured(state) => f32::from(state.viewport_bounds().size.height),
        }
    }

    /// The rows in view of a fixed-height list as of the last frame, for a status
    /// line such as "rows 1 to 18 of 10,000". `None` for measured rows, whose
    /// heights below the first row are not known here.
    pub fn visible_range(&self) -> Option<Range<usize>> {
        let Scroll::Fixed { row_height, handle } = &self.scroll else {
            return None;
        };
        let top = -f32::from(handle.0.borrow().base_handle.offset().y);
        Some(visible_rows(
            top,
            self.viewport_height(),
            f32::from(*row_height),
            self.count,
        ))
    }

    /// Sets a fixed-height list's scroll offset to `top` pixels from the top,
    /// within the list. Before the first frame the viewport is not known, so the
    /// end is checked again when the list is drawn.
    fn set_fixed_top(&self, top: f32) {
        let Scroll::Fixed { row_height, handle } = &self.scroll else {
            return;
        };
        let max = max_scroll(self.count, f32::from(*row_height), self.viewport_height());
        let handle = handle.0.borrow();
        let x = handle.base_handle.offset().x;
        handle
            .base_handle
            .set_offset(point(x, px(-top.clamp(0., max))));
    }

    fn step(&self, step: Step) {
        match &self.scroll {
            Scroll::Fixed { row_height, handle } => {
                let height = f32::from(*row_height);
                let top = -f32::from(handle.0.borrow().base_handle.offset().y);
                let viewport = self.viewport_height();
                let top = match step {
                    Step::Rows(rows) => top + rows as f32 * height,
                    Step::Pages(pages) => {
                        top + (pages * page_rows(viewport, height) as isize) as f32 * height
                    }
                    Step::Top => 0.,
                    Step::Bottom => max_scroll(self.count, height, viewport),
                };
                self.set_fixed_top(top);
            }
            Scroll::Measured(state) => match step {
                Step::Rows(rows) => {
                    let top = state.logical_scroll_top();
                    let row = if rows < 0 && top.offset_in_item > px(0.) {
                        // Back to the top of the row partly scrolled past first.
                        top.item_ix.saturating_sub(rows.unsigned_abs() - 1)
                    } else {
                        top.item_ix.saturating_add_signed(rows)
                    };
                    state.scroll_to(ListOffset {
                        item_ix: row.min(self.count),
                        offset_in_item: px(0.),
                    });
                }
                Step::Pages(pages) => {
                    let viewport = state.viewport_bounds().size.height;
                    state.scroll_by(viewport * pages as f32);
                }
                Step::Top => state.scroll_to(ListOffset::default()),
                Step::Bottom => state.scroll_to_end(),
            },
        }
    }
}

/// Draws one row: called with the row's index, for rows in view only.
pub type RenderRow = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

/// A virtualized list. See the module documentation for an example.
#[derive(IntoElement)]
pub struct VirtualList {
    id: ElementId,
    state: VirtualListState,
    focus: Option<FocusHandle>,
    accessible: Option<(gpui::Role, gpui::SharedString)>,
    render_row: RenderRow,
}

impl VirtualList {
    /// A list of `state`'s rows, each drawn by `render_row`.
    pub fn new(
        id: impl Into<ElementId>,
        state: &VirtualListState,
        render_row: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self::from_rc(id, state, Rc::new(render_row))
    }

    /// As [`VirtualList::new`], with a row-drawing closure already shared.
    pub fn from_rc(
        id: impl Into<ElementId>,
        state: &VirtualListState,
        render_row: RenderRow,
    ) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            focus: None,
            accessible: None,
            render_row,
        }
    }

    /// Uses the owner's focus handle, so the owner can focus the list and ask
    /// whether it has the focus. Without one the list makes its own.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Put the role on the focused list itself so GPUI can announce the
    /// active descendant when a user moves through the list by keyboard.
    pub fn accessible(mut self, role: gpui::Role, label: impl Into<gpui::SharedString>) -> Self {
        self.accessible = Some((role, label.into()));
        self
    }
}

/// Moves the list and redraws the view it is drawn in.
fn on_step(
    state: &VirtualListState,
    step: Step,
    view: EntityId,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let state = state.clone();
    move |_, cx| {
        state.step(step);
        cx.notify(view);
    }
}

impl RenderOnce for VirtualList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ring = focus_ring(cx.theme());
        let view = window.current_view();
        let render_row = self.render_row;
        let rows = match &self.state.scroll {
            Scroll::Fixed { row_height, handle } => {
                let row_height = *row_height;
                let mut rows = uniform_list("rows", self.state.count, move |range, window, cx| {
                    range
                        .map(|ix| {
                            div()
                                .h(row_height)
                                .w_full()
                                .flex_none()
                                .overflow_hidden()
                                .child(render_row(ix, window, cx))
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(handle)
                // Measure a row in view, so that no other row is built.
                .with_width_from_item(Some(self.state.first_visible()))
                .size_full();
                // A sideways swipe is for a scroller around the list, not this one.
                rows.style().restrict_scroll_to_axis = Some(true);
                rows.into_any_element()
            }
            Scroll::Measured(state) => list(state.clone(), move |ix, window, cx| {
                render_row(ix, window, cx)
            })
            .size_full()
            .into_any_element(),
        };
        let state = &self.state;
        div()
            .id(self.id)
            .map(|this| match &self.focus {
                Some(focus) => this.track_focus(&focus.clone().tab_stop(true).tab_index(0)),
                None => this.tab_index(0),
            })
            .key_context(CONTEXT)
            .when_some(self.accessible, |list, (role, label)| {
                list.role(role)
                    .aria_label(label)
                    .when(role == gpui::Role::Grid, |grid| {
                        grid.aria_row_count(state.count())
                    })
            })
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .focus_visible(move |s| s.shadow(ring))
            .on_action({
                let step = on_step(state, Step::Rows(-1), view);
                move |_: &ScrollUp, window, cx| step(window, cx)
            })
            .on_action({
                let step = on_step(state, Step::Rows(1), view);
                move |_: &ScrollDown, window, cx| step(window, cx)
            })
            .on_action({
                let step = on_step(state, Step::Pages(-1), view);
                move |_: &PageUp, window, cx| step(window, cx)
            })
            .on_action({
                let step = on_step(state, Step::Pages(1), view);
                move |_: &PageDown, window, cx| step(window, cx)
            })
            .on_action({
                let step = on_step(state, Step::Top, view);
                move |_: &ScrollToTop, window, cx| step(window, cx)
            })
            .on_action({
                let step = on_step(state, Step::Bottom, view);
                move |_: &ScrollToBottom, window, cx| step(window, cx)
            })
            // Runs after the rows have scrolled (see the module documentation).
            .on_scroll(|event, window, cx| {
                if mainly_vertical(event.delta.pixel_delta(window.line_height())) {
                    cx.stop_propagation();
                }
            })
            .child(rows)
    }
}

#[cfg(test)]
mod tests;
