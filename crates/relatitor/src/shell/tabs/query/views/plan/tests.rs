//! The Plan view, headless (issue #27): Explain and Profile on a copy of the
//! `basic` fixture, the notifications with their remedies, the highlighted
//! operator, and Copy to editor, which runs nothing. No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The statements carry a `LIMIT`: the Query tab opens with safe mode on, and
//! safe mode in Relate 1.6.0 refuses even to plan an unbounded read.

use gpui::{Entity, TestAppContext, VisualTestContext};
use relatitor_core::query::{QueryOutput, QueryResult, RunKind};
use relatitor_core::result::Severity;
use relatitor_core::shell::{DatabaseId, ResultSlot};

use super::super::ResultView;
use super::notifications::severity_look;
use super::*;
use crate::icons::Icon;
use crate::query_runner::RunState;
use crate::shell::tabs::query::tests::{
    basic_copy, drawn, open_query, open_shell, redraw, run, runner_state, set_statement,
    settle_runner, slot,
};
use crate::typography::MONO;

/// Two patterns with no join anchor: a cartesian product.
const CARTESIAN: &str = "MATCH (a:Person), (b:Company) RETURN a, b LIMIT 25";

/// An equality filter on a property with no index.
const MISSING_INDEX: &str = "MATCH (p:Person) WHERE p.name = 'x' RETURN p LIMIT 25";

/// The statement Relate 1.6.0 gives as the remedy for [`MISSING_INDEX`].
const CREATE_INDEX: &str = "CREATE INDEX relate_Person__name FOR (n:Person) ON (n.name)";

fn result(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> QueryResult {
    match slot(shell, id, cx) {
        ResultSlot::Ready(result) => *result,
        other => panic!("a result, not {other:?}"),
    }
}

fn explain(shell: &Entity<Shell>, id: DatabaseId, statement: &str, cx: &mut VisualTestContext) {
    set_statement(shell, id, statement, cx);
    run(shell, id, RunKind::Explain, cx);
    assert!(
        matches!(settle_runner(shell, id, cx), RunState::Finished { .. }),
        "Explain ended"
    );
}

fn highlighted(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Option<usize> {
    shell.read_with(cx, |s, _| s.query.get(id).unwrap().views.plan.highlighted)
}

fn editor_text(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> String {
    shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().editor.read(cx).text().to_owned()
    })
}

#[gpui::test]
fn explain_shows_a_cartesian_product_with_its_remedy(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    explain(&shell, id, CARTESIAN, cx);

    let result = result(&shell, id, cx);
    assert!(matches!(result.output, QueryOutput::Plan(_)));
    let note = result
        .output
        .notifications()
        .iter()
        .find(|n| n.code.ends_with("CartesianProduct"))
        .unwrap_or_else(|| panic!("no cartesian product: {:?}", result.output.notifications()))
        .clone();
    assert_eq!(note.title, "Cartesian product");
    assert!(
        note.remedy
            .as_deref()
            .is_some_and(|r| r.starts_with("Give the patterns a join anchor")),
        "{:?}",
        note.remedy
    );
    assert_eq!(note.remedy_statement(), None, "advice in words: no buttons");
    let operator = note.operator_id.expect("it names an operator");

    // The view draws the tree, the card and the warning on the operator.
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().view),
        ResultView::Plan
    );
    redraw(&shell, cx);
    assert!(drawn("plan-view", cx));
    assert!(drawn("plan-tree", cx));
    assert!(drawn("plan-notification-0", cx));
    assert!(drawn("plan-operator-0", cx));
    assert_eq!(operator, 1, "Relate 1.6.0 names the Expand");
    assert!(drawn("plan-warning-1", cx), "the operator is marked");
    assert!(!drawn("plan-warning-0", cx), "only the operator named");
    assert!(!drawn("plan-remedy-0", cx), "a remedy in words is not code");

    // A click on the notification highlights its operator; a new result
    // clears it.
    assert_eq!(highlighted(&shell, id, cx), None);
    shell.update(cx, |s, cx| s.highlight_plan_operator(id, operator, cx));
    assert_eq!(highlighted(&shell, id, cx), Some(operator));
    // An operator the plan does not have changes nothing.
    shell.update(cx, |s, cx| s.highlight_plan_operator(id, 99, cx));
    assert_eq!(highlighted(&shell, id, cx), Some(operator));
    explain(&shell, id, CARTESIAN, cx);
    assert_eq!(highlighted(&shell, id, cx), None, "a new result clears it");
}

#[gpui::test]
fn copy_to_editor_puts_the_remedy_statement_in_and_runs_nothing(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    explain(&shell, id, MISSING_INDEX, cx);
    let result = result(&shell, id, cx);
    let (at, note) = result
        .output
        .notifications()
        .iter()
        .enumerate()
        .find(|(_, n)| n.code.ends_with("MissingIndex"))
        .unwrap_or_else(|| panic!("no missing index: {:?}", result.output.notifications()));
    assert_eq!(note.remedy_statement(), Some(CREATE_INDEX));
    assert_eq!(at, 0);
    redraw(&shell, cx);
    assert!(
        drawn("plan-remedy-0", cx),
        "a statement remedy is drawn as code"
    );

    let before = slot(&shell, id, cx);
    let ran = runner_state(&shell, id, cx);
    // The editor still holds the statement explained. The remedy goes in at
    // the cursor, on a line of its own.
    assert_eq!(editor_text(&shell, id, cx), MISSING_INDEX);
    let cursor = shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().editor.read(cx).cursor()
    });
    let expected = if at_line_start(MISSING_INDEX, cursor) {
        format!(
            "{}{CREATE_INDEX}{}",
            &MISSING_INDEX[..cursor],
            &MISSING_INDEX[cursor..]
        )
    } else {
        format!(
            "{}\n{CREATE_INDEX}{}",
            &MISSING_INDEX[..cursor],
            &MISSING_INDEX[cursor..]
        )
    };
    shell.update(cx, |s, cx| s.copy_remedy_to_editor(id, CREATE_INDEX, cx));
    cx.run_until_parked();
    assert_eq!(editor_text(&shell, id, cx), expected);
    assert!(editor_text(&shell, id, cx).contains(CREATE_INDEX));

    // Copy puts it on the clipboard.
    cx.update(|_, cx| copy_remedy(CREATE_INDEX, cx));
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(CREATE_INDEX));

    // Nothing ran: the runner is as the Explain left it, nothing is running,
    // and the result is the same.
    let state = runner_state(&shell, id, cx);
    assert!(!state.is_busy(), "{state:?}");
    assert_eq!(state, ran);
    assert_eq!(slot(&shell, id, cx), before);
    assert!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().notice.is_none()),
        "no notice says it ran"
    );
}

#[gpui::test]
fn profile_shows_actual_rows_per_operator(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, "MATCH (p:Person) RETURN p LIMIT 5", cx);
    run(&shell, id, RunKind::Profile, cx);
    assert!(matches!(
        settle_runner(&shell, id, cx),
        RunState::Finished { .. }
    ));
    let result = result(&shell, id, cx);
    let plan = result.output.plan().expect("a profile has a plan");
    assert!(plan.is_profiled());
    let rows = plan.rows();
    assert!(
        rows.iter().all(|row| row.actual_rows.is_some()),
        "every operator has its rows: {rows:?}"
    );
    assert_eq!(rows[0].actual_rows, Some(5), "the root produced the rows");
    assert!(rows[0].measured_text().unwrap().starts_with("rows 5"));

    // Profile opens on the graph; the Plan view draws the measured rows.
    shell.update(cx, |s, cx| s.show_result_view(id, ResultView::Plan, cx));
    redraw(&shell, cx);
    assert!(drawn("plan-measured-0", cx));
}

#[gpui::test]
fn a_run_has_no_plan_to_show(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, "RETURN 1 AS one", cx);
    run(&shell, id, RunKind::Run, cx);
    settle_runner(&shell, id, cx);
    assert!(result(&shell, id, cx).output.plan().is_none());
    shell.update(cx, |s, cx| s.show_result_view(id, ResultView::Plan, cx));
    redraw(&shell, cx);
    assert!(!drawn("plan-view", cx));
}

#[test]
fn a_remedy_goes_on_a_line_of_its_own() {
    assert!(at_line_start("", 0));
    assert!(at_line_start("MATCH (n)\n", 10));
    assert!(!at_line_start("MATCH (n)", 9));
    assert!(at_line_start("MATCH (n)", 0));
    assert!(!at_line_start("MATCH (n)", 99), "past the end");
}

#[test]
fn every_severity_has_an_icon_and_a_word() {
    assert_eq!(severity_look(Severity::Warning), (Icon::Warning, "Warning"));
    assert_eq!(
        severity_look(Severity::Information),
        (Icon::Info, "Information")
    );
}

#[test]
fn marks_group_the_notifications_by_operator() {
    use relatitor_core::result::{Category, Notification};
    let note = |title: &str, op: Option<usize>| Notification {
        code: "Neo.ClientNotification.Statement.Test".into(),
        gql_status: "03N90".into(),
        severity: Severity::Information,
        category: Category::Performance,
        title: title.into(),
        description: String::new(),
        remedy: None,
        operator_id: op,
    };
    let notes = [
        note("a", Some(2)),
        note("b", None),
        note("c", Some(1)),
        note("d", Some(2)),
    ];
    let marks: Vec<(usize, Vec<&str>)> = marks(&notes)
        .into_iter()
        .map(|(op, notes)| (op, notes.iter().map(|n| n.title.as_str()).collect()))
        .collect();
    assert_eq!(marks, [(2, vec!["a", "d"]), (1, vec!["c"])]);
}

/// The statement of the screen review's profiled plan (capture 09 of #39): an
/// index seek on `company_name`, so the details hold the index and its pattern.
const BIRCH_WORKS: &str = "MATCH (p:Person)-[:WORKS_AT]->(c:Company) \
    WHERE c.name = 'Birch Works' RETURN p, c LIMIT 25";

/// The drawn bounds of `selector`, a name made at run time.
fn bounds_of(selector: String, cx: &mut VisualTestContext) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.debug_bounds(Box::leak(selector.into_boxed_str()))
}

/// How wide `text` is in the mono style the details are drawn in.
fn mono_width(text: &str, cx: &mut VisualTestContext) -> gpui::Pixels {
    cx.update(|window, _| {
        let font = gpui::font(MONO.face.family());
        let run = gpui::TextRun {
            len: text.len(),
            font,
            color: gpui::Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_line(text.to_owned().into(), gpui::px(MONO.size), &[run], None)
            .width
    })
}

#[gpui::test]
fn profiled_rows_keep_the_details_readable(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    // 1280 by 800 with the sidebar and the inspector open: the default.
    let (shell, cx) = open_shell(cx);
    let layout = shell.read_with(cx, |s, _| *s.layout());
    assert!(!layout.sidebar.collapsed && !layout.inspector.collapsed);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, BIRCH_WORKS, cx);
    run(&shell, id, RunKind::Profile, cx);
    assert!(matches!(
        settle_runner(&shell, id, cx),
        RunState::Finished { .. }
    ));
    let result = result(&shell, id, cx);
    let plan = result.output.plan().expect("a profile has a plan");
    assert!(plan.is_profiled());
    let rows = plan.rows();
    assert!(
        rows.iter()
            .any(|row| row.details.contains("company_name") || row.details.contains("INDEX")),
        "the plan seeks the index: {rows:?}"
    );
    shell.update(cx, |s, cx| s.show_result_view(id, ResultView::Plan, cx));
    redraw(&shell, cx);

    let tree = cx.debug_bounds("plan-tree").expect("the tree is drawn");
    let mut measured_rows = 0;
    for row in &rows {
        let n = row.operator_id;
        let details = bounds_of(format!("plan-details-{n}"), cx)
            .unwrap_or_else(|| panic!("operator {n} has its details drawn"));
        let text = mono_width(&row.details, cx);
        // The details get the width of the row, not what the figures leave,
        // and wrap rather than being cut: as many lines as their text needs.
        assert!(
            details.size.width >= tree.size.width * 0.5,
            "operator {n} ({}): details {:?} wide in a tree {:?} wide",
            row.name,
            details.size.width,
            tree.size.width
        );
        assert!(
            details.right() <= tree.right(),
            "operator {n}: inside the tree"
        );
        let line = gpui::px(MONO.line_height_px());
        let lines = (details.size.height / line).round();
        assert!(
            details.size.width * lines + gpui::px(0.5) >= text,
            "operator {n} ({}): {lines} line(s) of {:?} hold less than the text, {text:?}",
            row.name,
            details.size.width
        );
        if row.details.contains("INDEX") {
            assert!(row.details.contains("c:Company(name)"), "{}", row.details);
        }

        // The figures are on a line of their own under the details, and inside
        // the tree. Operators fused into their parent measured nothing.
        if row.measured_text().is_some() {
            let measured = bounds_of(format!("plan-measured-{n}"), cx)
                .unwrap_or_else(|| panic!("operator {n} has its measured figures drawn"));
            assert!(
                measured.top() >= details.bottom(),
                "operator {n}: figures {measured:?} under the details {details:?}"
            );
            assert!(
                measured.right() <= tree.right(),
                "operator {n}: figures {measured:?} inside the tree {tree:?}"
            );
            measured_rows += 1;
        }
        if row.estimate_text().is_some() {
            let estimate = bounds_of(format!("plan-estimate-{n}"), cx)
                .unwrap_or_else(|| panic!("operator {n} has its estimate drawn"));
            assert!(
                estimate.top() >= details.bottom(),
                "operator {n}: est. under"
            );
            assert!(estimate.right() <= tree.right());
        }
    }
    assert!(
        measured_rows >= 2,
        "the root and the seek measured their rows"
    );
}

#[gpui::test]
fn an_operator_with_no_figures_is_one_line(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    explain(&shell, id, BIRCH_WORKS, cx);
    let result = result(&shell, id, cx);
    let plan = result.output.plan().expect("an explain has a plan");
    redraw(&shell, cx);
    for row in plan.rows() {
        let n = row.operator_id;
        let drawn_row = bounds_of(format!("plan-operator-{n}"), cx).expect("the row is drawn");
        assert!(
            bounds_of(format!("plan-measured-{n}"), cx).is_none(),
            "nothing measured in an Explain"
        );
        if row.estimate_text().is_none() {
            assert!(
                drawn_row.size.height <= gpui::px(28.5),
                "operator {n}: one line, {:?} high",
                drawn_row.size.height
            );
        } else {
            let estimate = bounds_of(format!("plan-estimate-{n}"), cx).expect("est. is drawn");
            let details = bounds_of(format!("plan-details-{n}"), cx).expect("details drawn");
            assert!(estimate.top() >= details.bottom(), "est. under the details");
        }
    }
}
