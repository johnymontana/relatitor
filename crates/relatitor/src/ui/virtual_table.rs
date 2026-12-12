//! A virtualized table: a [`VirtualList`] of rows laid out in columns, under a
//! header that stays in place while the rows scroll (issue #132).
//!
//! ```ignore
//! // Once, in the owner's constructor; the state keeps the scroll position.
//! let rows = VirtualListState::fixed(10_000, px(24.));
//! // In render:
//! VirtualTable::new(
//!     "results",
//!     &self.rows,
//!     vec![Column::new("name", px(160.)), Column::new("age", px(60.)).align_end()],
//!     move |row, col, _window, _cx| div().child(format!("{row}:{col}")).into_any_element(),
//! )
//! ```
//!
//! Only the rows in view are built, and for each of them every column. When the
//! columns are wider than the table, the header and the rows scroll sideways
//! together; up and down scroll the rows only. Column widths are given by the
//! owner. The keys are the list's: see [`super::virtual_list`].
//!
//! Nested scrolling (issue #172): GPUI 0.3.0 gives a scroll event to every scroll
//! container under the pointer, and a container that scrolls only up and down
//! turns a sideways delta into vertical scrolling. So the table stops a mainly
//! sideways scroll event once its own sideways scroller has taken it, and a panel
//! around the table does not move. It stops it always: also at the table's left
//! or right end, and also when the columns fit and nothing scrolls sideways. A
//! mainly vertical event is stopped by the rows (see [`super::virtual_list`]).
//! Over the header, where there are no rows, a mainly vertical event goes on to
//! the panel.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, Pixels, SharedString, Window, div, prelude::*, px,
};

use crate::theme::ActiveTheme;
use crate::typography::CAPTION;

use super::virtual_list::{RenderRow, RowHeight, VirtualList, VirtualListState, mainly_vertical};

/// The space inside each cell, left and right, in logical pixels.
pub const CELL_PADDING: f32 = 8.;

/// One column: its title and width, and whether its cells line up at the end
/// (numbers do).
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub title: SharedString,
    pub width: Pixels,
    pub align_end: bool,
}

impl Column {
    pub fn new(title: impl Into<SharedString>, width: Pixels) -> Self {
        Self {
            title: title.into(),
            width,
            align_end: false,
        }
    }

    /// Lines the column's cells and title up at the end.
    pub fn align_end(mut self) -> Self {
        self.align_end = true;
        self
    }
}

/// Where each column starts, from the table's left edge, then where the last one
/// ends: one more entry than there are columns. The last entry is the table's
/// width.
pub fn column_offsets(columns: &[Column]) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(columns.len() + 1);
    let mut left = 0.;
    offsets.push(left);
    for column in columns {
        left += f32::from(column.width);
        offsets.push(left);
    }
    offsets
}

/// Draws one cell: called with the row and the column, for rows in view only.
pub type RenderCell = Rc<dyn Fn(usize, usize, &mut Window, &mut App) -> AnyElement>;

/// A virtualized table. See the module documentation for an example.
#[derive(IntoElement)]
pub struct VirtualTable {
    id: ElementId,
    state: VirtualListState,
    columns: Rc<[Column]>,
    render_cell: RenderCell,
    focus: Option<FocusHandle>,
    selected: Option<usize>,
}

impl VirtualTable {
    /// A table of `state`'s rows in `columns`, each cell drawn by `render_cell`.
    pub fn new(
        id: impl Into<ElementId>,
        state: &VirtualListState,
        columns: impl Into<Rc<[Column]>>,
        render_cell: impl Fn(usize, usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            columns: columns.into(),
            render_cell: Rc::new(render_cell),
            focus: None,
            selected: None,
        }
    }

    /// Uses the owner's focus handle for the rows. See [`VirtualList::track_focus`].
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Marks `row` as selected.
    pub fn selected(mut self, row: Option<usize>) -> Self {
        self.selected = row;
        self
    }
}

/// A cell's box: the column's width, its padding and its alignment.
fn cell(column: &Column) -> Div {
    div()
        .w(column.width)
        .flex_none()
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .overflow_hidden()
        .when(column.align_end, |this| this.justify_end())
}

impl RenderOnce for VirtualTable {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let width = column_offsets(&self.columns)
            .last()
            .copied()
            .unwrap_or_default();
        let header = div()
            .flex()
            .flex_none()
            .w_full()
            .py(px(4.))
            .bg(theme.raised)
            .border_b_1()
            .border_color(theme.line)
            .text_color(theme.muted)
            .children(
                self.columns
                    .iter()
                    .map(|column| cell(column).child(CAPTION.text(column.title.clone()))),
            );

        let fixed = matches!(self.state.row_height(), RowHeight::Fixed(_));
        let columns = self.columns.clone();
        let render_cell = self.render_cell;
        let selected = self.selected;
        let (line, wash) = (theme.line, theme.select_wash);
        let render_row: RenderRow = Rc::new(move |row, window, cx| {
            div()
                .flex()
                .w_full()
                .when(fixed, |this| this.h_full())
                .items_center()
                .border_b_1()
                .border_color(line)
                .when(selected == Some(row), |this| this.bg(wash))
                .children(
                    columns
                        .iter()
                        .enumerate()
                        .map(|(col, column)| cell(column).child(render_cell(row, col, window, cx))),
                )
                .into_any_element()
        });
        let rows = VirtualList::from_rc("rows", &self.state, render_row);
        let rows = match &self.focus {
            Some(focus) => rows.track_focus(focus),
            None => rows,
        };

        div()
            .id(self.id)
            .size_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            // Runs after this div has scrolled sideways: GPUI registers an
            // element's own scroll listener after its `on_scroll` listeners, and
            // the bubble phase runs them in reverse order (see the module
            // documentation).
            .on_scroll(|event, window, cx| {
                if !mainly_vertical(event.delta.pixel_delta(window.line_height())) {
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .w(px(width))
                    .min_w_full()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(div().flex_1().min_h_0().flex().flex_col().child(rows)),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::BTreeSet};

    use gpui::{Context, Render, TestAppContext};
    use relatitor_core::settings::ThemeChoice;

    use super::*;
    use crate::theme;

    #[test]
    fn columns_start_where_the_last_ended() {
        let columns = [
            Column::new("id", px(80.)),
            Column::new("name", px(160.)),
            Column::new("age", px(60.)).align_end(),
        ];
        assert_eq!(column_offsets(&columns), [0., 80., 240., 300.]);
        assert_eq!(column_offsets(&[]), [0.]);
        assert!(columns[2].align_end && !columns[0].align_end);
    }

    const COLUMNS: usize = 20;

    struct Harness {
        state: VirtualListState,
        cells: Rc<RefCell<Vec<(usize, usize)>>>,
    }

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let cells = self.cells.clone();
            let columns: Vec<Column> = (0..COLUMNS)
                .map(|col| Column::new(format!("c{col}"), px(90.)))
                .collect();
            div().w(px(600.)).h(px(424.)).flex().flex_col().child(
                VirtualTable::new("table", &self.state, columns, move |row, col, _, _| {
                    cells.borrow_mut().push((row, col));
                    div().into_any_element()
                })
                .selected(Some(3)),
            )
        }
    }

    #[gpui::test]
    fn only_rows_in_view_are_built_with_every_column(cx: &mut TestAppContext) {
        cx.update(|cx| theme::init_for_tests(ThemeChoice::Light, cx));
        let (harness, cx) = cx.add_window_view(|_, _| Harness {
            state: VirtualListState::fixed(100_000, px(20.)),
            cells: Rc::default(),
        });
        cx.run_until_parked();
        let take = |harness: &gpui::Entity<Harness>, cx: &mut gpui::VisualTestContext| {
            harness.read_with(cx, |h, _| {
                h.cells.borrow_mut().drain(..).collect::<Vec<_>>()
            })
        };
        let cells = take(&harness, cx);
        let rows: BTreeSet<usize> = cells.iter().map(|(row, _)| *row).collect();
        // The header takes some of the 424 px; at most 21 rows of 20 px fit below.
        let last = *rows.last().expect("rows were built");
        assert_eq!(rows, (0..=last).collect());
        assert!((18..=20).contains(&last), "{rows:?}");
        for row in &rows {
            let cols: BTreeSet<usize> = cells
                .iter()
                .filter(|(r, _)| r == row)
                .map(|(_, c)| *c)
                .collect();
            assert_eq!(cols, (0..COLUMNS).collect(), "row {row}");
        }
        // The rows are drawn once, and one row measured twice, for each column.
        assert!(cells.len() <= (rows.len() + 2) * COLUMNS, "{}", cells.len());

        harness.update(cx, |h, cx| {
            h.state.scroll_to(70_000);
            cx.notify();
        });
        cx.run_until_parked();
        let rows: BTreeSet<usize> = take(&harness, cx).iter().map(|(row, _)| *row).collect();
        assert_eq!(rows.first(), Some(&70_000));
        assert_eq!(rows.len(), last + 1);
    }
}
