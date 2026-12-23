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
//! Headers (issue #25): a column can carry a second, muted line under its title
//! ([`Column::subtitle`], the engine's type in a result table). With
//! [`VirtualTable::on_header_click`] a header is a button, and
//! [`VirtualTable::sorted`] draws the sort indicator on one column, an up or
//! down chevron in the text colour, and draws that column's title in the text
//! colour too; sorting itself is the owner's. Header text that does not fit is
//! clipped at its end, never at its start: the type ends in an ellipsis
//! (issue #313). With [`VirtualTable::on_resize`] each header has a
//! drag handle at its right edge, and the owner is told the new width, never
//! less than [`MIN_RESIZE_WIDTH`] ([`resized_width`]). The owner keeps the
//! widths and passes them back in the columns.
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
    AnyElement, App, CursorStyle, Div, ElementId, EmptyView, FocusHandle, Pixels, SharedString,
    Transformation, Window, div, percentage, prelude::*, px, svg,
};
use relatitor_core::result::table::SortDirection;

use crate::icons::Icon;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{CAPTION, MONO, SMALL};

use super::virtual_list::{RenderRow, RowHeight, VirtualList, VirtualListState, mainly_vertical};

/// The space inside each cell, left and right, in logical pixels.
pub const CELL_PADDING: f32 = 8.;

/// The narrowest a column can be dragged to, in logical pixels.
pub const MIN_RESIZE_WIDTH: f32 = 48.;

/// How wide the drag handle at a header's right edge is, in logical pixels.
pub const RESIZE_HANDLE_WIDTH: f32 = 6.;

/// One column: its title and width, and whether its cells line up at the end
/// (numbers do).
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub title: SharedString,
    pub width: Pixels,
    pub align_end: bool,
    /// A second, muted line under the title, such as the column's type.
    pub subtitle: Option<SharedString>,
    /// A variable-width filename column. The title keeps its two ends,
    /// and the full path is available on keyboard focus and pointer hover.
    filename: Option<SharedString>,
}

impl Column {
    pub fn new(title: impl Into<SharedString>, width: Pixels) -> Self {
        Self {
            title: title.into(),
            width,
            align_end: false,
            subtitle: None,
            filename: None,
        }
    }

    /// Lines the column's cells and title up at the end.
    pub fn align_end(mut self) -> Self {
        self.align_end = true;
        self
    }

    /// Draws `text` under the title, muted, in the mono face.
    pub fn subtitle(mut self, text: impl Into<SharedString>) -> Self {
        self.subtitle = Some(text.into());
        self
    }

    /// Share spare table width with other filename columns, keeping
    /// the supplied width as the minimum before scrolling sideways.
    pub fn filename(mut self, path: impl Into<SharedString>) -> Self {
        self.filename = Some(path.into());
        self
    }
}

/// The width a column takes when its handle is dragged to `pointer_x`, for a
/// column whose left edge is at `left` (both in window pixels): the distance
/// between them, never less than [`MIN_RESIZE_WIDTH`].
pub fn resized_width(left: f32, pointer_x: f32) -> f32 {
    (pointer_x - left).max(MIN_RESIZE_WIDTH)
}

/// What a header's resize handle carries while it is dragged: which table and
/// which column.
#[derive(Debug, Clone, PartialEq)]
struct ResizeColumn {
    table: ElementId,
    column: usize,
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

/// Called with a column when its header is clicked.
pub type HeaderClick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Called with a column and its new width while its handle is dragged.
pub type Resize = Rc<dyn Fn(usize, Pixels, &mut Window, &mut App)>;

/// Whether a row is selected.
pub type RowSelected = Rc<dyn Fn(usize) -> bool>;

type FullWidthRow = Rc<dyn Fn(usize, &mut Window, &mut App) -> Option<AnyElement>>;

type AccessibleRow = Rc<dyn Fn(usize, &App) -> (SharedString, SharedString)>;
type StyleRow = Rc<dyn Fn(usize, Div, &mut Window, &mut App) -> Div>;

/// A virtualized table. See the module documentation for an example.
#[derive(IntoElement)]
pub struct VirtualTable {
    id: ElementId,
    state: VirtualListState,
    columns: Rc<[Column]>,
    render_cell: RenderCell,
    full_width_row: Option<FullWidthRow>,
    focus: Option<FocusHandle>,
    selected: Option<usize>,
    rows_selected: Option<RowSelected>,
    accessible_rows: Option<(SharedString, AccessibleRow)>,
    style_row: Option<StyleRow>,
    sorted: Option<(usize, SortDirection)>,
    on_header_click: Option<HeaderClick>,
    on_resize: Option<Resize>,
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
            full_width_row: None,
            focus: None,
            selected: None,
            rows_selected: None,
            accessible_rows: None,
            style_row: None,
            sorted: None,
            on_header_click: None,
            on_resize: None,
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

    /// Marks every row for which `selected` says yes, for a selection of
    /// several rows. Asked for the rows in view only.
    pub fn rows_selected(mut self, selected: impl Fn(usize) -> bool + 'static) -> Self {
        self.rows_selected = Some(Rc::new(selected));
        self
    }

    /// Let section headings span the table. Returning None builds the
    /// usual cells for this row instead.
    pub fn full_width_rows(
        mut self,
        row: impl Fn(usize, &mut Window, &mut App) -> Option<AnyElement> + 'static,
    ) -> Self {
        self.full_width_row = Some(Rc::new(row));
        self
    }

    /// Label the grid and let the owner identify each rendered row by its
    /// data, even when the virtual list reuses a visible index.
    pub fn accessible_rows(
        mut self,
        label: impl Into<SharedString>,
        row: impl Fn(usize, &App) -> (SharedString, SharedString) + 'static,
    ) -> Self {
        self.accessible_rows = Some((label.into(), Rc::new(row)));
        self
    }

    /// Customize the appearance of a rendered data row.
    pub fn style_rows(
        mut self,
        style: impl Fn(usize, Div, &mut Window, &mut App) -> Div + 'static,
    ) -> Self {
        self.style_row = Some(Rc::new(style));
        self
    }

    /// Draws the sort indicator on `column`, pointing the way it runs.
    pub fn sorted(mut self, sorted: Option<(usize, SortDirection)>) -> Self {
        self.sorted = sorted;
        self
    }

    /// Makes each header a button that calls `handler` with its column. The
    /// release that ends a resize drag is not a header click.
    pub fn on_header_click(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_header_click = Some(Rc::new(handler));
        self
    }

    /// Gives each header a drag handle at its right edge. While it is dragged,
    /// `handler` is called with the column and its new width (see
    /// [`resized_width`]); the owner keeps it and passes it back in the columns.
    pub fn on_resize(
        mut self,
        handler: impl Fn(usize, Pixels, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_resize = Some(Rc::new(handler));
        self
    }
}

/// How wide the sort mark is, in logical pixels.
pub const SORT_MARK_SIZE: f32 = 12.;

/// The gap between a header's titles and its sort mark, in logical pixels.
pub const SORT_MARK_GAP: f32 = 4.;

/// The sort mark: the chevron from the icon set, pointing down for descending
/// and up for ascending, in the text colour. An svg paints only with a text
/// colour of its own, so the colour is set here (issue #313).
fn sort_mark(direction: SortDirection, theme: &Theme) -> gpui::Svg {
    let turn = match direction {
        SortDirection::Ascending => 0.5,
        SortDirection::Descending => 0.,
    };
    svg()
        .path(Icon::ChevronDown.path())
        .size(px(SORT_MARK_SIZE))
        .flex_none()
        .text_color(theme.text)
        .with_transformation(Transformation::rotate(percentage(turn)))
}

/// The sort indicator: the [`sort_mark`] in a box the tests can find.
fn sort_indicator(direction: SortDirection, theme: &Theme) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .debug_selector(move || format!("sorted-{}", direction.word()))
        .child(sort_mark(direction, theme))
}

/// One line of a header: as wide as the titles, clipping what does not fit at
/// its end. In a column that lines up at the end, a spacer before the text
/// pushes it to the end while it fits and shrinks to nothing when it does not,
/// so text never runs past the start edge.
fn header_line(align_end: bool) -> Div {
    div()
        .flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .when(align_end, |this| this.child(div().flex_1()))
}

/// What a header does besides showing its title.
struct HeaderParts {
    sorted: Option<SortDirection>,
    on_click: Option<HeaderClick>,
    on_resize: Option<Resize>,
}

/// One header: the title, the subtitle under it, the sort indicator, and the
/// resize handle at the right edge.
fn header_cell(
    table: &ElementId,
    col: usize,
    column: &Column,
    parts: HeaderParts,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // The title is letter-spaced, one box per character (see
    // `TypeStyle::text`), so it cannot end in an ellipsis: it keeps its whole
    // width and the line clips it at the end. The default width leaves room
    // for it (`relatitor_core::result::table::header_width`). The type is one
    // run of text and ends in an ellipsis when it does not fit.
    let title = div()
        .debug_selector(move || format!("table-header-title-{col}"))
        .when(parts.sorted.is_some(), |this| this.text_color(theme.text))
        .map(|title| {
            if column.filename.is_some() {
                MONO.apply(title)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .child(column.title.clone())
            } else {
                title.flex_none().child(CAPTION.text(column.title.clone()))
            }
        });
    let titles = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(header_line(column.align_end).child(title))
        .when_some(column.subtitle.clone(), |this, subtitle| {
            this.child(
                header_line(column.align_end).child(
                    SMALL
                        .apply(div())
                        .debug_selector(move || format!("table-header-type-{col}"))
                        .min_w_0()
                        .font_family(MONO.face.family())
                        .text_color(theme.muted)
                        .truncate()
                        .child(subtitle),
                ),
            )
        });
    let body = cell(column)
        .when(column.filename.is_some(), |d| d.w_full())
        .h_full()
        .gap(px(SORT_MARK_GAP))
        .child(titles)
        .when_some(parts.sorted, |this, direction| {
            this.child(sort_indicator(direction, theme))
        });
    let text = theme.text;
    let handle_hover = theme.line_strong;
    div()
        .id(ElementId::NamedInteger("header".into(), col as u64))
        .debug_selector(move || format!("table-header-{col}"))
        .relative()
        .flex_none()
        .w(column.width)
        .when_some(column.filename.clone(), |d, path| {
            let header = d
                .flex_grow_1()
                .role(gpui::Role::ColumnHeader)
                .aria_label(column.title.clone());
            super::tooltip::Tooltip::on_focus_and_hover(
                header,
                format!("{table}-header-{col}"),
                path,
                46.,
                window,
                cx,
            )
        })
        .child(body)
        .when_some(parts.on_click, |this, on_click| {
            this.cursor_pointer()
                .hover(move |style| style.text_color(text))
                .on_click(move |_, window, cx| {
                    if !cx.has_active_drag() {
                        on_click(col, window, cx);
                    }
                })
        })
        .when_some(parts.on_resize, |this, on_resize| {
            let drag = ResizeColumn {
                table: table.clone(),
                column: col,
            };
            let mine = drag.clone();
            this.on_drag_move::<ResizeColumn>(move |event, window, cx| {
                if *event.drag(cx) == mine {
                    let width = resized_width(
                        f32::from(event.bounds.left()),
                        f32::from(event.event.position.x),
                    );
                    on_resize(col, px(width), window, cx);
                }
            })
            .child(
                div()
                    .id(ElementId::NamedInteger("resize".into(), col as u64))
                    .debug_selector(move || format!("table-resize-{col}"))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(RESIZE_HANDLE_WIDTH))
                    .cursor(CursorStyle::ResizeColumn)
                    .hover(move |style| style.bg(handle_hover))
                    .on_drag(drag, |_, _, _, cx| cx.new(|_| EmptyView)),
            )
        })
        .into_any_element()
}

/// A cell's box: the column's width, its padding and its alignment.
fn cell(column: &Column) -> Div {
    div()
        .w(column.width)
        .flex_none()
        .when(column.filename.is_some(), |d| d.flex_grow_1())
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .overflow_hidden()
        .when(column.align_end, |this| this.justify_end())
}

impl RenderOnce for VirtualTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
            .children(self.columns.iter().enumerate().map(|(col, column)| {
                let parts = HeaderParts {
                    sorted: self
                        .sorted
                        .filter(|(sorted, _)| *sorted == col)
                        .map(|(_, direction)| direction),
                    on_click: self.on_header_click.clone(),
                    on_resize: self.on_resize.clone(),
                };
                header_cell(&self.id, col, column, parts, &theme, window, cx)
            }));

        let fixed = matches!(self.state.row_height(), RowHeight::Fixed(_));
        let columns = self.columns.clone();
        let render_cell = self.render_cell;
        let selected = self.selected;
        let rows_selected = self.rows_selected;
        let (label, accessible_row) = self.accessible_rows.unzip();
        let style_row = self.style_row;
        let (line, wash) = (theme.line, theme.select_wash);
        let render_row: RenderRow = Rc::new(move |row, window, cx| {
            if let Some(render) = &self.full_width_row
                && let Some(heading) = render(row, window, cx)
            {
                return heading;
            }
            let body =
                div()
                    .flex()
                    .w_full()
                    .when(fixed, |this| this.h_full())
                    .items_center()
                    .border_b_1()
                    .border_color(line)
                    .when(
                        selected == Some(row) || rows_selected.as_ref().is_some_and(|f| f(row)),
                        |this| this.bg(wash),
                    )
                    .children(columns.iter().enumerate().map(|(col, column)| {
                        cell(column).child(render_cell(row, col, window, cx))
                    }));
            let body = match &style_row {
                Some(style) => style(row, body, window, cx),
                None => body,
            };
            if let Some(accessible_row) = &accessible_row {
                let (id, label) = accessible_row(row, cx);
                body.id(id.clone())
                    .accessibility_id(id)
                    .role(gpui::Role::Row)
                    .aria_row_index(row)
                    .aria_label(label)
                    .into_any_element()
            } else {
                body.into_any_element()
            }
        });
        let rows = VirtualList::from_rc("rows", &self.state, render_row)
            .when_some(label, |rows, label| {
                rows.accessible(gpui::Role::Grid, label)
            });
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

    #[test]
    fn a_resized_column_follows_the_pointer_but_not_below_the_minimum() {
        assert_eq!(resized_width(100., 260.), 160.);
        assert_eq!(
            resized_width(100., 100. + MIN_RESIZE_WIDTH),
            MIN_RESIZE_WIDTH
        );
        assert_eq!(resized_width(100., 120.), MIN_RESIZE_WIDTH);
        assert_eq!(resized_width(100., 40.), MIN_RESIZE_WIDTH);
        let mut columns = vec![Column::new("a", px(80.)), Column::new("b", px(80.))];
        columns[0].width = px(resized_width(0., 200.));
        assert_eq!(column_offsets(&columns), [0., 200., 280.]);
        let typed = Column::new("n", px(80.)).subtitle("INTEGER");
        assert_eq!(typed.subtitle.as_deref(), Some("INTEGER"));
        assert_eq!(Column::new("n", px(80.)).subtitle, None);
    }

    #[gpui::test]
    fn the_sort_mark_is_painted_in_the_text_colour(cx: &mut TestAppContext) {
        // An svg with no text colour of its own is not painted (issue #313).
        for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
            let theme = cx.update(|cx| {
                theme::init_for_tests(choice, cx);
                cx.theme().clone()
            });
            for direction in [SortDirection::Ascending, SortDirection::Descending] {
                let mut mark = sort_mark(direction, &theme);
                assert_eq!(
                    mark.style().text.color,
                    Some(gpui::Hsla::from(theme.text)),
                    "{choice:?} {direction:?}"
                );
            }
        }
    }

    #[test]
    fn the_header_widths_in_the_core_match_the_typography() {
        use relatitor_core::result::table::{
            HEADER_PADDING, HEADER_TITLE_CHAR_WIDTH, HEADER_TYPE_CHAR_WIDTH, SORT_MARK_ROOM,
        };
        // Fira Code's advance is 0.6 em; the caption adds its tracking.
        // Within a rounding error: 0.6 and 0.7 are not exact in f32.
        const ROUNDING: f32 = 1e-4;
        const { assert!(CAPTION.size * (0.6 + CAPTION.tracking) <= HEADER_TITLE_CHAR_WIDTH + ROUNDING) };
        const { assert!(SMALL.size * 0.6 <= HEADER_TYPE_CHAR_WIDTH + ROUNDING) };
        assert_eq!(MONO.face, CAPTION.face);
        assert_eq!(CELL_PADDING * 2., HEADER_PADDING);
        assert_eq!(SORT_MARK_SIZE + SORT_MARK_GAP, SORT_MARK_ROOM);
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
                .selected(Some(3))
                .accessible_rows("Cases", |i, _| {
                    (format!("case-{i}").into(), format!("Case {i}").into())
                }),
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
    #[gpui::test]
    fn virtualized_accessible_rows_keep_identity_and_report_index(cx: &mut TestAppContext) {
        for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
            let mut app = cx.new_app();
            app.update(|cx| theme::init_for_tests(choice, cx));
            let (harness, cx) = app.add_window_view(|_, _| Harness {
                state: VirtualListState::fixed(500, px(20.)),
                cells: Rc::default(),
            });
            cx.simulate_accessibility_activation();
            let row = |cx: &mut gpui::VisualTestContext, index: usize| {
                cx.run_until_parked();
                let json = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
                let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
                tree["nodes"]
                    .as_object()
                    .unwrap()
                    .values()
                    .find(|node| node["aria"]["label"] == format!("Case {index}"))
                    .cloned()
            };
            let initial = row(cx, 3).unwrap();
            assert_eq!(initial["aria"]["role"], "Row");
            assert_eq!(initial["aria"]["row_index"], 3);
            assert!(initial["element_id"].is_string());
            let scroll = |cx: &mut gpui::VisualTestContext, index| {
                harness.update(cx, |h, cx| {
                    h.state.scroll_to(index);
                    cx.notify();
                });
            };
            scroll(cx, 250);
            assert!(row(cx, 3).is_none());
            let later = row(cx, 250).unwrap();
            assert_eq!(later["aria"]["row_index"], 250);
            assert_ne!(later["element_id"], initial["element_id"]);

            scroll(cx, 0);
            assert_eq!(row(cx, 3).unwrap()["element_id"], initial["element_id"]);
        }
    }
}
