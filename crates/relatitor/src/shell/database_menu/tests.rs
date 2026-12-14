//! The menu of open databases (issue #166): what it lists, and the menu driven
//! headless at 1280x800 by the pointer and the keyboard. No graph surface is
//! made (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! Most tests put database entries in the workspace that stay opening: nothing
//! opens them, so no store is read. One test opens two copies of the `basic.rl`
//! fixture in a temporary folder; CI builds the fixtures and sets
//! `RELATITOR_REQUIRE_FIXTURES=1`, and elsewhere a missing fixture skips it
//! with a message.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::session::SessionError;
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseRef, DatabaseTab, OpenState, Scope, Selected, ShellLayout, Workspace,
};

use super::*;
use crate::shell::{SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

#[test]
fn rows_follow_the_open_order_and_mark_the_one_showing() {
    let mut workspace = Workspace::new();
    let a = workspace.begin_open(DatabaseRef::from_path("/data/movies.rl"));
    let b = workspace.begin_open(DatabaseRef::from_path("/data/people"));
    let c = workspace.begin_open(DatabaseRef::from_path("/data/gone.rl"));
    let _ = workspace.finish_open(
        c,
        Err(SessionError::NotFound {
            path: PathBuf::from("/data/gone.rl"),
        }),
    );
    workspace.activate(b);

    let rows = menu_rows(&workspace);
    let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
    assert_eq!(ids, vec![a, b, c], "in the order they were opened");
    let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["movies.rl", "people", "gone.rl"]);
    let paths: Vec<_> = rows.iter().map(|row| PathBuf::from(&row.path)).collect();
    assert_eq!(
        paths,
        [
            PathBuf::from("/data/movies.rl"),
            PathBuf::from("/data/people"),
            PathBuf::from("/data/gone.rl"),
        ]
    );
    let showing: Vec<_> = rows.iter().map(|row| row.showing).collect();
    assert_eq!(showing, [false, true, false], "only the one showing");
    assert_eq!(rows[0].state, RowState::Opening);
    assert_eq!(rows[2].state, RowState::Failed);

    // The one showing says so in words, not by colour alone.
    assert_eq!(rows[1].words(), [SHOWING_WORD, "Opening…"]);
    assert_eq!(rows[0].words(), ["Opening…"]);
    assert_eq!(rows[2].words(), ["Could not open"]);
    assert!(rows.iter().all(MenuRow::is_live));
}

#[test]
fn every_state_but_open_has_a_word() {
    assert_eq!(RowState::Open.word(), None);
    assert_eq!(RowState::Opening.word(), Some("Opening…"));
    assert_eq!(RowState::Failed.word(), Some("Could not open"));
    assert_eq!(RowState::Closing.word(), Some("Closing…"));
}

#[test]
fn nothing_open_lists_nothing() {
    assert!(menu_rows(&Workspace::new()).is_empty());
}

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

/// Adds an entry for `path` that stays opening, and shows it.
fn add_entry(shell: &Entity<Shell>, path: &str, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s
            .route
            .workspace_mut()
            .begin_open(DatabaseRef::from_path(path));
        s.route.show_database();
        cx.notify();
        id
    });
    cx.run_until_parked();
    id
}

fn drawn(selector: &str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .is_some()
}

fn click(selector: &str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn is_open(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    shell.read_with(cx, |s, _| s.database_menu().is_open())
}

/// What shows: the database, its tab and its selection.
fn view(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
) -> (Option<DatabaseId>, DatabaseTab, Option<Selected>) {
    shell.read_with(cx, |s, _| {
        (
            s.workspace().active_id(),
            s.route().tab(),
            s.route().selection().cloned(),
        )
    })
}

#[gpui::test]
fn with_nothing_open_the_name_is_plain_text(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    assert!(!drawn("database-menu-trigger", cx));
    // The start word finds nothing to open.
    let opened = shell.update(cx, |s, cx| s.open_database_menu(cx));
    cx.run_until_parked();
    assert!(!opened);
    assert!(!drawn("database-menu", cx));
}

#[gpui::test]
fn the_menu_switches_databases_and_keeps_their_tab_and_selection(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    let a = add_entry(&shell, "/data/movies.rl", cx);
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Schema, cx);
        s.navigate(cx, |route| {
            route.select(Some(Selected::Label("Person".into())))
        });
    });
    let b = add_entry(&shell, "/data/people", cx);
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Query, cx);
        s.navigate(cx, |route| route.select(Some(Selected::Node("n7".into()))));
    });
    cx.run_until_parked();
    assert!(!drawn("database-menu", cx), "closed until clicked");

    // The trigger opens the panel with both, the one showing marked.
    click("database-menu-trigger", cx);
    assert!(is_open(&shell, cx));
    assert!(drawn("database-menu", cx));
    assert!(drawn("database-menu-row-0", cx));
    assert!(drawn("database-menu-row-1", cx));
    assert!(!drawn("database-menu-row-2", cx));
    let rows = shell.read_with(cx, |s, _| menu_rows(s.workspace()));
    assert_eq!(
        rows.iter().map(|r| (r.id, r.showing)).collect::<Vec<_>>(),
        [(a, false), (b, true)]
    );

    // A click on the other row shows it, on its tab and with its selection,
    // and closes the menu.
    click("database-menu-row-0", cx);
    assert_eq!(
        view(&shell, cx),
        (
            Some(a),
            DatabaseTab::Schema,
            Some(Selected::Label("Person".into()))
        )
    );
    assert!(!is_open(&shell, cx));
    assert!(!drawn("database-menu", cx));

    // And back again.
    click("database-menu-trigger", cx);
    click("database-menu-row-1", cx);
    assert_eq!(
        view(&shell, cx),
        (
            Some(b),
            DatabaseTab::Query,
            Some(Selected::Node("n7".into()))
        )
    );

    // From another scope, choosing shows the database scope.
    shell.update(cx, |s, cx| s.navigate(cx, |route| route.show_settings()));
    cx.run_until_parked();
    shell.update(cx, |s, cx| s.choose_from_database_menu(a, cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().scope()),
        Scope::Database
    );
    shell.update(cx, |s, cx| s.choose_from_database_menu(b, cx));
    cx.run_until_parked();

    // Closing the one not showing leaves the menu open with one row, and the
    // one showing unchanged.
    click("database-menu-trigger", cx);
    click("database-menu-close-0", cx);
    assert_eq!(shell.read_with(cx, |s, _| s.workspace().len()), 1);
    assert!(is_open(&shell, cx), "the menu stays open");
    assert!(drawn("database-menu-row-0", cx));
    assert!(!drawn("database-menu-row-1", cx));
    assert_eq!(
        view(&shell, cx),
        (
            Some(b),
            DatabaseTab::Query,
            Some(Selected::Node("n7".into()))
        )
    );

    // Escape closes the menu.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!is_open(&shell, cx));
    assert!(!drawn("database-menu", cx));

    // Closing the last one closes the menu, and the name is plain text again.
    click("database-menu-trigger", cx);
    click("database-menu-close-0", cx);
    assert!(shell.read_with(cx, |s, _| s.workspace().is_empty()));
    assert!(!is_open(&shell, cx));
    assert!(!drawn("database-menu-trigger", cx));
    assert!(!drawn("database-menu", cx));
}

#[gpui::test]
fn the_trigger_toggles_and_a_click_outside_closes(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    add_entry(&shell, "/data/movies.rl", cx);
    add_entry(&shell, "/data/people", cx);
    click("database-menu-trigger", cx);
    assert!(is_open(&shell, cx));
    // The click outside is taken by the dismissal.
    cx.simulate_click(gpui::point(px(900.), px(600.)), Modifiers::none());
    cx.run_until_parked();
    assert!(!is_open(&shell, cx));
    // The start word opens it.
    assert!(shell.update(cx, |s, cx| s.open_database_menu(cx)));
    cx.run_until_parked();
    assert!(drawn("database-menu", cx));
}

#[gpui::test]
fn the_menu_draws_in_both_themes(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    add_entry(&shell, "/data/movies.rl", cx);
    add_entry(&shell, "/data/people", cx);
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        cx.update(|_, cx| crate::theme::set_choice_unsaved(choice, cx));
        shell.update(cx, |s, cx| {
            s.open_database_menu(cx);
        });
        cx.run_until_parked();
        assert!(drawn("database-menu-row-0", cx), "{choice:?}");
        assert!(drawn("database-menu-close-1", cx), "{choice:?}");
    }
}

/// A temporary folder, removed when dropped.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "relatitor-database-menu-test-{}-{n}",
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

/// Two copies of the `basic.rl` fixture in a temporary folder, or None, with
/// a message, when the fixtures are not built.
fn two_copies() -> Option<(TempFolder, PathBuf, PathBuf)> {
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
    let first = dir.0.join("first.rl");
    let second = dir.0.join("second.rl");
    std::fs::copy(&fixture, &first).expect("copy the fixture");
    std::fs::copy(&fixture, &second).expect("copy the fixture");
    Some((dir, first, second))
}

/// Advances the test clock until `done`, or fails after a minute.
fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        if shell.read_with(cx, |s, _| done(s)) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{what} did not happen"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn open_store(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    settle(shell, cx, "the open", |s| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() != &OpenState::Opening)
    });
    let state = shell.read_with(cx, |s, _| s.workspace().get(id).map(|d| d.state().clone()));
    assert_eq!(state, Some(OpenState::Open));
    id
}

#[gpui::test]
fn two_open_stores_switch_and_close_from_the_menu(cx: &mut TestAppContext) {
    let Some((_dir, first, second)) = two_copies() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let a = open_store(&shell, &first, cx);
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Schema, cx);
        s.navigate(cx, |route| {
            route.select(Some(Selected::Label("Person".into())))
        });
    });
    let b = open_store(&shell, &second, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
    cx.run_until_parked();

    click("database-menu-trigger", cx);
    let rows = shell.read_with(cx, |s, _| menu_rows(s.workspace()));
    assert_eq!(
        rows.iter()
            .map(|r| (r.name.as_str(), r.showing, r.state))
            .collect::<Vec<_>>(),
        [
            ("first.rl", false, RowState::Open),
            ("second.rl", true, RowState::Open)
        ]
    );
    click("database-menu-row-0", cx);
    assert_eq!(
        view(&shell, cx),
        (
            Some(a),
            DatabaseTab::Schema,
            Some(Selected::Label("Person".into()))
        )
    );

    // Close the one not showing: its session is dropped off the UI thread.
    click("database-menu-trigger", cx);
    click("database-menu-close-1", cx);
    assert!(is_open(&shell, cx), "the menu stays open");
    settle(&shell, cx, "the close", |s| s.workspace().get(b).is_none());
    assert_eq!(view(&shell, cx).0, Some(a));
    assert!(drawn("database-menu-row-0", cx));
    assert!(!drawn("database-menu-row-1", cx));
}

#[gpui::test]
fn the_keyboard_walks_the_menu_and_picks_a_row(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    let a = add_entry(&shell, "/data/movies.rl", cx);
    let b = add_entry(&shell, "/data/people", cx);
    assert_eq!(view(&shell, cx).0, Some(b));
    click("database-menu-trigger", cx);
    // The panel has the focus; Tab reaches the first row, and Enter picks it.
    cx.simulate_keystrokes("tab enter");
    // GPUI clicks a focused element on key-up.
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a keystroke"),
    });
    cx.run_until_parked();
    assert_eq!(view(&shell, cx).0, Some(a));
    assert!(!is_open(&shell, cx));

    // The focus is back on the name, so Enter opens the menu again, and
    // Escape closes it.
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("a keystroke"),
    });
    cx.run_until_parked();
    assert!(is_open(&shell, cx), "Enter on the name opens the menu");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!is_open(&shell, cx));
}

#[gpui::test]
fn the_menu_marks_a_database_shown_by_the_actions(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    let a = add_entry(&shell, "/data/movies.rl", cx);
    add_entry(&shell, "/data/people", cx);
    // `database.previous`, from the command palette.
    cx.dispatch_action(crate::shell::PreviousDatabase);
    cx.run_until_parked();
    click("database-menu-trigger", cx);
    let showing: Vec<_> = shell.read_with(cx, |s, _| {
        menu_rows(s.workspace())
            .into_iter()
            .filter(|row| row.showing)
            .map(|row| row.id)
            .collect()
    });
    assert_eq!(showing, [a]);
}

#[gpui::test]
fn compact_query_keeps_the_database_switcher_clear_of_the_mode(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    add_entry(&shell, "/data/lennys-memory-full-corpus-openai.rl", cx);
    cx.simulate_resize(size(px(968.), px(584.)));
    for tab in [DatabaseTab::Query, DatabaseTab::Operate, DatabaseTab::Query] {
        shell.update(cx, |s, cx| s.select_tab(tab, cx));
        cx.run_until_parked();
        let switcher = cx.debug_bounds("database-menu-trigger").unwrap();
        let mode = cx.debug_bounds("mode-pill").unwrap();
        assert!(switcher.size.width > px(28.));
        assert!(
            switcher.right() + px(6.) <= mode.left(),
            "{tab:?} {switcher:?} {mode:?}"
        );
        assert!(mode.right() <= px(968.));
    }
    click("database-menu-trigger", cx);
    assert!(is_open(&shell, cx));
}
