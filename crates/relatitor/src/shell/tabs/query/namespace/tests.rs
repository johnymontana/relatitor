//! The namespace list, the settings viewer and the `SHOW` actions, headless
//! (issue #35). No graph surface is made (`SurfacePolicy::Never`), so these
//! run on every platform in CI.
//!
//! The tests that open a store copy `basic.rl` from `fixtures/out` into a
//! temporary folder first. CI builds the fixtures and sets
//! `RELATITOR_REQUIRE_FIXTURES=1`; elsewhere a missing fixture skips the test
//! with a message. The helpers are this file's own, so the Query tab's tests
//! stay as they are.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Action, Entity, Focusable, TestAppContext, VisualTestContext, px, size};
use relatitor_core::query::show::{ONTOLOGY_PREVIEW, ShowCommand};
use relatitor_core::query::{QueryOutput, RunKind};
use relatitor_core::session::Namespace;
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, ResultSlot, ShellLayout,
};

use super::*;
use crate::query_runner::POLL_INTERVAL;
use crate::shell::{SurfacePolicy, key_bindings, registry};
use crate::theme;
use crate::ui;

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

fn open_shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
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
struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "relatitor-namespace-test-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of the `basic.rl` fixture in a temporary folder, or None, with a
/// message, when the fixtures are not built.
fn basic_copy() -> Option<(TempFolder, PathBuf)> {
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
    let path = dir.0.join("basic.rl");
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    Some((dir, path))
}

/// Advances the test clock and real time until `until` holds.
fn settle(cx: &mut VisualTestContext, mut until: impl FnMut(&mut VisualTestContext) -> bool) {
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

/// Opens `path`, shows its Query tab, and waits for the namespaces load.
fn open_query(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| {
            s.workspace().get(id).map(|db| db.state().clone()) != Some(OpenState::Opening)
        })
    });
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    cx.run_until_parked();
    assert!(
        shell.read_with(cx, |s, _| s.query.get(id).is_some()),
        "showing Query makes the tab"
    );
    settle(cx, |cx| {
        shell.read_with(cx, |s, cx| {
            !s.query.get(id).unwrap().namespaces.is_loading(cx)
        })
    });
    id
}

fn choice_names(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<String> {
    shell.read_with(cx, |s, _| {
        choices(&s.query.get(id).unwrap().namespaces)
            .into_iter()
            .map(|c| c.namespace.relate_name().to_owned())
            .collect()
    })
}

fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn statement(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> String {
    shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().editor.read(cx).text().to_owned()
    })
}

/// Waits for the Query tab's statement to end and returns its rows.
fn rows_of_last_run(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> relatitor_core::result::ResultSet {
    settle(cx, |cx| {
        shell.read_with(cx, |s, cx| {
            !s.query.get(id).unwrap().runner.read(cx).is_busy()
        })
    });
    let slot = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone());
    match slot {
        ResultSlot::Ready(result) => match result.output {
            QueryOutput::Rows(rows) => rows,
            other => panic!("rows, not {other:?}"),
        },
        other => panic!("a result, not {other:?}"),
    }
}

/// Puts the focus in database `id`'s editor, inside the Query tab, so the
/// tab's actions reach it.
fn focus_editor(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    redraw(shell, cx);
    let editor = shell.read_with(cx, |s, _| s.query.get(id).unwrap().editor.clone());
    cx.update(|window, cx| {
        let handle = editor.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_namespace_list_fills_from_the_store(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    let (entries, error) = shell.read_with(cx, |s, _| {
        let state = &s.query.get(id).unwrap().namespaces;
        (state.entries.clone(), state.error.clone())
    });
    assert_eq!(error, None);
    let entries = entries.expect("the store reported its namespaces");
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    // App sessions open with the ontology preview on (ADR-0035).
    assert_eq!(names, ["neo4j", "system", "system_ontologies"]);
    assert_eq!(
        choice_names(&shell, id, cx),
        ["neo4j", "system", "system_ontologies"]
    );
    let note = shell.read_with(cx, |s, _| {
        choices(&s.query.get(id).unwrap().namespaces)[2].note
    });
    assert_eq!(note, Some("ontology preview on"));

    // The popover draws every namespace and the settings viewer.
    shell.update(cx, |s, cx| {
        s.toggle_query_popover(id, ToolbarPopover::Namespace, cx)
    });
    redraw(&shell, cx);
    for selector in [
        "namespace-neo4j",
        "namespace-system",
        "namespace-system_ontologies",
        "engine-settings",
    ] {
        assert!(drawn(selector, cx), "{selector} is drawn");
    }
}

/// Acceptance: switching to `system` and running `SHOW DATABASES` returns
/// rows.
#[gpui::test]
fn switching_to_system_and_running_show_databases_returns_rows(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_query_namespace(id, Namespace::System, cx));
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.query_guardrails(id).unwrap().namespace),
        Namespace::System
    );
    shell.update(cx, |s, cx| s.run_show(id, ShowCommand::Databases, cx));
    let rows = rows_of_last_run(&shell, id, cx);
    assert_eq!(statement(&shell, id, cx), "SHOW DATABASES");
    assert!(
        !rows.rows.is_empty(),
        "SHOW DATABASES in system returns rows"
    );
    let sent = shell.read_with(cx, |s, _| s.query.get(id).unwrap().last_request.clone());
    assert_eq!(sent.unwrap().options.namespace, Namespace::System);
}

/// Acceptance: the settings viewer lists settings with their values and marks
/// the preview features that are on.
#[gpui::test]
fn the_settings_viewer_lists_settings_and_marks_the_preview_on(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    let settings = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().namespaces.settings.clone()
    });
    assert!(settings.len() >= 15, "{} settings", settings.len());
    assert!(
        settings
            .iter()
            .any(|s| s.name == "db.format" && s.value == "block")
    );
    let previews: Vec<&str> = settings
        .iter()
        .filter(|s| s.preview)
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(previews, [ONTOLOGY_PREVIEW]);

    // show.settings opens the popover on the viewer, with the focus in its
    // search field.
    focus_editor(&shell, id, cx);
    cx.dispatch_action(ShowSettings);
    redraw(&shell, cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().popover),
        Some(ToolbarPopover::Namespace)
    );
    assert!(drawn("engine-settings", cx));
    assert!(drawn("engine-setting-db.format", cx));
    assert!(drawn("engine-setting-relate.preview.ontology", cx));
    assert!(drawn("engine-setting-preview-relate.preview.ontology", cx));
    assert!(!drawn("engine-setting-preview-db.format", cx));

    // Typing narrows the list.
    cx.simulate_input("preview");
    redraw(&shell, cx);
    assert_eq!(
        shell.read_with(cx, |s, cx| s
            .query
            .get(id)
            .unwrap()
            .namespaces
            .needle(cx)
            .to_owned()),
        "preview"
    );
    assert!(drawn("engine-setting-relate.preview.ontology", cx));
    assert!(!drawn("engine-setting-db.format", cx));
    assert!(!drawn("engine-settings-empty", cx));
    cx.simulate_input("-nothing-matches");
    redraw(&shell, cx);
    assert!(drawn("engine-settings-empty", cx));
}

#[gpui::test]
fn each_show_action_loads_its_statement_and_runs_it(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    let actions: [(Box<dyn Action>, &str); 5] = [
        (Box::new(ShowDatabases), "SHOW DATABASES"),
        (Box::new(ShowIndexes), "SHOW INDEXES"),
        (Box::new(ShowConstraints), "SHOW CONSTRAINTS"),
        (Box::new(ShowFunctions), "SHOW FUNCTIONS"),
        (Box::new(ShowProcedures), "SHOW PROCEDURES"),
    ];
    for (action, want) in actions {
        focus_editor(&shell, id, cx);
        cx.update(|window, cx| window.dispatch_action(action.boxed_clone(), cx));
        cx.run_until_parked();
        assert_eq!(statement(&shell, id, cx), want);
        let rows = rows_of_last_run(&shell, id, cx);
        assert!(!rows.rows.is_empty(), "{want} returns rows");
        let kind = shell.read_with(cx, |s, _| {
            s.query.get(id).unwrap().last_request.as_ref().unwrap().kind
        });
        assert_eq!(kind, RunKind::Run);
    }
}

#[test]
fn the_show_actions_are_registered_with_their_statements() {
    let registry = registry();
    for (action, command) in [
        ("show.databases", ShowCommand::Databases),
        ("show.settings", ShowCommand::Settings),
        ("show.indexes", ShowCommand::Indexes),
        ("show.constraints", ShowCommand::Constraints),
        ("show.functions", ShowCommand::Functions),
        ("show.procedures", ShowCommand::Procedures),
    ] {
        let entry = registry.get(action).unwrap_or_else(|| panic!("{action}"));
        assert_eq!(
            entry.maps_to,
            MapsTo::Relate(command.statement()),
            "{action}"
        );
        assert_eq!(entry.scope, ActionScope::Database, "{action}");
        assert!(entry.shortcuts.is_empty(), "{action} has no shortcut");
    }
}
