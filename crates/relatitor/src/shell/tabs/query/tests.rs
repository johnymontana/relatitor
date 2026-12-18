//! The Query tab, headless (issue #23): Run, Explain, Stop, the guardrail
//! pills, the Params rows and the notices. No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The tests that open a store copy `basic.rl` from `fixtures/out` into a
//! temporary folder first. CI builds the fixtures and sets
//! `RELATITOR_REQUIRE_FIXTURES=1`; elsewhere a missing fixture skips the test
//! with a message.

mod last_result;
mod params;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use gpui::{Bounds, Entity, Focusable, Pixels, TestAppContext, VisualTestContext, px, size};
use relatitor_core::query::{
    QueryFailure, QueryGuardrails, QueryOutput, QueryRequest, QueryResult, ResultSummary, RowLimit,
    RunKind, row_limit_label,
};
use relatitor_core::result::{QueryKind, ResultSet, Timings, Value};
use relatitor_core::session::{Params, SessionError};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, ResultSlot, ShellLayout,
};

use super::status_line::{EmptyReason, Status, status_text};
use super::*;
use crate::icons::Icon;
use crate::query_runner::{POLL_INTERVAL, RunState};
use crate::shell::{SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

/// A statement that runs until it is stopped. The same as the core's tests.
pub(super) const ENDLESS: &str =
    "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

/// How long a test waits in real time before it gives up.
pub(super) const PATIENCE: Duration = Duration::from_secs(60);

pub(super) fn open_shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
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
    cx.run_until_parked();
    (shell, cx)
}

/// A temporary folder, removed when dropped. (The app crate has no
/// `tempfile`.)
pub(in crate::shell::tabs) struct TempFolder(PathBuf);

impl TempFolder {
    pub(super) fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("relatitor-query-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of the `basic.rl` fixture in a temporary folder, or None, with a
/// message, when the fixtures are not built.
pub(in crate::shell::tabs) fn basic_copy() -> Option<(TempFolder, PathBuf)> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join("basic.rl");
    if !fixture.exists() {
        let reason = "fixture `basic.rl` has not been built; run scripts/build-fixtures.sh";
        if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
            panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
        }
        eprintln!("SKIPPED: {reason}");
        return None;
    }
    let dir = TempFolder::new();
    let path = dir.path().join("basic.rl");
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    Some((dir, path))
}

/// Opens `path` and shows its Query tab, so its QueryTab is made.
pub(in crate::shell::tabs) fn open_query(
    shell: &Entity<Shell>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    let started = Instant::now();
    loop {
        cx.run_until_parked();
        let state = shell.read_with(cx, |s, _| {
            s.workspace().get(id).map(|db| db.state().clone())
        });
        if state != Some(OpenState::Opening) {
            assert_eq!(state, Some(OpenState::Open));
            break;
        }
        assert!(started.elapsed() < PATIENCE, "the store did not open");
        std::thread::sleep(Duration::from_millis(10));
    }
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    cx.run_until_parked();
    assert!(
        shell.read_with(cx, |s, _| s.query.get(id).is_some()),
        "showing Query makes the tab"
    );
    id
}

pub(super) fn runner_state(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> RunState {
    shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().runner.read(cx).state().clone()
    })
}

pub(super) fn reopen_busy(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> bool {
    shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().reopen.read(cx).is_busy()
    })
}

pub(super) fn notice(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<QueryNotice> {
    shell.read_with(cx, |s, cx| {
        let tab = s.query.get(id).unwrap();
        tab.notice
            .clone()
            .or_else(|| messages::diagnostic(s.workspace().get(id).unwrap(), tab, cx))
    })
}

pub(super) fn notice_text(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> String {
    notice(shell, id, cx).map(|n| n.text).unwrap_or_default()
}

pub(super) fn slot(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> ResultSlot {
    shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone())
}

pub(super) fn set_statement(
    shell: &Entity<Shell>,
    id: DatabaseId,
    text: &str,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        let editor = s.query.get(id).unwrap().editor.clone();
        editor.update(cx, |e, cx| e.set_text(text, cx));
    });
    cx.run_until_parked();
}

pub(super) fn run(
    shell: &Entity<Shell>,
    id: DatabaseId,
    kind: RunKind,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| s.run_query(id, kind, cx));
    cx.run_until_parked();
}

/// Advances the test clock and real time until `until` holds.
pub(in crate::shell::tabs) fn settle(
    cx: &mut VisualTestContext,
    mut until: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if until(cx) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(in crate::shell::tabs) fn settle_runner(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> RunState {
    settle(cx, |cx| !runner_state(shell, id, cx).is_busy());
    runner_state(shell, id, cx)
}

/// Puts the focus in database `id`'s editor, inside the Query tab.
pub(super) fn focus_editor(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    redraw(shell, cx);
    let editor = shell.read_with(cx, |s, _| s.query.get(id).unwrap().editor.clone());
    cx.update(|window, cx| {
        let handle = editor.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
}

/// Where the element with debug selector `selector` was drawn, if it was.
pub(super) fn bounds(selector: &str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    // The test context takes a selector that lives for the whole test run.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

pub(super) fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

pub(super) fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

#[gpui::test]
fn showing_query_makes_its_tab_with_the_toolbar_and_pills(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    redraw(&shell, cx);
    for selector in [
        "query-tab",
        "query-toolbar",
        "query-run",
        "query-explain",
        "query-profile",
        "query-params",
        "guardrail-timeout",
        "guardrail-safe-mode",
        "guardrail-row-limit",
        "query-namespace",
        "query-editor",
        "query-status",
    ] {
        assert!(drawn(selector, cx), "{selector} is drawn");
    }
    let g = shell.read_with(cx, |s, _| s.query_guardrails(id)).unwrap();
    assert_eq!(g.timeout, Duration::from_secs(30));
    assert_eq!(g.row_limit, RowLimit::First(1000));

    // Closing the database drops its Query tab.
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.query.get(id).is_none()));
}

#[gpui::test]
fn query_wrap_expansion_button_and_shortcut_agree_per_database(cx: &mut TestAppContext) {
    use crate::shell::{keys, tests::press};

    let (Some((_first, a)), Some((_second, b))) = (basic_copy(), basic_copy()) else {
        return;
    };
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        cx.simulate_accessibility_activation();
        let first = open_query(&shell, &a, cx);
        focus_editor(&shell, first, cx);
        let height = |cx: &mut VisualTestContext| bounds("query-editor", cx).unwrap().size.height;
        let click = |selector: &str, cx: &mut VisualTestContext| {
            let at = bounds(selector, cx).unwrap().center();
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        let editor = shell.read_with(cx, |s, _| s.query.get(first).unwrap().editor.clone());
        let wraps = editor.read_with(cx, |e, _| e.wraps());
        let root = shell.read_with(cx, |s, _| s.focus_handle.clone());
        cx.update(|w, cx| w.focus(&root, cx));
        let wrap = keys("cmd-shift-l", "ctrl-shift-l");
        press(wrap, cx);
        assert_ne!(wraps, editor.read_with(cx, |e, _| e.wraps()));
        press(wrap, cx);
        assert_eq!(wraps, editor.read_with(cx, |e, _| e.wraps()));

        let compact = height(cx);
        let shortcut = keys("cmd-shift-e", "ctrl-shift-e");
        press(shortcut, cx);
        let expanded = height(cx);
        assert!(expanded > compact);
        assert!(cx.update(|w, _| {
            w.debug_a11y_tree_json()
                .unwrap()
                .contains("Collapse editor")
        }));

        click("query-params", cx);
        let params = bounds("query-params-panel", cx).unwrap();
        let results = bounds("query-result-row", cx).unwrap();
        assert!(bounds("query-editor", cx).unwrap().bottom() <= params.top());
        assert!(params.bottom() <= results.top());
        assert!(results.bottom() < bounds("query-status", cx).unwrap().top());

        let second = open_query(&shell, &b, cx);
        focus_editor(&shell, second, cx);
        assert_eq!(height(cx), compact);
        click("query-expand", cx);
        assert_eq!(height(cx), expanded);
        press(shortcut, cx);
        assert_eq!(height(cx), compact);

        shell.update(cx, |s, cx| s.activate_database(first, cx));
        redraw(&shell, cx);
        assert_eq!(height(cx), expanded);
        click("query-expand", cx);
        assert_eq!(height(cx), compact);
        assert!(cx.update(|w, _| w.debug_a11y_tree_json().unwrap().contains("Expand editor")));
    }
}

#[gpui::test]
fn run_then_stop_shows_stopping_then_stopped(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, ENDLESS, cx);
    run(&shell, id, RunKind::Run, cx);
    assert!(matches!(
        runner_state(&shell, id, cx),
        RunState::Running { .. }
    ));
    redraw(&shell, cx);
    assert!(drawn("query-stop", cx));
    assert!(!drawn("query-run", cx));

    focus_editor(&shell, id, cx);
    cx.dispatch_action(StopStatement);
    cx.run_until_parked();
    let state = runner_state(&shell, id, cx);
    assert!(
        matches!(state, RunState::Stopping { .. } | RunState::Cancelled),
        "{state:?}"
    );
    if matches!(state, RunState::Stopping { .. }) {
        redraw(&shell, cx);
        assert!(
            drawn("query-stopping", cx),
            "Stopping until the engine returns"
        );
    }
    assert_eq!(settle_runner(&shell, id, cx), RunState::Cancelled);
    shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        assert_eq!(db.query_failure().unwrap().error, SessionError::Cancelled);
    });
    assert_eq!(notice_text(&shell, id, cx), "Stopped.");
    redraw(&shell, cx);
    assert!(drawn("query-run", cx));
}

#[gpui::test]
fn a_second_run_while_one_runs_is_refused(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, ENDLESS, cx);
    run(&shell, id, RunKind::Run, cx);
    let RunState::Running { started } = runner_state(&shell, id, cx) else {
        panic!("running");
    };
    set_statement(&shell, id, "RETURN 1 AS one", cx);
    run(&shell, id, RunKind::Run, cx);
    assert_eq!(
        runner_state(&shell, id, cx),
        RunState::Running { started },
        "the first keeps running"
    );
    assert_eq!(notice(&shell, id, cx), Some(messages::busy_notice()));
    run(&shell, id, RunKind::Profile, cx);
    assert_eq!(runner_state(&shell, id, cx), RunState::Running { started });

    shell.update(cx, |s, cx| s.stop_query(id, cx));
    assert_eq!(settle_runner(&shell, id, cx), RunState::Cancelled);
}

#[gpui::test]
fn safe_mode_changes_only_when_idle_and_says_the_snapshot_was_refreshed(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    let safe_mode = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            s.workspace()
                .get(id)
                .unwrap()
                .session()
                .unwrap()
                .safe_mode()
        })
    };
    assert!(safe_mode(&shell, cx));

    // Safe mode refuses an unbounded MATCH, with the typed reason.
    set_statement(&shell, id, "MATCH (n) RETURN n", cx);
    run(&shell, id, RunKind::Run, cx);
    settle_runner(&shell, id, cx);
    assert_eq!(
        notice_text(&shell, id, cx),
        "Safe mode refused this statement: add a LIMIT, or turn safe mode off."
    );

    // Refused while a statement runs.
    set_statement(&shell, id, ENDLESS, cx);
    run(&shell, id, RunKind::Run, cx);
    shell.update(cx, |s, cx| s.set_query_safe_mode(id, false, cx));
    cx.run_until_parked();
    assert_eq!(
        notice(&shell, id, cx),
        Some(messages::safe_mode_busy_notice())
    );
    assert!(!reopen_busy(&shell, id, cx));
    assert!(safe_mode(&shell, cx), "unchanged");
    shell.update(cx, |s, cx| s.stop_query(id, cx));
    settle_runner(&shell, id, cx);

    // Idle: the store opens again and the snapshot is refreshed.
    let before = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .unwrap()
            .session()
            .unwrap()
            .snapshot_time()
    });
    std::thread::sleep(Duration::from_millis(20));
    shell.update(cx, |s, cx| s.set_query_safe_mode(id, false, cx));
    settle(cx, |cx| !reopen_busy(&shell, id, cx));
    assert!(!safe_mode(&shell, cx));
    assert_eq!(
        notice(&shell, id, cx),
        Some(messages::refreshed_notice(false))
    );
    assert!(notice_text(&shell, id, cx).contains("snapshot refreshed"));
    let after = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .unwrap()
            .session()
            .unwrap()
            .snapshot_time()
    });
    assert!(after > before);

    // Now it runs, trimmed to the row limit, with the timeout still on.
    shell.update(cx, |s, cx| {
        s.set_query_row_limit(id, RowLimit::First(10), cx)
    });
    set_statement(&shell, id, "MATCH (n) RETURN n", cx);
    run(&shell, id, RunKind::Run, cx);
    assert!(matches!(
        settle_runner(&shell, id, cx),
        RunState::Finished { .. }
    ));
    let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
        panic!("a result");
    };
    assert_eq!(
        result.request.options.timeout,
        Some(Duration::from_secs(30))
    );
    assert_eq!(result.request.options.safe_mode, None);
    let rows = result.output.rows().unwrap();
    assert_eq!(rows.rows.len(), 10);
    assert!(rows.truncated);
    assert_eq!(rows.total_rows, 50);
    redraw(&shell, cx);
    assert!(drawn("query-truncation", cx));
    let summary = shell.read_with(cx, |s, _| s.query.get(id).unwrap().summary);
    assert_eq!(
        relatitor_core::query::truncation_note(&summary.unwrap()).as_deref(),
        Some("showing the first 10 of 50")
    );
}

#[gpui::test]
fn a_write_is_refused_read_only_and_a_timeout_reports_itself(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, "CREATE (n)", cx);
    run(&shell, id, RunKind::Run, cx);
    settle_runner(&shell, id, cx);
    assert_eq!(
        notice_text(&shell, id, cx),
        "Query is read-only. Changes must be staged in edit mode."
    );

    shell.update(cx, |s, cx| {
        s.set_query_timeout(id, Duration::from_millis(50), cx)
    });
    set_statement(&shell, id, ENDLESS, cx);
    run(&shell, id, RunKind::Run, cx);
    let state = settle_runner(&shell, id, cx);
    assert_eq!(
        state,
        RunState::TimedOut {
            limit: Duration::from_millis(50)
        }
    );
    assert_eq!(
        notice_text(&shell, id, cx),
        "Stopped after 50 ms: the statement timeout. Change its length in the timeout pill."
    );
}

#[gpui::test]
fn explain_shows_the_plan_view(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, "MATCH (p:Person) RETURN p LIMIT 5", cx);
    // The action is handled on the Query tab, so it acts while the focus is
    // inside it, as it is in the editor.
    focus_editor(&shell, id, cx);
    cx.dispatch_action(ExplainStatement);
    cx.run_until_parked();
    assert_ne!(
        runner_state(&shell, id, cx),
        RunState::Idle,
        "the action ran"
    );
    settle_runner(&shell, id, cx);
    let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
        panic!("a plan");
    };
    assert!(matches!(result.output, QueryOutput::Plan(_)));
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().view),
        ResultView::Plan
    );

    run(&shell, id, RunKind::Profile, cx);
    settle_runner(&shell, id, cx);
    let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
        panic!("rows");
    };
    assert_eq!(result.request.kind, RunKind::Profile);
    assert!(result.output.plan().is_some_and(|p| p.is_profiled()));
    assert_eq!(result.output.rows().unwrap().rows.len(), 5);
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().view),
        ResultView::Graph
    );
}

#[gpui::test]
fn loading_from_ask_retires_a_failure_without_running_the_new_statement(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    let invalid = "MATCH (p:Person) RETURNN p LIMIT 3";
    set_statement(&shell, id, invalid, cx);
    run(&shell, id, RunKind::Run, cx);
    settle_runner(&shell, id, cx);
    assert!(shell.read_with(cx, |s, _| {
        s.workspace().get(id).unwrap().query_failure().is_some()
    }));
    assert!(shell.read_with(cx, |s, cx| {
        s.query
            .get(id)
            .unwrap()
            .editor
            .read(cx)
            .syntax_error()
            .is_some()
    }));
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
    cx.run_until_parked();

    let checked = "MATCH (p:Person) RETURN count(p) AS people LIMIT 1";
    let selected = relatitor_core::shell::Selected::Node("0".into());
    shell.update(cx, |s, cx| {
        s.route.select(Some(selected.clone()));
        s.open_in_query(id, checked.into(), Params::new(), cx);
        assert_eq!(s.workspace().get(id).unwrap().selection(), Some(&selected));
    });
    cx.run_until_parked();
    assert_eq!(slot(&shell, id, cx), ResultSlot::Empty);
    shell.read_with(cx, |s, cx| {
        assert_eq!(s.route().tab(), DatabaseTab::Query);
        let tab = s.query.get(id).unwrap();
        assert_eq!(tab.editor.read(cx).text(), checked);
        assert!(tab.editor.read(cx).syntax_error().is_none());
        assert!(tab.notice.is_none());
        assert!(s.workspace().get(id).unwrap().query_failure().is_none());
        assert!(s.last_query_request(id).is_none(), "no stale pin status");
        assert!(!tab.runner.read(cx).is_busy());
        assert_eq!(tab.history.entries.len(), 1);
        assert_eq!(tab.history.entries[0].statement, invalid);
    });
}

#[gpui::test]
fn open_in_query_fills_the_editor_and_runs_nothing(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
    cx.run_until_parked();

    let params = Params::from([("n".to_owned(), Value::Integer(3))]);
    shell.update(cx, |s, cx| {
        s.open_in_query(id, "RETURN $n AS n, $m AS m".into(), params, cx)
    });
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Query
    );
    let (text, rows, open) = shell.read_with(cx, |s, cx| {
        let tab = s.query.get(id).unwrap();
        (
            tab.editor.read(cx).text().to_owned(),
            tab.params.to_rows(cx),
            tab.params.is_open(),
        )
    });
    assert_eq!(text, "RETURN $n AS n, $m AS m");
    assert!(open);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "n");
    assert_eq!(rows[0].kind, query::ParamKind::Integer);
    assert_eq!(rows[0].text, "3");
    assert_eq!(rows[1].name, "m");
    assert_eq!(runner_state(&shell, id, cx), RunState::Idle);
    assert_eq!(slot(&shell, id, cx), ResultSlot::Empty);
}

#[gpui::test]
fn the_timeout_field_refuses_empty_and_keeps_the_old_timeout(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.toggle_query_popover(id, ToolbarPopover::Timeout, cx)
    });
    for text in ["", "0", "soon"] {
        shell.update(cx, |s, cx| s.apply_query_timeout_text(id, text, cx));
        let (g, error) = shell.read_with(cx, |s, _| {
            let tab = s.query.get(id).unwrap();
            (tab.guardrails, tab.guardrail_error.clone())
        });
        assert_eq!(g.timeout, Duration::from_secs(30), "{text:?}");
        assert!(error.is_some(), "{text:?} is refused");
    }
    redraw(&shell, cx);
    assert!(drawn("guardrail-error", cx));
    shell.update(cx, |s, cx| s.apply_query_timeout_text(id, "45", cx));
    let g = shell.read_with(cx, |s, _| s.query_guardrails(id)).unwrap();
    assert_eq!(g.timeout, Duration::from_secs(45));

    // The row limit field refuses zero too, and keeps a display limit.
    shell.update(cx, |s, cx| s.apply_query_row_limit_text(id, "0", cx));
    assert_eq!(
        shell
            .read_with(cx, |s, _| s.query_guardrails(id))
            .unwrap()
            .row_limit,
        RowLimit::First(1000)
    );
    shell.update(cx, |s, cx| s.apply_query_row_limit_text(id, "5,000", cx));
    assert_eq!(
        shell
            .read_with(cx, |s, _| s.query_guardrails(id))
            .unwrap()
            .row_limit,
        RowLimit::First(5000)
    );
}

/// Issue #274: the row limit popover offers All rows with its line about
/// memory; choosing it sets the pill to `Show all rows`, and a result is kept
/// whole, so the table says nothing about it being cut. The timeout stays.
#[gpui::test]
fn choosing_all_rows_sets_the_pill_and_runs_without_a_limit(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);

    // A small first-N limit cuts the statement first, as the counterpart.
    const STATEMENT: &str = "UNWIND range(1, 25) AS i RETURN i";
    shell.update(cx, |s, cx| {
        s.set_query_row_limit(id, RowLimit::First(10), cx)
    });
    set_statement(&shell, id, STATEMENT, cx);
    run(&shell, id, RunKind::Run, cx);
    assert!(matches!(
        settle_runner(&shell, id, cx),
        RunState::Finished { .. }
    ));
    let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
        panic!("a result");
    };
    let rows = result.output.rows().unwrap();
    assert_eq!(rows.rows.len(), 10);
    assert!(rows.truncated);
    redraw(&shell, cx);
    assert!(drawn("query-truncation", cx));
    assert!(drawn("table-truncation-note", cx));

    // The popover offers All rows and says what bounds memory then.
    shell.update(cx, |s, cx| {
        s.toggle_query_popover(id, ToolbarPopover::RowLimit, cx)
    });
    redraw(&shell, cx);
    assert!(drawn("row-limit-all", cx));
    assert!(drawn("row-limit-all-note", cx));

    shell.update(cx, |s, cx| s.set_query_row_limit(id, RowLimit::All, cx));
    let g = shell.read_with(cx, |s, _| s.query_guardrails(id)).unwrap();
    assert_eq!(g.row_limit, RowLimit::All);
    assert_eq!(g.timeout, Duration::from_secs(30));
    // The pill draws `row_limit_label` of the tab's limit.
    assert_eq!(row_limit_label(g.row_limit), "Show all rows");
    redraw(&shell, cx);
    assert!(drawn("guardrail-row-limit", cx));
    assert!(!drawn("row-limit-all", cx), "choosing closes the popover");

    run(&shell, id, RunKind::Run, cx);
    assert!(matches!(
        settle_runner(&shell, id, cx),
        RunState::Finished { .. }
    ));
    let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
        panic!("a result");
    };
    assert_eq!(result.request.options.row_limit, None);
    assert_eq!(
        result.request.options.timeout,
        Some(Duration::from_secs(30))
    );
    let rows = result.output.rows().unwrap();
    assert_eq!(rows.rows.len(), 25);
    assert_eq!(rows.total_rows, 25);
    assert!(!rows.truncated);
    redraw(&shell, cx);
    assert!(!drawn("query-truncation", cx), "the result is not cut");
    assert!(!drawn("table-truncation-note", cx), "the table is not cut");
}

pub(super) fn request(kind: RunKind) -> QueryRequest {
    QueryRequest {
        statement: "MATCH (n) RETURN n".into(),
        params: Params::new(),
        kind,
        options: QueryGuardrails::default().run_options(),
    }
}

pub(super) fn rows(n: usize, total: u64) -> ResultSet {
    ResultSet {
        columns: Vec::new(),
        rows: vec![vec![Value::Integer(1)]; n],
        truncated: total > n as u64,
        kept_rows: n as u64,
        total_rows: total,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

/// With no result, the status line says nothing has run, unless the last
/// result was moved into a pinned tab: then it says so (issue #39).
#[test]
fn the_status_line_after_a_pin_does_not_say_nothing_ran() {
    let now = SystemTime::now();
    let empty = status_text(
        &Status::of(
            &RunState::Idle,
            None,
            &ResultSlot::Empty,
            None,
            EmptyReason::Initial,
        ),
        None,
        Some(now),
        now,
    );
    assert_eq!(empty.text, EmptyReason::Initial.text());
    assert_eq!(EmptyReason::Initial.text(), "Nothing has run yet.");
    assert!(EmptyReason::Pinned.text().contains("pinned"));
}

/// While the first statement runs, the result area says so and names Stop,
/// instead of asking for a statement to be run (issue #39).
#[test]
fn the_result_area_says_a_statement_is_running() {
    assert_eq!(super::result_area::RUNNING_TITLE, "Running the statement");
    assert!(super::result_area::running_hint().contains("Stop"));
    assert!(!super::result_area::running_hint().contains("Run with"));
}

#[test]
fn the_status_line_says_what_came_back() {
    let now = SystemTime::now();
    let running = status_text(
        &Status::of(
            &RunState::Running {
                started: Instant::now(),
            },
            Some(Duration::from_millis(1500)),
            &ResultSlot::Empty,
            None,
            EmptyReason::Initial,
        ),
        None,
        Some(now),
        now,
    );
    assert_eq!(running.text, "Running · 1.5 s");
    assert_eq!(running.icon, Icon::Clock);

    let stopping = status_text(
        &Status::of(
            &RunState::Stopping {
                started: Instant::now(),
            },
            Some(Duration::from_millis(40)),
            &ResultSlot::Empty,
            None,
            EmptyReason::Initial,
        ),
        None,
        Some(now),
        now,
    );
    assert_eq!(stopping.text, "Stopping… · 40 ms");

    let set = rows(1000, 52_310);
    let summary = ResultSummary::of(&set);
    let loaded = now - Duration::from_secs(300);
    let ready = ResultSlot::Ready(Box::new(QueryResult {
        request: request(RunKind::Run),
        output: QueryOutput::Rows(set),
        took: Duration::from_millis(41),
        snapshot_at: loaded,
    }));
    let finished = RunState::Finished {
        took: Duration::from_millis(41),
    };
    let text = status_text(
        &Status::of(&finished, None, &ready, None, EmptyReason::Initial),
        Some(&summary),
        Some(loaded),
        now,
    );
    assert_eq!(text.text, "1,000 rows · 0 nodes · 0 relationships · 41 ms");
    assert_eq!(
        text.note.as_deref(),
        Some("showing the first 1,000 of 52,310")
    );
    assert_eq!(text.snapshot, None, "the snapshot open now");

    let refreshed = status_text(
        &Status::of(&finished, None, &ready, None, EmptyReason::Initial),
        Some(&summary),
        Some(now),
        now,
    );
    assert_eq!(
        refreshed.snapshot.as_deref(),
        Some("from an earlier snapshot, loaded 5 min 0 s ago")
    );

    let failed = QueryFailure {
        request: request(RunKind::Explain),
        error: SessionError::Cancelled,
        took: Duration::from_millis(12),
    };
    let text = status_text(
        &Status::of(
            &RunState::Cancelled,
            None,
            &ready,
            Some(&failed),
            EmptyReason::Initial,
        ),
        None,
        Some(now),
        now,
    );
    assert_eq!(text.text, "Explain did not complete · 12 ms");
    for text in [running.text, stopping.text, refreshed.text] {
        let lower = text.to_lowercase();
        assert!(
            !lower.contains("protect") && !lower.contains("memory"),
            "{text}"
        );
    }
}

#[test]
fn every_notice_carries_an_icon_and_words() {
    let errors = [
        SessionError::Rejected {
            reason: relatitor_core::session::Rejection::ReadOnly,
            code: None,
            message: "x".into(),
            span: None,
        },
        SessionError::Rejected {
            reason: relatitor_core::session::Rejection::SafeMode,
            code: None,
            message: "SafeModeViolation: x".into(),
            span: None,
        },
        SessionError::TimedOut {
            limit: Duration::from_secs(30),
        },
        SessionError::Cancelled,
        SessionError::Closed,
        SessionError::Engine {
            message: "boom".into(),
        },
    ];
    let mut notices: Vec<QueryNotice> = errors.iter().map(messages::notice_for_error).collect();
    notices.extend([
        messages::busy_notice(),
        messages::safe_mode_busy_notice(),
        messages::refreshed_notice(true),
        messages::refreshed_notice(false),
        messages::empty_statement_notice(),
        messages::safe_mode_failed_notice(&SessionError::Unsupported {
            message: "memory".into(),
        }),
    ]);
    for notice in notices {
        assert!(!notice.text.is_empty(), "{notice:?}");
    }
    assert_eq!(
        messages::notice_for_error(&errors[2]).text,
        "Stopped after 30 s: the statement timeout. Change its length in the timeout pill."
    );
    // The safe-mode notice keeps the engine's words only as the detail.
    assert_eq!(
        messages::notice_for_error(&errors[1]).detail.as_deref(),
        Some("SafeModeViolation: x")
    );
}

/// Issue #218: Relate 1.6.0 will not plan a read with no `LIMIT` under safe
/// mode, so a refused Explain says that planning needs a `LIMIT`. Run and
/// Profile keep the words they had. Built from the typed rejection, never
/// from the engine's message (ADR-0045).
#[test]
fn explain_under_safe_mode_says_explain_needs_a_limit() {
    let refused = SessionError::Rejected {
        reason: relatitor_core::session::Rejection::SafeMode,
        code: None,
        message: "SafeModeViolation: x".into(),
        span: None,
    };

    let explain = messages::notice_for_failure(&refused, RunKind::Explain);
    assert_eq!(explain.text, messages::EXPLAIN_SAFE_MODE_TEXT);
    assert_eq!(
        explain.text,
        "Safe mode will not plan a read without a LIMIT: add a LIMIT, or turn safe mode off."
    );
    assert_eq!(explain.icon, Icon::Shield);
    assert_eq!(explain.tone, ui::pill::PillTone::Warning);
    assert_eq!(explain.detail.as_deref(), Some("SafeModeViolation: x"));

    for kind in [RunKind::Run, RunKind::Profile] {
        let notice = messages::notice_for_failure(&refused, kind);
        assert_eq!(notice, messages::notice_for_error(&refused), "{kind:?}");
        assert_eq!(
            notice.text,
            "Safe mode refused this statement: add a LIMIT, or turn safe mode off."
        );
        assert_eq!(notice.detail.as_deref(), Some("SafeModeViolation: x"));
    }

    // Any other failure of an Explain reads as it did.
    let read_only = SessionError::Rejected {
        reason: relatitor_core::session::Rejection::ReadOnly,
        code: None,
        message: "x".into(),
        span: None,
    };
    assert_eq!(
        messages::notice_for_failure(&read_only, RunKind::Explain),
        messages::notice_for_error(&read_only)
    );
}

#[test]
fn the_default_view_follows_the_result() {
    let explained = QueryResult {
        request: request(RunKind::Explain),
        output: QueryOutput::Rows(rows(0, 0)),
        took: Duration::ZERO,
        snapshot_at: SystemTime::now(),
    };
    // The output determines presentation even when the run kind disagrees.
    assert_eq!(
        completion::Presentation::of(&explained.output, None).view,
        ResultView::Table
    );
    let table = QueryResult {
        request: request(RunKind::Run),
        ..explained.clone()
    };
    assert_eq!(
        completion::Presentation::of(&table.output, None).view,
        ResultView::Table
    );
    assert_eq!(
        ResultView::ALL.map(ResultView::title),
        ["Graph", "Table", "Plan", "Raw"]
    );
}

#[gpui::test]
fn query_reports_a_single_position_and_copies_the_complete_error(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    for statement in [
        "MATCH (b:Book) RETURNN b LIMIT 3".to_owned(),
        format!(
            "MATCH (b:`é漢🙂{}`) RETURNN b LIMIT 3",
            "longName".repeat(20)
        ),
    ] {
        set_statement(&shell, id, &statement, cx);
        run(&shell, id, RunKind::Run, cx);
        settle_runner(&shell, id, cx);
        let error = shell.read_with(cx, |s, cx| {
            s.query
                .get(id)
                .unwrap()
                .editor
                .read(cx)
                .syntax_error()
                .cloned()
                .expect("inline syntax error")
        });
        let offset = statement.find("RETURNN").unwrap();
        assert_eq!(error.position.offset, offset);
        assert_eq!(
            error.position.column,
            statement[..offset].chars().count() + 1
        );
        assert!(error.message.contains('^'));
        assert!(!drawn("query-notice", cx), "no duplicate caret");
        let copy = bounds("query-copy-error", cx).unwrap();
        cx.simulate_click(copy.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
        assert_eq!(copied.as_deref(), Some(error.message.as_str()));
    }

    set_statement(&shell, id, "RETURN missing LIMIT 1", cx);
    run(&shell, id, RunKind::Run, cx);
    settle_runner(&shell, id, cx);
    assert!(
        drawn("query-notice", cx),
        "an unpositioned error still has a message"
    );
}

/// Issue #268: a statement longer than the editor is wide, loaded by
/// `open_in_query` (the history, a finding, a saved query, a start word),
/// shows from its first character, with 'MATCH' at the left edge.
#[gpui::test]
fn a_long_statement_opened_in_query_shows_its_start(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);

    let statement = format!(
        "MATCH (p:Person)-[:KNOWS]->(q:Person) WHERE p.name <> q.name RETURN {}p.name AS last",
        "p.name, q.name, ".repeat(22)
    );
    assert!(statement.len() >= 400, "{}", statement.len());
    shell.update(cx, |s, cx| {
        s.open_in_query(id, statement.clone(), Params::new(), cx)
    });
    cx.run_until_parked();
    let (text, cursor, scroll_x, area) = shell.read_with(cx, |s, cx| {
        let editor = s.query.get(id).unwrap().editor.read(cx);
        (
            editor.text().to_owned(),
            editor.cursor(),
            editor.scroll_x(),
            editor.drawn_text_area(),
        )
    });
    assert_eq!(text, statement);
    assert_eq!(cursor, 0, "the cursor is at the start");
    let (left, right, line_width) = area.expect("the editor is drawn");
    assert!(
        left + line_width <= right,
        "the first visual row fits the editor: {line_width:?} in {left:?}..{right:?}"
    );
    assert_eq!(scroll_x, px(0.), "'MATCH' is at the left edge");
}
