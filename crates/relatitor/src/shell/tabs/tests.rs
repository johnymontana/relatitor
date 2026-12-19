//! The open-database workspace in the shell, headless (issue #130): databases
//! open off the UI thread, each keeps its tab and selection, closing one leaves
//! the others alone, and the opening, failed and closing states draw in place of
//! the tab. No graph surface is made (`SurfacePolicy::Never`), so these run on
//! every platform in CI.
//!
//! The fixture tests open `basic` and `typed` from `fixtures/out`, which
//! `scripts/build-fixtures.sh` builds and CI requires. Elsewhere they skip with
//! a message unless `RELATITOR_REQUIRE_FIXTURES=1`.

use std::path::{Path, PathBuf};

use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use relatitor_core::engine::RelateEngine;
use relatitor_core::session::{Location, Session};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, Route, Scope, Selected, ShellLayout,
};

use super::*;
use crate::shell::{NextDatabase, PreviousDatabase, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

fn open_shell(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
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

/// A built fixture in `fixtures/out`, or None, with a message, when it is not
/// built. With `RELATITOR_REQUIRE_FIXTURES=1` a missing fixture fails.
fn fixture(name: &str) -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(name);
    if path.exists() {
        return Some(path);
    }
    let reason = format!("fixture `{name}` has not been built; run scripts/build-fixtures.sh");
    if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
        panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
    }
    eprintln!("SKIPPED: {reason}");
    None
}

/// Opens `path` in the shell and waits until it has opened or failed.
fn open_db(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    for _ in 0..100 {
        cx.run_until_parked();
        if state(shell, id, cx) != Some(OpenState::Opening) {
            return id;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("{} did not finish opening", path.display());
}

fn state(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Option<OpenState> {
    shell.read_with(cx, |s, _| {
        s.workspace().get(id).map(|db| db.state().clone())
    })
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

#[gpui::test]
fn two_databases_keep_their_tab_and_selection_and_close_apart(cx: &mut TestAppContext) {
    let (Some(basic), Some(typed)) = (fixture("basic.rl"), fixture("typed")) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);

    let a = open_db(&shell, &basic, cx);
    assert_eq!(state(&shell, a, cx), Some(OpenState::Open));
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Query, cx);
        s.navigate(cx, |route| {
            route.select(Some(Selected::Label("Person".into())))
        });
    });

    let b = open_db(&shell, &typed, cx);
    assert_eq!(state(&shell, b, cx), Some(OpenState::Open));
    let (tab, name) = shell.read_with(cx, |s, _| {
        (s.route().tab(), s.route().breadcrumb()[1].to_owned())
    });
    assert_eq!((tab, name.as_str()), (DatabaseTab::Overview, "typed"));
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Schema, cx);
        s.navigate(cx, |route| route.select(Some(Selected::Node("e1".into()))));
    });

    // Back to basic, by the action: its tab and selection are as it left them.
    cx.dispatch_action(PreviousDatabase);
    cx.run_until_parked();
    let view = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            (
                s.route().breadcrumb()[1].to_owned(),
                s.route().tab(),
                s.route().selection().cloned(),
            )
        })
    };
    assert_eq!(
        view(cx),
        (
            "basic.rl".to_owned(),
            DatabaseTab::Query,
            Some(Selected::Label("Person".into()))
        )
    );
    assert!(drawn("tab-Query", cx));
    cx.dispatch_action(NextDatabase);
    cx.run_until_parked();
    assert_eq!(
        view(cx),
        (
            "typed".to_owned(),
            DatabaseTab::Schema,
            Some(Selected::Node("e1".into()))
        )
    );
    // From fleet home, activating a database shows it.
    shell.update(cx, |s, cx| {
        s.navigate(cx, Route::show_fleet);
        s.activate_database(a, cx);
    });
    assert_eq!(view(cx).1, DatabaseTab::Query);
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().scope()),
        Scope::Database
    );
    shell.update(cx, |s, cx| s.activate_database(b, cx));

    // Close basic: typed is untouched, and basic's store is released.
    shell.update(cx, |s, cx| s.close_database(a, cx));
    for _ in 0..100 {
        cx.run_until_parked();
        if state(&shell, a, cx).is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(state(&shell, a, cx), None);
    assert_eq!(state(&shell, b, cx), Some(OpenState::Open));
    assert_eq!(view(cx).1, DatabaseTab::Schema);
    assert_eq!(shell.read_with(cx, |s, _| s.workspace().len()), 1);
    Session::open_snapshot(&RelateEngine, &Location::path(&basic))
        .expect("basic.rl opens again once closed");

    // Opening typed again shows it, without a second session.
    let again = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(&typed), cx)
    });
    assert_eq!(again, b);
    assert_eq!(shell.read_with(cx, |s, _| s.workspace().len()), 1);
}

#[gpui::test]
fn a_failed_open_draws_its_error_and_leaves_the_other_alone(cx: &mut TestAppContext) {
    let Some(basic) = fixture("basic") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!(
        "relatitor-failed-open-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let missing = dir.join("no-such-store");

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, &mut app);
        let a = open_db(&shell, &basic, cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));

        let bad = open_db(&shell, &missing, cx);
        let Some(OpenState::Failed(err)) = state(&shell, bad, cx) else {
            panic!("a missing store opened");
        };
        assert!(!err.to_string().is_empty());
        assert!(drawn("database-failed", cx), "{choice:?}");
        assert!(drawn("tab-Overview", cx), "the tab bar stays");
        assert_eq!(state(&shell, a, cx), Some(OpenState::Open));

        // Close the failed one: basic shows again, as it was.
        shell.update(cx, |s, cx| s.close_database(bad, cx));
        cx.run_until_parked();
        assert!(!drawn("database-failed", cx));
        assert_eq!(state(&shell, bad, cx), None);
        assert_eq!(
            shell.read_with(cx, |s, _| (s.route().tab(), s.workspace().active_id())),
            (DatabaseTab::Query, Some(a))
        );
    }
    assert!(!missing.exists(), "a failed open writes nothing");
}

#[gpui::test]
fn opening_a_failed_path_again_retries_in_place(cx: &mut TestAppContext) {
    let Some(basic) = fixture("basic") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!(
        "relatitor-retry-open-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let store = dir.join("store");

    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_db(&shell, &store, cx);
    assert!(matches!(state(&shell, id, cx), Some(OpenState::Failed(_))));
    assert!(drawn("database-failed", cx));

    // Fix the problem: a directory store appears at the path.
    copy_dir(&basic, &store);
    let again = open_db(&shell, &store, cx);
    assert_eq!(again, id, "the failed entry is opened again in place");
    assert_eq!(state(&shell, id, cx), Some(OpenState::Open));
    assert_eq!(shell.read_with(cx, |s, _| s.workspace().len()), 1);
    redraw(&shell, cx);
    assert!(!drawn("database-failed", cx));

    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
    std::fs::remove_dir_all(&dir).ok();
}

/// Copies the directory `from` to `to`, which must not exist.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[gpui::test]
fn the_opening_and_closing_states_draw_in_both_themes(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, &mut app);
        // An entry that is opening, with no open running: it stays opening.
        let id = shell.update(cx, |s, _| {
            s.route
                .workspace_mut()
                .begin_open(DatabaseRef::from_path("/data/movies.rl"))
        });
        redraw(&shell, cx);
        assert!(drawn("database-opening", cx), "{choice:?}");
        assert!(drawn("tab-Query", cx));

        shell.update(cx, |s, _| {
            let session = s.route.workspace_mut().begin_close(id);
            assert!(session.is_none());
        });
        redraw(&shell, cx);
        assert!(!drawn("database-opening", cx));
        assert!(drawn("database-closing", cx), "{choice:?}");

        shell.update(cx, |s, _| s.route.workspace_mut().finish_close(id));
        redraw(&shell, cx);
        assert!(!drawn("database-closing", cx));
        assert_eq!(
            shell.read_with(cx, |s, _| s.route().breadcrumb()[1].to_owned()),
            "No database open"
        );
    }
}

/// With nothing open the header shows no mode pill and there is no tab row
/// (issue #270); once a database opens, both are drawn.
#[gpui::test]
fn nothing_open_draws_no_mode_pill_and_no_tabs(cx: &mut TestAppContext) {
    let Some(basic) = fixture("basic.rl") else {
        return;
    };
    let dir = std::env::temp_dir().join(format!(
        "relatitor-home-header-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let store = dir.join("basic.rl");
    std::fs::copy(&basic, &store).unwrap();

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, &mut app);
        assert!(drawn("home", cx), "{choice:?}: the home screen shows");
        assert!(!drawn("mode-pill", cx), "{choice:?}: no mode pill");
        assert!(!drawn("mode-toggle", cx));
        assert!(!drawn("database-tabs", cx), "{choice:?}: no tab row");
        assert!(!drawn("tab-Overview", cx));

        let id = open_db(&shell, &store, cx);
        assert_eq!(state(&shell, id, cx), Some(OpenState::Open));
        redraw(&shell, cx);
        assert!(!drawn("home", cx));
        assert!(drawn("mode-pill", cx), "{choice:?}: the mode pill is back");
        assert!(
            drawn("database-tabs", cx),
            "{choice:?}: the tab row is back"
        );
        assert!(drawn("tab-Overview", cx));

        // Closing the last one goes back to the home screen, without either.
        shell.update(cx, |s, cx| s.close_database(id, cx));
        for _ in 0..100 {
            cx.run_until_parked();
            if state(&shell, id, cx).is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        redraw(&shell, cx);
        assert!(drawn("home", cx));
        assert!(!drawn("mode-pill", cx));
        assert!(!drawn("database-tabs", cx));
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Runs the start words in `start` and moves the test clock until `done`
/// holds. The engine works on its own threads, so this also waits in real
/// time, a little at a time, up to a minute.
fn run_start(
    shell: &Entity<Shell>,
    start: &str,
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&Shell) -> bool,
) {
    shell.update_in(cx, |s, window, cx| s.start_from(start, window, cx));
    let started = std::time::Instant::now();
    loop {
        cx.executor().advance_clock(crate::shell::start::POLL);
        cx.run_until_parked();
        if shell.read_with(cx, |s, _| done(s)) {
            return;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "the start words did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[gpui::test]
fn the_debug_start_words_open_a_store_and_load_the_sample(cx: &mut TestAppContext) {
    let Some(basic) = fixture("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let start = format!("fleet, open:{}, sample, QUERY", basic.display());
    run_start(&shell, &start, cx, |s| {
        s.workspace().active().is_some_and(|db| {
            db.tab() == DatabaseTab::Query
                && db
                    .graph(DatabaseTab::Query)
                    .is_some_and(|g| !g.nodes().is_empty())
        })
    });
    shell.read_with(cx, |s, _| {
        let db = s.workspace().active().expect("the store is open");
        assert_eq!(db.state(), &OpenState::Open);
        assert_eq!(db.database().path(), basic.as_path());
        assert_eq!(db.tab(), DatabaseTab::Query);
        let sample = crate::graph::page::sample_graph();
        assert_eq!(db.graph(DatabaseTab::Query), Some(&sample));
        assert_eq!(s.route().scope(), Scope::Database);
        // No surface in a headless run: the tab shows its empty state.
        assert!(s.surfaces.get(db.id()).is_none());
    });
    redraw(&shell, cx);
    assert!(!drawn("graph-slot", cx));
}

#[gpui::test]
fn the_start_words_run_a_statement_and_show_the_table(cx: &mut TestAppContext) {
    let Some(basic) = fixture("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let statement = "MATCH (p:Person) RETURN p LIMIT 5";
    let start = format!(
        "open:{}, query, run:{statement};view:table,select:node:0",
        basic.display()
    );
    run_start(&shell, &start, cx, |s| {
        s.workspace()
            .active()
            .is_some_and(|db| matches!(db.selection(), Some(Selected::Node(_))))
    });
    shell.read_with(cx, |s, _| {
        let db = s.workspace().active().expect("the store is open");
        assert_eq!(db.tab(), DatabaseTab::Query);
        let relatitor_core::shell::ResultSlot::Ready(result) = db.result() else {
            panic!("the statement did not run");
        };
        // The statement ran as written, as the user's Run.
        assert_eq!(result.request.statement, statement);
        assert_eq!(result.request.kind, relatitor_core::query::RunKind::Run);
        let tab = s.query.get(db.id()).expect("the Query tab");
        assert_eq!(tab.view, query::ResultView::Table);
        let first = &db.graph(DatabaseTab::Query).expect("a graph").nodes()[0];
        assert_eq!(
            db.selection(),
            Some(&Selected::Node(first.id.as_str().into()))
        );
        assert!(first.labels.iter().any(|label| label == "Person"));
    });
}

#[gpui::test]
fn start_words_that_cannot_run_are_skipped_and_the_rest_run(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    // No database is open: the statement and the view are skipped, the
    // unknown word is not run, and the route still moves.
    run_start(&shell, "run:RETURN 1;view:raw,nonsense,settings", cx, |s| {
        s.route().scope() == Scope::Settings
    });
    shell.read_with(cx, |s, _| assert!(s.workspace().active().is_none()));
}

/// Issue #282: nothing at the path, and something there that is not a store,
/// are worded apart, and neither offers Retry.
#[test]
fn missing_and_not_a_store_are_worded_apart() {
    use relatitor_core::session::SessionError;
    let path = Path::new("data").join("damaged.rl");
    let not_a_store = failure_view(
        "damaged.rl",
        &SessionError::NotAStore { path: path.clone() },
    );
    assert_eq!(
        not_a_store,
        FailureView {
            title: "damaged.rl is not a Relate store".into(),
            message: format!(
                "Relate could not read {} as a store. Open a folder that holds a store, \
                 or a .rl file.",
                path.display()
            ),
            retry: false,
        }
    );
    let gone = Path::new("data").join("gone.rl");
    let missing = failure_view("gone.rl", &SessionError::NotFound { path: gone.clone() });
    assert_eq!(
        missing,
        FailureView {
            title: "Could not open gone.rl".into(),
            message: format!("No Relate store was found at {}.", gone.display()),
            retry: false,
        }
    );
}

/// Issue #282: a junk `.rl` file opened in the shell fails as not a store, in
/// both themes, with Close and no Retry, and writes nothing.
#[gpui::test]
fn a_file_that_is_not_a_store_fails_with_close_only(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "relatitor-not-a-store-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let junk = dir.join("damaged.rl");
    std::fs::write(&junk, vec![0x5a_u8; 4096]).expect("a junk file");
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, &mut app);
        let id = open_db(&shell, &junk, cx);
        assert_eq!(
            state(&shell, id, cx),
            Some(OpenState::Failed(
                relatitor_core::session::SessionError::NotAStore { path: junk.clone() }
            )),
            "{choice:?}"
        );
        redraw(&shell, cx);
        assert!(drawn("database-failed", cx), "{choice:?}");
        assert!(!drawn("database-locked", cx), "{choice:?}");
        assert!(!drawn("retry-open", cx), "{choice:?}");
        let close = cx
            .debug_bounds("close-failed-database")
            .expect("Close is drawn")
            .center();
        cx.simulate_click(close, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(state(&shell, id, cx), None, "{choice:?}");
    }
    assert_eq!(std::fs::read(&junk).unwrap(), vec![0x5a_u8; 4096]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_state_titles_name_the_database() {
    assert_eq!(opening_title("basic.rl"), "Opening basic.rl…");
    assert_eq!(failed_title("basic.rl"), "Could not open basic.rl");
    assert_eq!(state_icon(&OpenState::Opening), Some(Icon::Database));
    assert_eq!(
        state_icon(&OpenState::Failed(
            relatitor_core::session::SessionError::Closed
        )),
        Some(Icon::Warning)
    );
    assert_eq!(state_icon(&OpenState::Open), None);
}

#[test]
fn snapshot_progress_waits_one_second_then_reports_elapsed_time() {
    assert_eq!(snapshot_progress(0), "Opening");
    assert_eq!(snapshot_progress(7), "Opening · 7 s");
    assert_eq!(snapshot_progress(65), "Opening · 1 min 5 s");
}

#[gpui::test]
fn cancel_open_discards_the_pending_snapshot_only(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(choice, &mut app);
        let (other, id) = shell.update(cx, |s, _| {
            let other = s
                .route
                .workspace_mut()
                .begin_open(DatabaseRef::from_path("/data/other.rl"));
            let id = s
                .route
                .workspace_mut()
                .begin_open(DatabaseRef::from_path("/data/large.rl"));
            s.snapshot_starts.insert(id, std::time::Instant::now());
            (other, id)
        });
        redraw(&shell, cx);
        let cancel = cx
            .debug_bounds("cancel-open")
            .expect("Cancel is drawn")
            .center();
        cx.simulate_click(cancel, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(state(&shell, id, cx), None);
        assert_eq!(state(&shell, other, cx), Some(OpenState::Opening));
        assert!(!shell.read_with(cx, |s, _| s.snapshot_starts.contains_key(&id)));
        assert!(!drawn("cancel-open", cx));
    }
}
