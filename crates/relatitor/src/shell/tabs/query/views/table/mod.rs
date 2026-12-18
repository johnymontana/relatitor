//! The Table view of a result (issue #25, ADR-0031, story Q2): every row kept,
//! virtualized, each cell drawn by its type.
//!
//! ```text
//! ┌ Show first 1,000 rows · showing the first 1,000 of 52,310. Copy and … ┐
//! │                                      Copy · Export CSV · Export JSON │
//! │ name ▾       born          friend                                    │
//! │ STRING       DATE          NODE                                      │
//! │ Ada          10 Dec 1815   [Person] Grace Hopper                     │
//! └ …                                                                     ┘
//! ```
//!
//! [`ResultTable`] is a GPUI entity made in [`on_result`] for a result with
//! rows, and dropped with the next result. It owns everything the table needs
//! between frames: the scroll position, the sort and the row order it gives,
//! the column widths, the selection, the cells shown expanded and its focus.
//! It reads nothing from the [`Shell`] while drawing, so a pinned result
//! (issue #29) can own a table of its own.
//!
//! - Headers show each column's name and the engine's type. A click sorts by
//!   that column on the client ([`relatitor_core::result::table`]); a second
//!   click reverses it. The handle at a header's right edge resizes it.
//! - Cells are [`ValueView`](crate::ui::value_view::ValueView)s (see
//!   [`cells`]). A node or relationship shows a chip coloured from its label's
//!   slot, the same slot the graph view gives it: the database's saved slot
//!   once its preferences are loaded (issue #30, [`ResultTable::set_slots`]),
//!   and until then the slot by count in the result; clicking the chip selects
//!   that element ([`Shell::select_result_element`]). A double click shows a
//!   long value whole, and another folds it.
//! - A click selects a cell; Shift-click selects the rows from the last one
//!   clicked; Cmd-click (Ctrl-click off macOS) adds or removes a row. Cmd-C
//!   (Ctrl-C) in the table copies the cell, or the rows as TSV with a header.
//!   The Copy button copies the selection, or every row when nothing is
//!   selected. Export CSV and Export JSON write every kept row, in the order
//!   shown, to a file the person picks (see [`export`]).
//! - The row limit is a display limit (ADR-0048): a truncated result says
//!   "Show first N rows" and that copy and export cover the rows kept.

mod cells;
mod export;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, FocusHandle, Focusable, Modifiers, Pixels,
    WeakEntity, Window, actions, div, prelude::*, px,
};
use relatitor_core::graph::style::slot_map;
use relatitor_core::query::{QueryResult, RunKind, truncation_note_for_rows};
use relatitor_core::result::table::{
    RankedTable, SortDirection, cell_text, copy_note, default_widths, label_slots, sorted_order,
    to_tsv, tsv_header,
};
use relatitor_core::result::{ColumnType, ResultSet, Value, group_thousands};
use relatitor_core::shell::{DatabaseId, ResultSlot, Selected};

use crate::icons::{Icon, icon};
use crate::shell::{
    ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell, StatusMessage, keys,
};
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::pill::PillTone;
use crate::ui::virtual_list::VirtualListState;
use crate::ui::virtual_table::{Column, VirtualTable};

pub use export::ExportFormat;
pub(in crate::shell) use export::save;

actions!(
    result_table,
    [
        /// Copy the selected cell, or the selected rows as TSV.
        CopySelection,
        /// Export the result's kept rows as CSV.
        ExportCsv,
        /// Export the result's kept rows as JSON.
        ExportJson,
    ]
);

/// The key context of a focused result table. Cmd-C (Ctrl-C) is bound in it.
pub const KEY_CONTEXT: &str = "ResultTable";

/// The height of a row, in logical pixels, while no cell is expanded.
pub const ROW_HEIGHT: f32 = 28.;

/// Registers the table's actions. Listed in `shell::registry::PROVIDERS`.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(
        ActionEntry::new::<CopySelection>(
            "table.copy",
            "Copy the selected cells",
            ActionScope::Database,
            MapsTo::AppOnly,
        )
        .shortcut(
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            Some(KEY_CONTEXT),
            keys("⌘C", "Ctrl+C"),
        ),
    )?;
    r.register(ActionEntry::new::<ExportCsv>(
        "table.export_csv",
        "Export the result as CSV",
        ActionScope::Database,
        MapsTo::Relate("relate query --csv"),
    ))?;
    r.register(ActionEntry::new::<ExportJson>(
        "table.export_json",
        "Export the result as JSON",
        ActionScope::Database,
        MapsTo::Relate("relate query --json"),
    ))
}

/// What is selected in a table. Rows are indexes into the result's rows, so a
/// selection stays with its rows when the table is sorted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TableSelection {
    #[default]
    None,
    /// One cell: its row and its column.
    Cell { row: usize, column: usize },
    /// Whole rows, and the row a Shift-click counts from.
    Rows {
        rows: BTreeSet<usize>,
        anchor: usize,
    },
}

/// A result's rows as a virtualized table. See the module documentation.
pub struct ResultTable {
    pub(in crate::shell::tabs::query) result: Arc<ResultSet>,
    ranked: Option<RankedTable>,
    database: DatabaseId,
    shell: WeakEntity<Shell>,
    list: VirtualListState,
    sort: Option<(usize, SortDirection)>,
    /// The result's rows in the order shown: `order[shown] = row`.
    order: Rc<Vec<usize>>,
    /// Where each of the result's rows is shown: `positions[row] = shown`.
    positions: Vec<usize>,
    widths: Vec<f32>,
    selection: TableSelection,
    focus: FocusHandle,
    /// The cells shown whole, as (row, column).
    expanded: Rc<HashSet<(usize, usize)>>,
    slots: Rc<BTreeMap<String, u32>>,
}

impl ResultTable {
    /// A table of `rows`, which database `database` returned. `shell` is told
    /// when a node or relationship chip is clicked, and shows what copy and
    /// export did on its status bar.
    pub fn new(
        rows: Arc<ResultSet>,
        database: DatabaseId,
        shell: WeakEntity<Shell>,
        cx: &mut Context<Self>,
    ) -> Self {
        let count = rows.rows.len();
        Self {
            list: VirtualListState::fixed(count, px(ROW_HEIGHT)),
            ranked: None,
            sort: None,
            order: Rc::new((0..count).collect()),
            positions: (0..count).collect(),
            widths: default_widths(&rows, crate::device_zone::zone(cx)),
            selection: TableSelection::None,
            focus: cx.focus_handle(),
            expanded: Rc::default(),
            slots: Rc::new(label_slots(&rows)),
            result: rows,
            database,
            shell,
        }
    }

    /// Colours the chips from `slots`, label to slot, such as the database's
    /// saved colours (`relatitor_core::graph::style::slot_map`). A label not
    /// in it is neutral.
    pub fn set_slots(&mut self, slots: Rc<BTreeMap<String, u32>>, cx: &mut Context<Self>) {
        if self.slots != slots {
            self.slots = slots;
            cx.notify();
        }
    }

    /// Highlights the rows that hold one of `node_ids` in a node cell, as a
    /// row selection, without taking the focus: a selection made elsewhere
    /// (the graph, the map, the inspector) shows in the table (issue #337).
    /// With none of them here, nothing is selected.
    pub fn select_rows_of(&mut self, node_ids: &[String], cx: &mut Context<Self>) {
        let rows: BTreeSet<usize> = self
            .result
            .rows
            .iter()
            .enumerate()
            .filter(|(_, values)| {
                values.iter().any(|value| match value {
                    Value::Node(node) => node_ids.iter().any(|id| *id == node.id.to_string()),
                    _ => false,
                })
            })
            .map(|(row, _)| row)
            .collect();
        let next = match rows.first().copied() {
            Some(anchor) => TableSelection::Rows { rows, anchor },
            None => TableSelection::None,
        };
        if next != self.selection {
            self.selection = next;
            cx.notify();
        }
    }

    /// The id of the first node in the `n`-th row shown, from 0.
    pub fn node_id_at(&self, n: usize) -> Option<String> {
        let row = *self.order.get(n)?;
        self.result
            .rows
            .get(row)?
            .iter()
            .find_map(|value| match value {
                Value::Node(node) => Some(node.id.to_string()),
                _ => None,
            })
    }

    /// What is selected in the table.
    #[cfg_attr(not(test), allow(dead_code))] // Read by the tests.
    pub fn selection(&self) -> &TableSelection {
        &self.selection
    }

    /// The slots the chips are coloured from.
    #[cfg_attr(not(test), allow(dead_code))] // Read by the tests.
    pub fn slots(&self) -> &BTreeMap<String, u32> {
        &self.slots
    }

    /// Sorts by `column`: ascending the first time, then the other way each
    /// time it is asked again.
    pub fn sort_by(&mut self, column: usize, cx: &mut Context<Self>) {
        if column >= self.result.columns.len() {
            return;
        }
        let direction = match self.sort {
            Some((sorted, direction)) if sorted == column => direction.reversed(),
            _ => SortDirection::Ascending,
        };
        self.sort = Some((column, direction));
        let order = sorted_order(&self.result.rows, column, direction);
        self.positions = vec![0; order.len()];
        for (shown, &row) in order.iter().enumerate() {
            self.positions[row] = shown;
        }
        self.order = Rc::new(order);
        cx.notify();
    }

    /// Sets `column`'s width.
    pub fn resize(&mut self, column: usize, width: Pixels, cx: &mut Context<Self>) {
        if let Some(slot) = self.widths.get_mut(column) {
            *slot = f32::from(width);
            cx.notify();
        }
    }

    /// A click on the cell shown at `shown`, `column`, with `modifiers` held:
    /// see the module documentation.
    fn click_cell(
        &mut self,
        shown: usize,
        column: usize,
        modifiers: Modifiers,
        double: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let Some(&row) = self.order.get(shown) else {
            return;
        };
        let expandable = self.expanded.contains(&(row, column))
            || self
                .result
                .rows
                .get(row)
                .and_then(|values| values.get(column))
                .is_some_and(cells::foldable);
        if double && expandable {
            self.toggle_expanded(row, column, cx);
            return;
        }
        let anchor = match &self.selection {
            TableSelection::Cell { row, .. } => Some(*row),
            TableSelection::Rows { anchor, .. } => Some(*anchor),
            TableSelection::None => None,
        };
        let was_rows = matches!(self.selection, TableSelection::Rows { .. });
        self.selection = if modifiers.shift {
            let anchor = anchor.unwrap_or(row);
            let (from, to) = {
                let a = self.positions.get(anchor).copied().unwrap_or(shown);
                (a.min(shown), a.max(shown))
            };
            TableSelection::Rows {
                rows: self.order[from..=to].iter().copied().collect(),
                anchor,
            }
        } else if modifiers.secondary(cx) {
            let mut rows = match std::mem::take(&mut self.selection) {
                TableSelection::Rows { rows, .. } => rows,
                TableSelection::Cell { row, .. } => BTreeSet::from([row]),
                TableSelection::None => BTreeSet::new(),
            };
            if !rows.remove(&row) {
                rows.insert(row);
            }
            if rows.is_empty() {
                TableSelection::None
            } else {
                TableSelection::Rows { rows, anchor: row }
            }
        } else {
            TableSelection::Cell { row, column }
        };
        // Keep ordinary table selection local. In edit mode a row
        // selection is also the target of Bulk edit. A plain click after
        // selecting rows must clear the previous targets.
        if was_rows || matches!(self.selection, TableSelection::Rows { .. }) {
            self.shell
                .update(cx, |shell, cx| {
                    if shell.edits.stage(self.database).is_some()
                        && let Some(db) = shell.route.workspace_mut().get_mut(self.database)
                    {
                        db.select_many(relatitor_core::edit::bulk::row_selection(
                            self.selected_rows()
                                .iter()
                                .filter_map(|&row| self.result.rows.get(row).map(Vec::as_slice)),
                        ));
                        cx.notify();
                    }
                })
                .ok();
        }
        cx.notify();
    }

    /// Shows the cell at `row`, `column` whole, or folds it again. While any
    /// cell is shown whole, rows take the height they draw at.
    fn toggle_expanded(&mut self, row: usize, column: usize, cx: &mut Context<Self>) {
        let mut expanded = (*self.expanded).clone();
        if !expanded.remove(&(row, column)) {
            expanded.insert((row, column));
        }
        let first = self.list.first_visible();
        let count = self.result.rows.len();
        self.list = if expanded.is_empty() {
            VirtualListState::fixed(count, px(ROW_HEIGHT))
        } else {
            VirtualListState::measured(count)
        };
        self.list.scroll_to(first);
        self.expanded = Rc::new(expanded);
        cx.notify();
    }

    /// The rows selected, in the order shown.
    fn selected_rows(&self) -> Vec<usize> {
        match &self.selection {
            TableSelection::Rows { rows, .. } => {
                let mut rows: Vec<usize> = rows.iter().copied().collect();
                rows.sort_by_key(|row| self.positions.get(*row).copied().unwrap_or(usize::MAX));
                rows
            }
            _ => Vec::new(),
        }
    }

    /// The text Cmd-C copies: the selected cell's text, or the selected rows
    /// as TSV under a header row. `None` when nothing is selected.
    pub fn selection_text(&self) -> Option<String> {
        match &self.selection {
            TableSelection::None => None,
            TableSelection::Cell { row, column } => self
                .result
                .rows
                .get(*row)
                .and_then(|values| values.get(*column))
                .map(cell_text),
            TableSelection::Rows { .. } => {
                let rows = self.selected_rows();
                Some(format!(
                    "{}{}",
                    tsv_header(&self.result, None),
                    to_tsv(&self.result.rows, &rows, None)
                ))
            }
        }
    }

    /// Every kept row, in the order shown, as TSV under a header row.
    pub fn all_text(&self) -> String {
        format!(
            "{}{}",
            tsv_header(&self.result, None),
            to_tsv(&self.result.rows, &self.order, None)
        )
    }

    /// Copies the selection to the clipboard. With `all_when_empty`, copies
    /// every row when nothing is selected (the Copy button); otherwise copies
    /// nothing then (Cmd-C).
    pub fn copy(&mut self, all_when_empty: bool, cx: &mut Context<Self>) {
        let (text, what) = match (&self.selection, self.selection_text()) {
            (TableSelection::Cell { .. }, Some(text)) => (text, "1 cell".to_owned()),
            (TableSelection::Rows { rows, .. }, Some(text)) => (text, rows_words(rows.len())),
            _ if all_when_empty => (self.all_text(), rows_words(self.result.rows.len())),
            _ => return,
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.tell(
            StatusMessage {
                text: format!("Copied {what}").into(),
                icon: Icon::Copy,
                tone: PillTone::Neutral,
            },
            cx,
        );
    }

    /// Asks where to save the kept rows as `format`, then writes them there off
    /// the UI thread, in the order shown.
    pub fn export(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        export::start(self, format, cx);
    }

    /// Shows `message` on the status bar.
    fn tell(&self, message: StatusMessage, cx: &mut App) {
        self.shell
            .update(cx, |shell, cx| {
                shell.update_status_bar(cx, |bar| bar.set_global_message(Some(message)))
            })
            .ok();
    }

    /// The columns as the table draws them: name, type and width.
    fn columns(&self) -> Vec<Column> {
        self.result
            .columns
            .iter()
            .zip(&self.widths)
            .map(|(column, width)| {
                let drawn = Column::new(column.name.clone(), px(*width))
                    .subtitle(column.column_type.as_str().to_owned());
                if matches!(
                    column.column_type,
                    ColumnType::Integer | ColumnType::Float | ColumnType::Duration
                ) {
                    drawn.align_end()
                } else {
                    drawn
                }
            })
            .collect()
    }
}

/// `1 row`, `3 rows`.
pub(in crate::shell) fn rows_words(n: usize) -> String {
    format!(
        "{} {}",
        group_thousands(n),
        if n == 1 { "row" } else { "rows" }
    )
}

/// The line above the table when the row limit cut the result: "Show first
/// 1,000 rows · showing the first 1,000 of 52,310. Copy and export include the
/// 1,000 rows kept, not all 52,310." `None` when every row was kept.
pub fn truncation_line(result: &ResultSet) -> Option<String> {
    let note = truncation_note_for_rows(result.rows.len(), result.total_rows, result.truncated)?;
    let mut line = format!("Show first {} · {note}.", rows_words(result.rows.len()));
    if let Some(copy) = copy_note(result) {
        line.push(' ');
        line.push_str(&copy);
    }
    Some(line)
}

impl Focusable for ResultTable {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ResultTable {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let selected_cell = match &self.selection {
            TableSelection::Cell { row, column } => Some((*row, *column)),
            _ => None,
        };
        let selected_rows: Rc<BTreeSet<usize>> = Rc::new(match &self.selection {
            TableSelection::Rows { rows, .. } => rows.clone(),
            _ => BTreeSet::new(),
        });
        let context = Rc::new(cells::CellContext {
            result: self.result.clone(),
            score_column: self.ranked.as_ref().and_then(|ranked| ranked.score_column),
            order: self.order.clone(),
            slots: self.slots.clone(),
            expanded: self.expanded.clone(),
            selected_cell,
            table: this.clone(),
            shell: self.shell.clone(),
            database: self.database,
            theme: Rc::new(theme.clone()),
        });
        let order = self.order.clone();
        let rows_selected = selected_rows.clone();
        let table = VirtualTable::new("result-table", &self.list, self.columns(), {
            let context = context.clone();
            move |shown, column, window, cx| cells::cell(&context, shown, column, window, cx)
        })
        .track_focus(&self.focus)
        .rows_selected(move |shown| {
            order
                .get(shown)
                .is_some_and(|row| rows_selected.contains(row))
        })
        .sorted(self.sort)
        .on_header_click({
            let this = this.clone();
            move |column, _, cx| {
                this.update(cx, |table, cx| table.sort_by(column, cx)).ok();
            }
        })
        .on_resize({
            let this = this.clone();
            move |column, width, _, cx| {
                this.update(cx, |table, cx| table.resize(column, width, cx))
                    .ok();
            }
        });

        let note = truncation_line(&self.result);
        // The same table is used in the narrow Ask rail. Keep the note
        // readable and let whole actions flow to the next line in tab order.
        let bar = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .when_some(
                self.ranked.as_ref().map(|ranked| ranked.source.clone()),
                |bar, source| {
                    bar.child(
                        SMALL
                            .apply(div())
                            .id("neighbour-source")
                            .role(gpui::Role::Status)
                            .debug_selector(|| "neighbour-source".into())
                            .aria_label(source.clone())
                            .flex_1()
                            .min_w(px(200.))
                            .truncate()
                            .text_color(theme.muted)
                            .tooltip(crate::ui::tooltip::Tooltip::text(source.clone(), None))
                            .child(source),
                    )
                },
            )
            .when_some(note, |bar, note| {
                bar.child(
                    div()
                        .debug_selector(|| "table-truncation-note".into())
                        .flex_1()
                        .min_w(px(152.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(theme.muted)
                        .child(icon(Icon::Info).size(px(14.)))
                        .child(SMALL.apply(div()).min_w_0().child(note)),
                )
            })
            .child(
                div()
                    .debug_selector(|| "table-copy-control".into())
                    .flex_none()
                    .child(
                        Button::new("table-copy", "Copy")
                            .icon(Icon::Copy)
                            .on_click(cx.listener(|table, _, _, cx| table.copy(true, cx))),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "table-csv-control".into())
                    .flex_none()
                    .child(
                        Button::new("table-export-csv", "Export CSV")
                            .icon(Icon::Download)
                            .on_click(
                                cx.listener(|table, _, _, cx| table.export(ExportFormat::Csv, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "table-json-control".into())
                    .flex_none()
                    .child(
                        Button::new("table-export-json", "Export JSON")
                            .icon(Icon::Download)
                            .on_click(
                                cx.listener(|table, _, _, cx| table.export(ExportFormat::Json, cx)),
                            ),
                    ),
            );

        let empty = self.result.rows.is_empty();
        div()
            .id("result-table-view")
            .debug_selector(|| "result-table".into())
            .key_context(KEY_CONTEXT)
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(theme.ground)
            .on_action(cx.listener(|table, _: &CopySelection, _, cx| table.copy(false, cx)))
            .on_action(
                cx.listener(|table, _: &ExportCsv, _, cx| table.export(ExportFormat::Csv, cx)),
            )
            .on_action(
                cx.listener(|table, _: &ExportJson, _, cx| table.export(ExportFormat::Json, cx)),
            )
            .child(bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(table)
                    .when(empty, |this| {
                        this.child(
                            div()
                                .debug_selector(|| "table-no-rows".into())
                                .absolute()
                                .top(px(56.))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .text_color(theme.muted)
                                .child(SMALL.text("No rows")),
                        )
                    }),
            )
    }
}

/// What the Table view keeps between frames: the table of the last result,
/// when it had rows.
#[derive(Default)]
pub struct TableView {
    pub table: Option<Entity<ResultTable>>,
}

/// Database `id` has a new result in `db.result()`: a table for its rows, or
/// none.
pub fn on_result(
    shell: &mut Shell,
    id: DatabaseId,
    ranked: Option<RankedTable>,
    cx: &mut Context<Shell>,
) {
    let result = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| match db.result() {
            ResultSlot::Ready(result) => Some(result),
            _ => None,
        });
    let weak = cx.entity().downgrade();
    let table = result.and_then(|result| {
        let rows = Arc::new(result.output.rows()?.clone());
        Some(cx.new(|cx| {
            let mut table = ResultTable::new(rows, id, weak, cx);
            table.ranked = ranked;
            table
        }))
    });
    if let Some(tab) = shell.query.get_mut(id) {
        tab.views.table.table = table;
    }
    restyle(shell, id, cx);
}

/// Colours database `id`'s table chips from its saved label colours, once
/// they are loaded (issue #30).
pub fn restyle(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(colours) = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.label_colours())
    else {
        return;
    };
    let slots = Rc::new(slot_map(colours));
    if let Some(table) = shell
        .query
        .get(id)
        .and_then(|tab| tab.views.table.table.clone())
    {
        table.update(cx, |table, cx| table.set_slots(slots, cx));
    }
}

pub fn render(
    shell: &Shell,
    id: DatabaseId,
    result: &QueryResult,
    _window: &mut Window,
    _cx: &mut Context<Shell>,
) -> AnyElement {
    let table = shell
        .query
        .get(id)
        .and_then(|tab| tab.views.table.table.clone());
    match table {
        Some(table) if result.output.rows().is_some() => table.into_any_element(),
        _ => {
            let message = if result.request.kind == RunKind::Explain {
                "Explain plans without running."
            } else {
                "Run the statement to see its rows."
            };
            crate::shell::pages::placeholder(
                EmptyState::new(Icon::Table, "This result has no rows").message(message),
            )
        }
    }
}

impl Shell {
    /// Selects `selected`, a node or relationship from a result, in database
    /// `id`, for the inspector and the graph (`db.selection()`, the one
    /// selection). It does not talk to the graph page; the graph view follows
    /// the selection.
    pub(in crate::shell) fn select_result_element(
        &mut self,
        id: DatabaseId,
        selected: Option<Selected>,
        cx: &mut Context<Shell>,
    ) {
        if let Some(db) = self.route.workspace_mut().get_mut(id) {
            db.select(selected);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests;
