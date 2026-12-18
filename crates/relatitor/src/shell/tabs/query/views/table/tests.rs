//! The Table view, headless (issue #25). No graph surface is made
//! (`SurfacePolicy::Never`), no file dialog opens, and the clipboard is the
//! test platform's, so these run on every platform in CI.
//!
//! Most tests draw a [`ResultTable`] built in memory beside a shell whose
//! database is only begun opening (no store), so they need no fixture. One
//! test runs a statement on a copy of the `basic.rl` fixture through the Query
//! tab; it skips with a message when the fixtures are not built, unless
//! `RELATITOR_REQUIRE_FIXTURES=1` (CI sets it).

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Entity, Modifiers, Render, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use relatitor_core::query::RunKind;
use relatitor_core::result::table::SortDirection;
use relatitor_core::result::{
    Column, ColumnType, Map, Node, QueryKind, Relationship, ResultSet, Timings, Value,
};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, Selected, ShellLayout,
};

use crate::shell::export::{ExportFormat, outcome_message};

use super::export::{contents, write};
use super::*;
use crate::query_runner::POLL_INTERVAL;
use crate::shell::tabs::query::ResultView;
use crate::shell::tabs::query::tests::basic_copy;
use crate::shell::{SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

/// A window with a shell (not drawn) and the table under test (drawn).
struct Harness {
    shell: Entity<Shell>,
    table: Option<Entity<ResultTable>>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(self.table.clone())
    }
}

fn result_of(columns: &[(&str, ColumnType)], rows: Vec<Vec<Value>>) -> ResultSet {
    let n = rows.len() as u64;
    ResultSet {
        columns: columns
            .iter()
            .map(|(name, column_type)| Column {
                name: (*name).to_owned(),
                column_type: column_type.clone(),
            })
            .collect(),
        rows,
        truncated: false,
        kept_rows: n,
        total_rows: n,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

fn node(id: i64, label: &str, name: &str) -> Value {
    let mut properties = Map::new();
    properties.insert("name".into(), Value::String(name.into()));
    Value::Node(Node {
        id,
        labels: vec![label.into()],
        properties,
    })
}

fn knows(id: i64, start: i64, end: i64) -> Value {
    Value::Relationship(Relationship {
        id,
        start,
        end,
        rel_type: "KNOWS".into(),
        properties: Map::new(),
    })
}

/// Draws a table of `result` beside a shell with one database, begun opening.
fn show(
    cx: &mut TestAppContext,
    result: ResultSet,
) -> (
    Entity<Harness>,
    Entity<ResultTable>,
    DatabaseId,
    &mut VisualTestContext,
) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (harness, cx) = cx.add_window_view(|window, cx| {
        let shell = cx.new(|cx| {
            Shell::new(
                ShellLayout::default(),
                None,
                SurfacePolicy::Never,
                window,
                cx,
            )
        });
        Harness { shell, table: None }
    });
    cx.simulate_resize(size(px(1000.), px(600.)));
    let shell = harness.read_with(cx, |h, _| h.shell.clone());
    let id = shell.update(cx, |s, _| {
        s.route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path(Path::new("not-opened.rl")))
    });
    let table = harness.update(cx, |h, cx| {
        let weak = h.shell.downgrade();
        let table = cx.new(|cx| ResultTable::new(Arc::new(result), id, weak, cx));
        h.table = Some(table.clone());
        cx.notify();
        table
    });
    cx.run_until_parked();
    (harness, table, id, cx)
}

fn shell_of(harness: &Entity<Harness>, cx: &mut VisualTestContext) -> Entity<Shell> {
    harness.read_with(cx, |h, _| h.shell.clone())
}

fn click(selector: &'static str, modifiers: Modifiers, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), modifiers);
    cx.run_until_parked();
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

/// Ada knows Grace; Alan has no friend; a company.
fn people() -> ResultSet {
    result_of(
        &[
            ("p", ColumnType::Node),
            ("r", ColumnType::Relationship),
            ("age", ColumnType::Integer),
        ],
        vec![
            vec![
                node(1, "Person", "Ada"),
                knows(10, 1, 2),
                Value::Integer(36),
            ],
            vec![node(2, "Person", "Grace"), Value::Null, Value::Integer(85)],
            vec![node(3, "Company", "Acme"), Value::Null, Value::Null],
            vec![node(4, "Person", "Alan"), Value::Null, Value::Integer(41)],
        ],
    )
}

#[gpui::test]
fn ranked_neighbours_format_only_the_projected_score(cx: &mut TestAppContext) {
    use crate::shell::tabs::query::{Presentation, tests::request};
    use relatitor_core::{
        explore::scatter,
        inspect::similar::{SimilarSearch, SimilarSource},
        query::QueryOutput,
        result::Map,
    };

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let score = 0.765_012_345_678_912_3;
        let rows = result_of(
            &[
                ("node", ColumnType::Node),
                ("raw_score", ColumnType::Float),
                ("score", ColumnType::Float),
                ("rank", ColumnType::Integer),
            ],
            vec![vec![
                node(1, "Item", "Sample"),
                Value::Float(4.32165),
                Value::Float(score),
                Value::Integer(1),
            ]],
        );
        let mut result = QueryResult {
            request: request(RunKind::Run),
            output: QueryOutput::Rows(rows.clone()),
            took: Duration::ZERO,
            snapshot_at: std::time::SystemTime::now(),
        };
        let selection = scatter::ranked_neighbours(
            &[],
            SimilarSearch {
                index: "item_embedding".into(),
                source: SimilarSource::Node(18),
            },
            "Item 18".into(),
        );
        result.request.statement = scatter::SHOW_RANKED.into();
        result.request.params = selection.params;
        let Value::Map(params) = result.request.params.get_mut("selection").unwrap() else {
            panic!("the generated selection contains a map");
        };
        params.extend(Map::from([
            ("source".into(), Value::String("Untrusted caption".into())),
            ("score".into(), Value::String("raw_score".into())),
        ]));
        let ordinary = Presentation::of(&result);
        assert_eq!(ordinary.view, ResultView::Graph);
        assert!(ordinary.ranked.is_none());

        result.request.ranked_origin = Some(selection.origin);
        let ranked = Presentation::of(&result);
        assert_eq!(ranked.view, ResultView::Table);
        let roles = ranked.ranked.as_ref().unwrap();
        assert_eq!(roles.source, "Item 18");
        assert_eq!(roles.score_column, Some(2));
        let mut app = cx.new_app();
        let (_harness, table, _, cx) = show(&mut app, rows);
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        cx.simulate_accessibility_activation();
        table.update(cx, |table, cx| {
            table.ranked = ranked.ranked;
            cx.notify();
        });
        cx.run_until_parked();
        let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
        let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
        let scores = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|n| n["aria"]["role"] == "Cell")
            .filter_map(|n| n["aria"]["label"].as_str())
            .collect::<Vec<_>>();
        assert!(scores.contains(&"0.765"));
        assert!(!scores.contains(&"4.322"));

        click("cell-0-2", Modifiers::none(), cx);
        cx.dispatch_action(CopySelection);
        cx.run_until_parked();
        assert_eq!(clipboard(cx), Some(score.to_string()));
        table.read_with(cx, |table, _| {
            for format in [ExportFormat::Csv, ExportFormat::Json] {
                assert!(contents(format, &table.result, &[0]).contains(&score.to_string()));
            }
        });
    }
}

#[gpui::test]
fn nodes_draw_chips_and_a_chip_click_selects_the_node(cx: &mut TestAppContext) {
    let (harness, table, id, cx) = show(cx, people());
    let shell = shell_of(&harness, cx);
    for selector in ["chip-0-0", "chip-1-0", "chip-2-0", "chip-0-1"] {
        assert!(drawn(selector, cx), "{selector} is a chip");
    }
    assert!(!drawn("chip-0-2", cx), "an integer is not a chip");

    click("chip-1-0", Modifiers::none(), cx);
    let selection = shell.read_with(cx, |s, _| {
        s.workspace().get(id).and_then(|db| db.selection().cloned())
    });
    assert_eq!(selection, Some(Selected::Node("2".into())));
    // The chip's cell is the table's selection too.
    assert_eq!(
        table.read_with(cx, |t, _| t.selection.clone()),
        TableSelection::Cell { row: 1, column: 0 }
    );

    click("chip-0-1", Modifiers::none(), cx);
    let selection = shell.read_with(cx, |s, _| {
        s.workspace().get(id).and_then(|db| db.selection().cloned())
    });
    assert_eq!(selection, Some(Selected::Relationship("10".into())));
}

#[gpui::test]
fn an_empty_result_keeps_its_columns_and_types(cx: &mut TestAppContext) {
    let empty = result_of(
        &[("name", ColumnType::Any), ("born", ColumnType::Date)],
        Vec::new(),
    );
    let (_harness, table, _id, cx) = show(cx, empty);
    assert!(drawn("table-header-0", cx));
    assert!(drawn("table-header-1", cx));
    assert!(drawn("table-no-rows", cx), "No rows is said");
    assert!(!drawn("cell-0-0", cx));
    let columns = table.read_with(cx, |t, _| t.columns());
    assert_eq!(columns.len(), 2);
    assert_eq!(columns[0].title.as_ref(), "name");
    assert_eq!(columns[0].subtitle.as_deref(), Some("ANY"));
    assert_eq!(columns[1].subtitle.as_deref(), Some("DATE"));
}

#[gpui::test]
fn copying_a_cell_and_rows_puts_tsv_on_the_clipboard(cx: &mut TestAppContext) {
    let result = result_of(
        &[("name", ColumnType::String), ("age", ColumnType::Integer)],
        vec![
            vec![Value::String("Ada\tL".into()), Value::Integer(36)],
            vec![Value::String("Grace".into()), Value::Null],
            vec![Value::String("Alan".into()), Value::Integer(41)],
        ],
    );
    let (harness, table, _id, cx) = show(cx, result);
    let shell = shell_of(&harness, cx);

    // Nothing selected: Cmd-C copies nothing.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
    table.update(cx, |t, cx| t.copy(false, cx));
    assert_eq!(clipboard(cx).as_deref(), Some("before"));

    // A cell: its bare text, through the action in the table's key context.
    click("cell-0-0", Modifiers::none(), cx);
    cx.dispatch_action(CopySelection);
    cx.run_until_parked();
    assert_eq!(clipboard(cx).as_deref(), Some("Ada\tL"));
    let message = shell.read_with(cx, |s, _| s.status_bar().message(s.route()).cloned());
    assert_eq!(
        message.map(|m| m.text.to_string()).as_deref(),
        Some("Copied 1 cell")
    );

    // Rows: Shift-click selects from the cell clicked to this row.
    click("cell-2-1", Modifiers::shift(), cx);
    cx.dispatch_action(CopySelection);
    cx.run_until_parked();
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("name\tage\nAda\\tL\t36\nGrace\t\nAlan\t41\n")
    );

    // Cmd-click (Ctrl-click) takes a row out.
    let secondary = if cfg!(target_os = "macos") {
        Modifiers::command()
    } else {
        Modifiers::control()
    };
    click("cell-1-0", secondary, cx);
    cx.dispatch_action(CopySelection);
    cx.run_until_parked();
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("name\tage\nAda\\tL\t36\nAlan\t41\n")
    );

    // The Copy button copies the selection; with none, every row.
    table.update(cx, |t, cx| {
        t.selection = TableSelection::None;
        t.copy(true, cx);
    });
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("name\tage\nAda\\tL\t36\nGrace\t\nAlan\t41\n")
    );
}

#[gpui::test]
fn copying_a_zoned_datetime_cell_copies_the_stored_value(cx: &mut TestAppContext) {
    use relatitor_core::result::{Date, DateTime, LocalTime, Tz};
    let stored = DateTime {
        date: Date {
            year: 2026,
            month: 12,
            day: 31,
        },
        time: LocalTime {
            hour: 23,
            minute: 30,
            second: 0,
            nanosecond: 0,
        },
        offset_seconds: -5 * 3600,
        zone: Some("America/New_York".into()),
    };
    let result = result_of(
        &[("at", ColumnType::DateTime)],
        vec![vec![Value::DateTime(stored)]],
    );
    // The cell shows Tokyo's clock (1 Jan 2027, 13:30 +09:00); a copy keeps
    // the stored value (issue #278, provisional).
    cx.update(|cx| cx.set_global(crate::device_zone::DeviceZone(Some(Tz::Asia__Tokyo))));
    let (_harness, _table, _id, cx) = show(cx, result);
    click("cell-0-0", Modifiers::none(), cx);
    cx.dispatch_action(CopySelection);
    cx.run_until_parked();
    assert_eq!(
        clipboard(cx).as_deref(),
        Some("2026-12-31T23:30:00-05:00[America/New_York]")
    );
}

#[gpui::test]
fn the_copy_shortcut_is_bound_in_the_table_context(cx: &mut TestAppContext) {
    let result = result_of(&[("n", ColumnType::Integer)], vec![vec![Value::Integer(7)]]);
    let (_harness, _table, _id, cx) = show(cx, result);
    click("cell-0-0", Modifiers::none(), cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
    let keys = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    assert_eq!(clipboard(cx).as_deref(), Some("7"));
}

#[gpui::test]
fn a_header_click_sorts_and_a_second_reverses(cx: &mut TestAppContext) {
    let (_harness, table, _id, cx) = show(cx, people());
    assert_eq!(table.read_with(cx, |t, _| t.order.to_vec()), [0, 1, 2, 3]);

    click("table-header-2", Modifiers::none(), cx);
    assert_eq!(
        table.read_with(cx, |t, _| t.sort),
        Some((2, SortDirection::Ascending))
    );
    // 36, 41, 85, then null.
    assert_eq!(table.read_with(cx, |t, _| t.order.to_vec()), [0, 3, 1, 2]);
    assert!(drawn("sorted-ascending", cx));

    click("table-header-2", Modifiers::none(), cx);
    assert_eq!(
        table.read_with(cx, |t, _| t.sort),
        Some((2, SortDirection::Descending))
    );
    assert_eq!(table.read_with(cx, |t, _| t.order.to_vec()), [1, 3, 0, 2]);
    assert!(drawn("sorted-descending", cx));

    // The selection stays with its row, and copying follows the order shown.
    click("cell-0-2", Modifiers::none(), cx);
    assert_eq!(
        table.read_with(cx, |t, _| t.selection.clone()),
        TableSelection::Cell { row: 1, column: 2 }
    );
    table.update(cx, |t, cx| {
        t.selection = TableSelection::None;
        t.copy(true, cx);
    });
    let copied = clipboard(cx).unwrap();
    let first = copied.lines().nth(1).unwrap();
    assert!(first.starts_with("(:Person {name: \"Grace\"})"), "{first}");
}

/// The debug selectors of the header of column 0 or 1: the header, its title
/// and its type.
fn header_selectors(col: usize) -> [&'static str; 3] {
    match col {
        0 => [
            "table-header-0",
            "table-header-title-0",
            "table-header-type-0",
        ],
        1 => [
            "table-header-1",
            "table-header-title-1",
            "table-header-type-1",
        ],
        _ => unreachable!("only two columns are checked"),
    }
}

/// Checks that the header of `col` shows its title and type whole, inside its
/// padding, the title above the type, and, when `mark` is drawn, both before
/// the mark without touching it. In a column lined up at the end, both lines
/// end together. Bounds only, never text widths, so it holds on every
/// platform (issue #313).
fn assert_header_whole(
    col: usize,
    mark: Option<&'static str>,
    align_end: bool,
    cx: &mut VisualTestContext,
) {
    use crate::ui::virtual_table::{CELL_PADDING, SORT_MARK_GAP};
    const TOLERANCE: f32 = 0.5;
    let [header, title, kind] = header_selectors(col);
    let bounds = |selector: &'static str, cx: &mut VisualTestContext| {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"))
    };
    let header = bounds(header, cx);
    let title = bounds(title, cx);
    let kind = bounds(kind, cx);
    let start = f32::from(header.left()) + CELL_PADDING;
    let mut end = f32::from(header.right()) - CELL_PADDING;
    if let Some(mark) = mark {
        let mark = bounds(mark, cx);
        assert!(
            f32::from(mark.left()) >= start - TOLERANCE
                && f32::from(mark.right()) <= end + TOLERANCE,
            "column {col}: the mark {mark:?} is outside the header {header:?}"
        );
        assert!(mark.top() >= header.top() && mark.bottom() <= header.bottom());
        end = f32::from(mark.left()) - SORT_MARK_GAP;
    }
    for (what, line) in [("title", title), ("type", kind)] {
        assert!(
            f32::from(line.left()) >= start - TOLERANCE,
            "column {col}: the {what} {line:?} starts before the header {header:?}"
        );
        assert!(
            f32::from(line.right()) <= end + TOLERANCE,
            "column {col}: the {what} {line:?} runs past {end} in {header:?}"
        );
        assert!(line.top() >= header.top() && line.bottom() <= header.bottom());
    }
    // The title is drawn at its full width and clipped by its line, so being
    // inside is being whole. The type shrinks to its line and ends in an
    // ellipsis when it does not fit, so it is whole only with room to spare.
    assert!(
        f32::from(kind.size.width) + TOLERANCE < end - start,
        "column {col}: the type {kind:?} fills its line ({start}..{end}) and may be cut"
    );
    assert!(f32::from(title.bottom()) <= f32::from(kind.top()) + TOLERANCE);
    if align_end {
        assert!(
            (f32::from(title.right()) - f32::from(kind.right())).abs() <= TOLERANCE,
            "column {col}: {title:?} and {kind:?} do not end together"
        );
    }
}

#[gpui::test]
fn a_sorted_header_shows_its_direction_and_its_text_whole(cx: &mut TestAppContext) {
    let result = result_of(
        &[("r", ColumnType::Relationship), ("n", ColumnType::Integer)],
        vec![
            vec![knows(10, 1, 2), Value::Integer(1)],
            vec![knows(11, 2, 3), Value::Integer(5)],
        ],
    );
    let (_harness, table, _id, cx) = show(cx, result);
    // Unsorted: no mark, and both headers whole.
    assert!(!drawn("sorted-ascending", cx) && !drawn("sorted-descending", cx));
    assert_header_whole(0, None, false, cx);
    assert_header_whole(1, None, true, cx);

    // The INTEGER column, up then down.
    click("table-header-1", Modifiers::none(), cx);
    assert_eq!(
        table.read_with(cx, |t, _| t.sort),
        Some((1, SortDirection::Ascending))
    );
    assert!(drawn("sorted-ascending", cx) && !drawn("sorted-descending", cx));
    assert_header_whole(1, Some("sorted-ascending"), true, cx);
    assert_header_whole(0, None, false, cx);

    click("table-header-1", Modifiers::none(), cx);
    assert_eq!(
        table.read_with(cx, |t, _| t.sort),
        Some((1, SortDirection::Descending))
    );
    assert!(drawn("sorted-descending", cx) && !drawn("sorted-ascending", cx));
    assert_header_whole(1, Some("sorted-descending"), true, cx);

    // The RELATIONSHIP column, up then down.
    click("table-header-0", Modifiers::none(), cx);
    assert_eq!(
        table.read_with(cx, |t, _| t.sort),
        Some((0, SortDirection::Ascending))
    );
    assert_header_whole(0, Some("sorted-ascending"), false, cx);
    assert_header_whole(1, None, true, cx);
    click("table-header-0", Modifiers::none(), cx);
    assert_eq!(
        table.read_with(cx, |t, _| t.sort),
        Some((0, SortDirection::Descending))
    );
    assert_header_whole(0, Some("sorted-descending"), false, cx);
}

#[gpui::test]
fn a_narrowed_header_cuts_its_text_at_the_end_not_the_start(cx: &mut TestAppContext) {
    let result = result_of(
        &[
            ("relation", ColumnType::Relationship),
            ("count", ColumnType::Integer),
        ],
        vec![vec![knows(10, 1, 2), Value::Integer(1)]],
    );
    let (_harness, table, _id, cx) = show(cx, result);
    click("table-header-1", Modifiers::none(), cx);
    table.update(cx, |t, cx| {
        t.resize(0, px(48.), cx);
        t.resize(1, px(48.), cx);
    });
    cx.run_until_parked();
    use crate::ui::virtual_table::CELL_PADDING;
    for col in [0, 1] {
        let [header, title, kind] = header_selectors(col);
        let header = cx.debug_bounds(header).unwrap();
        for line in [title, kind] {
            let line = cx.debug_bounds(line).unwrap();
            // Too narrow to fit, but nothing starts before the padding.
            assert!(
                f32::from(line.left()) >= f32::from(header.left()) + CELL_PADDING - 0.5,
                "column {col}: {line:?} starts before {header:?}"
            );
        }
    }
    assert!(drawn("sorted-ascending", cx));
}

#[gpui::test]
fn resizing_keeps_the_new_width(cx: &mut TestAppContext) {
    let (_harness, table, _id, cx) = show(cx, people());
    let before = table.read_with(cx, |t, _| t.widths.to_vec());
    assert!(drawn("table-resize-0", cx));
    table.update(cx, |t, cx| t.resize(0, px(222.), cx));
    cx.run_until_parked();
    let after = table.read_with(cx, |t, _| t.widths.to_vec());
    assert_eq!(after[0], 222.);
    assert_eq!(after[1..], before[1..]);
    let header = cx.debug_bounds("table-header-0").unwrap();
    assert_eq!(header.size.width, px(222.));

    // Dragging the handle: the header follows the pointer.
    let handle = cx.debug_bounds("table-resize-0").unwrap().center();
    cx.simulate_mouse_down(handle, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(
        point(handle.x + px(40.), handle.y),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    cx.simulate_mouse_move(
        point(handle.x + px(80.), handle.y),
        Some(gpui::MouseButton::Left),
        Modifiers::none(),
    );
    cx.simulate_mouse_up(
        point(handle.x + px(80.), handle.y),
        gpui::MouseButton::Left,
        Modifiers::none(),
    );
    cx.run_until_parked();
    let dragged = table.read_with(cx, |t, _| t.widths[0]);
    assert!((dragged - 302.).abs() <= 4., "{dragged}");
    // The release did not sort.
    assert_eq!(table.read_with(cx, |t, _| t.sort), None);
}

#[gpui::test]
fn ten_thousand_rows_by_twenty_columns_build_only_the_rows_in_view(cx: &mut TestAppContext) {
    let columns: Vec<(String, ColumnType)> = (1..=20)
        .map(|i| (format!("c{i}"), ColumnType::Integer))
        .collect();
    let columns: Vec<(&str, ColumnType)> = columns
        .iter()
        .map(|(name, t)| (name.as_str(), t.clone()))
        .collect();
    let rows: Vec<Vec<Value>> = (1..=10_000_i64)
        .map(|i| (1..=20_i64).map(|c| Value::Integer(i * c)).collect())
        .collect();
    let (_harness, table, _id, cx) = show(cx, result_of(&columns, rows));
    assert_eq!(table.read_with(cx, |t, _| t.list.count()), 10_000);
    let in_view = table
        .read_with(cx, |t, _| t.list.visible_range())
        .expect("fixed rows");
    assert!(in_view.len() > 5 && in_view.len() < 40, "{in_view:?}");
    assert!(drawn("cell-0-0", cx));
    assert!(!drawn("cell-100-0", cx));
    assert!(!drawn("cell-9999-0", cx));

    table.update(cx, |t, cx| {
        t.list.scroll_to(9_990);
        cx.notify();
    });
    cx.run_until_parked();
    assert!(drawn("cell-9999-0", cx));
    assert!(!drawn("cell-0-0", cx));
}

#[gpui::test]
fn a_double_click_shows_a_long_value_whole_and_another_folds_it(cx: &mut TestAppContext) {
    let long = "word ".repeat(100);
    let result = result_of(
        &[("text", ColumnType::String), ("n", ColumnType::Integer)],
        vec![vec![Value::String(long), Value::Integer(1)]],
    );
    let (_harness, table, _id, cx) = show(cx, result);
    let cell = cx.debug_bounds("cell-0-0").unwrap().center();
    cx.simulate_click(cell, Modifiers::none());
    cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: cell,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Left,
        position: cell,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    cx.run_until_parked();
    assert!(table.read_with(cx, |t, _| t.expanded.contains(&(0, 0))));
    let tall = cx.debug_bounds("cell-0-0").unwrap();
    assert!(tall.size.height > px(ROW_HEIGHT), "{tall:?}");
    // A number has nothing more to show.
    table.update(cx, |t, cx| t.toggle_expanded(0, 0, cx));
    cx.run_until_parked();
    assert!(table.read_with(cx, |t, _| t.expanded.is_empty()));
}

#[test]
fn the_truncation_line_names_the_display_limit() {
    let mut result = result_of(
        &[("n", ColumnType::Integer)],
        (0..1000).map(|i| vec![Value::Integer(i)]).collect(),
    );
    assert_eq!(truncation_line(&result), None);
    result.truncated = true;
    result.total_rows = 52_310;
    let line = truncation_line(&result).unwrap();
    assert_eq!(
        line,
        "Show first 1,000 rows · showing the first 1,000 of 52,310. \
         Copy and export include the 1,000 rows kept, not all 52,310."
    );
    assert!(!line.to_lowercase().contains("protect"));
}

#[test]
fn exports_write_the_kept_rows_in_order_with_unix_line_ends() {
    let result = result_of(
        &[("name", ColumnType::String), ("n", ColumnType::Integer)],
        vec![
            vec![Value::String("a,b".into()), Value::Integer(1)],
            vec![Value::String("c".into()), Value::Integer(2)],
        ],
    );
    let csv = contents(ExportFormat::Csv, &result, &[1, 0]);
    assert_eq!(csv, "name,n\nc,2\n\"a,b\",1\n");
    let json = contents(ExportFormat::Json, &result, &[1, 0]);
    assert!(json.ends_with("}\n]\n") && !json.contains('\r'), "{json}");
    let back: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(back[0]["name"]["value"], "c");
    assert_eq!(back[1]["n"]["value"], 1);

    let dir = std::env::temp_dir().join(format!("relatitor-table-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("result.csv");
    let outcome = write(&path, ExportFormat::Csv, &result, &[0, 1]);
    assert_eq!(outcome.as_ref().ok(), Some(&2));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "name,n\n\"a,b\",1\nc,2\n"
    );
    let message = outcome_message(ExportFormat::Csv, &path, &outcome);
    assert_eq!(
        message.text.as_ref(),
        "Exported 2 rows as CSV to result.csv"
    );
    assert_eq!(message.icon, crate::icons::Icon::Check);

    let missing = dir.join("no-such-folder").join("result.json");
    let outcome = write(&missing, ExportFormat::Json, &result, &[0]);
    assert!(outcome.is_err());
    let message = outcome_message(ExportFormat::Json, &missing, &outcome);
    assert!(
        message
            .text
            .starts_with("Could not export JSON to result.json: "),
        "{}",
        message.text
    );
    assert_eq!(message.icon, crate::icons::Icon::Warning);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_table_actions_are_registered_with_their_relate_commands() {
    let mut registry = ActionRegistry::new();
    register_actions(&mut registry).unwrap();
    let copy = registry.get("table.copy").expect("table.copy");
    let shortcut = copy.primary_shortcut().expect("a shortcut");
    assert_eq!(shortcut.context, Some(KEY_CONTEXT));
    assert!(matches!(copy.maps_to, MapsTo::AppOnly));
    assert!(matches!(
        registry.get("table.export_csv").unwrap().maps_to,
        MapsTo::Relate("relate query --csv")
    ));
    assert!(matches!(
        registry.get("table.export_json").unwrap().maps_to,
        MapsTo::Relate("relate query --json")
    ));
}

// The Query tab, on a copy of the `basic` fixture.

#[gpui::test]
fn a_statement_returning_nodes_fills_the_table_view(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(&path), cx)
    });
    let patience = Instant::now();
    while shell.read_with(cx, |s, _| {
        s.workspace().get(id).map(|db| db.state().clone()) == Some(OpenState::Opening)
    }) {
        assert!(
            patience.elapsed() < Duration::from_secs(60),
            "the store opens"
        );
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    cx.run_until_parked();
    shell.update(cx, |s, cx| {
        let editor = s.query.get(id).unwrap().editor.clone();
        editor.update(cx, |e, cx| {
            e.set_text(
                "MATCH (p:Person) RETURN p, p.name AS name ORDER BY name LIMIT 5",
                cx,
            )
        });
        s.run_query(id, RunKind::Run, cx);
    });
    let patience = Instant::now();
    while shell.read_with(cx, |s, cx| s.query.get(id).unwrap().is_busy(cx)) {
        assert!(
            patience.elapsed() < Duration::from_secs(60),
            "the statement ends"
        );
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    let table = shell
        .read_with(cx, |s, _| {
            s.query.get(id).unwrap().views.table.table.clone()
        })
        .expect("a table for the rows");
    assert_eq!(table.read_with(cx, |t, _| t.list.count()), 5);
    shell.update(cx, |s, cx| s.show_result_view(id, ResultView::Table, cx));
    cx.run_until_parked();
    assert!(drawn("result-table", cx));
    assert!(drawn("chip-0-0", cx), "the node draws a chip");
    click("chip-0-0", Modifiers::none(), cx);
    let selected = shell.read_with(cx, |s, _| {
        s.workspace().get(id).and_then(|db| db.selection().cloned())
    });
    assert!(matches!(selected, Some(Selected::Node(_))), "{selected:?}");

    // An Explain has no rows: the table is dropped.
    shell.update(cx, |s, cx| s.run_query(id, RunKind::Explain, cx));
    let patience = Instant::now();
    while shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().runner.read(cx).is_busy()
    }) {
        assert!(
            patience.elapsed() < Duration::from_secs(60),
            "the explain ends"
        );
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.run_until_parked();
    assert!(
        shell
            .read_with(cx, |s, _| s
                .query
                .get(id)
                .unwrap()
                .views
                .table
                .table
                .clone())
            .is_none()
    );
}

/// Issue #337: a selection made elsewhere highlights the rows of its nodes,
/// without taking the focus; none of them here selects nothing.
#[gpui::test]
fn select_rows_of_highlights_the_rows_of_the_nodes(cx: &mut TestAppContext) {
    let (_harness, table, _id, cx) = show(cx, people());
    table.update(cx, |t, cx| t.select_rows_of(&["2".into(), "4".into()], cx));
    assert_eq!(
        table.read_with(cx, |t, _| t.selection().clone()),
        TableSelection::Rows {
            rows: BTreeSet::from([1, 3]),
            anchor: 1,
        }
    );
    let focused = cx.update(|window, cx| table.read(cx).focus.is_focused(window));
    assert!(!focused, "the focus stays where it was");
    assert_eq!(
        table.read_with(cx, |t, _| t.node_id_at(2)),
        Some("3".into())
    );
    table.update(cx, |t, cx| t.select_rows_of(&["99".into()], cx));
    assert_eq!(
        table.read_with(cx, |t, _| t.selection().clone()),
        TableSelection::None
    );
}

#[gpui::test]
fn export_actions_wrap_inside_the_ask_rail(cx: &mut TestAppContext) {
    let (_harness, table, _id, cx) = show(cx, people());
    for width in [267., 195., 1000.] {
        cx.simulate_resize(size(px(width), px(600.)));
        cx.run_until_parked();
        let frame = cx.debug_bounds("result-table").unwrap();
        let [copy, csv, json] = [
            "table-copy-control",
            "table-csv-control",
            "table-json-control",
        ]
        .map(|selector| cx.debug_bounds(selector).unwrap());
        for control in [copy, csv, json] {
            assert!(control.left() >= frame.left() + px(12.));
            assert!(control.right() <= frame.right() - px(12.));
            assert!(control.size.height >= px(26.));
        }
        assert!(copy.top() <= csv.top() && csv.top() <= json.top());
        if width < 300. {
            assert!(copy.bottom() < json.top());
        } else {
            assert_eq!(copy.top(), json.top());
        }
        click("table-copy-control", Modifiers::none(), cx);
        assert_eq!(
            clipboard(cx),
            Some(table.read_with(cx, |table, _| table.all_text()))
        );
    }
}
