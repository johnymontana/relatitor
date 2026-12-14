//! The command palette, headless (issue #36): opening it from the shell and from
//! the editor, picking with the keyboard and the pointer, greyed actions, the
//! theme actions, databases and recents, and the Shell-root fallbacks (#198).
//! No graph surface is made (`SurfacePolicy::Never`), so these run on every
//! platform in CI.
//!
//! The tests that open a store copy `basic.rl` from `fixtures/out` into a
//! temporary folder first. CI builds the fixtures and sets
//! `RELATITOR_REQUIRE_FIXTURES=1`; elsewhere a missing fixture skips the test
//! with a message.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, Scope, ShellLayout};

use super::*;
use crate::query_runner::POLL_INTERVAL;
use crate::shell::{SurfacePolicy, key_bindings};
use crate::theme::{ActiveTheme, Appearance};
use crate::ui;

/// The command modifier as keystrokes spell it on this platform.
const CMD_K: &str = if cfg!(target_os = "macos") {
    "cmd-k"
} else {
    "ctrl-k"
};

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

/// A temporary folder, removed when dropped.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("relatitor-palette-test-{}-{n}", std::process::id()));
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
    fixture_copy("basic.rl")
}

/// A copy of the fixture file `name` from `fixtures/out` in a temporary
/// folder, or None, with a message, when the fixtures are not built.
fn fixture_copy(name: &str) -> Option<(TempFolder, PathBuf)> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(name);
    if !fixture.exists() {
        let reason = format!("fixture `{name}` has not been built; run scripts/build-fixtures.sh");
        if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
            panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
        }
        eprintln!("SKIPPED: {reason}");
        return None;
    }
    let dir = TempFolder::new();
    let path = dir.0.join(name);
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    Some((dir, path))
}

/// Advances the test clock until `done`, or fails after [`PATIENCE`].
fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell, &gpui::App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if cx.update(|_, cx| done(shell.read(cx), cx)) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "{what} did not happen");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens the store at `path`, read-only, and waits until it is open.
fn open_store(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    settle(shell, cx, "the open", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() != &OpenState::Opening)
    });
    let state = shell.read_with(cx, |s, _| s.workspace().get(id).map(|d| d.state().clone()));
    assert_eq!(state, Some(OpenState::Open));
    id
}

fn press(keys: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
}

fn is_open(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    shell.read_with(cx, |s, _| s.palette().is_open())
}

fn listed(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<(PaletteItem, bool)> {
    shell.read_with(cx, |s, _| {
        s.palette()
            .listed()
            .into_iter()
            .map(|(item, enabled)| (item.clone(), enabled))
            .collect()
    })
}

fn listed_actions(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<(&'static str, bool)> {
    listed(shell, cx)
        .into_iter()
        .filter_map(|(item, enabled)| match item {
            PaletteItem::Action(id) => Some((id, enabled)),
            _ => None,
        })
        .collect()
}

fn search_focused(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    let field = shell.read_with(cx, |s, cx| s.search.focus_handle(cx));
    cx.update(|window, _| field.is_focused(window))
}

fn root_focused(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    let root = shell.read_with(cx, |s, _| s.focus_handle.clone());
    cx.update(|window, _| root.is_focused(window))
}

fn search_text(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    shell.read_with(cx, |s, cx| s.search.read(cx).text().to_owned())
}

#[gpui::test]
fn cmd_k_opens_the_palette_from_the_shell_and_escape_puts_the_focus_back(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    assert!(root_focused(&shell, cx));
    assert!(cx.debug_bounds("command-palette").is_none());
    press(CMD_K, cx);
    assert!(is_open(&shell, cx));
    assert!(search_focused(&shell, cx), "the search field is the input");
    assert!(
        cx.debug_bounds("command-palette").is_some(),
        "the panel is drawn"
    );
    // With nothing typed, actions come first.
    let first = listed(&shell, cx).first().cloned();
    assert!(
        matches!(first, Some((PaletteItem::Action(_), _))),
        "{first:?}"
    );

    // Escape closes it even with text in the field, and the focus goes back.
    cx.simulate_input("sch");
    assert_eq!(search_text(&shell, cx), "sch");
    press("escape", cx);
    assert!(!is_open(&shell, cx));
    assert!(cx.debug_bounds("command-palette").is_none());
    assert!(root_focused(&shell, cx), "the focus is back on the shell");
    assert_eq!(search_text(&shell, cx), "", "the query is cleared");
}

#[gpui::test]
fn typing_sch_and_enter_shows_the_schema_tab(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Overview
    );
    press(CMD_K, cx);
    cx.simulate_input("sch");
    let first = listed_actions(&shell, cx).first().copied();
    assert_eq!(first, Some(("shell.show_schema", true)));
    press("enter", cx);
    assert!(!is_open(&shell, cx));
    assert_eq!(
        shell.read_with(cx, |s, _| (s.route().scope(), s.route().tab())),
        (Scope::Database, DatabaseTab::Schema)
    );
    assert!(root_focused(&shell, cx));
}

#[gpui::test]
fn up_and_down_move_the_selection_and_a_click_picks(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    press(CMD_K, cx);
    let selected = |cx: &mut VisualTestContext| shell.read_with(cx, |s, _| s.palette().selected());
    assert_eq!(selected(cx), 0);
    press("down", cx);
    press("down", cx);
    assert_eq!(selected(cx), 2);
    press("up", cx);
    assert_eq!(selected(cx), 1);
    for _ in 0..5 {
        press("up", cx);
    }
    assert_eq!(selected(cx), 0, "the selection stops at the top");

    cx.simulate_input("settings");
    let first = listed_actions(&shell, cx).first().copied();
    assert_eq!(first, Some(("shell.show_settings", true)));
    let row = cx
        .debug_bounds("palette-row-0")
        .expect("the first row is drawn");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(!is_open(&shell, cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().scope()),
        Scope::Settings
    );
}

#[gpui::test]
fn a_click_on_the_search_field_opens_it_and_a_click_outside_closes_it(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    let bar = cx.debug_bounds("title-bar").expect("the title bar");
    cx.simulate_click(bar.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(is_open(&shell, cx));
    assert!(search_focused(&shell, cx));
    // The status bar is outside the panel.
    let status = cx.debug_bounds("status-bar").expect("the status bar");
    cx.simulate_click(status.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(!is_open(&shell, cx));
    assert!(root_focused(&shell, cx));
}

#[gpui::test]
fn an_action_no_handler_takes_from_the_focus_is_greyed_and_does_nothing(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    // No database: nothing on the focus path handles Explain.
    press(CMD_K, cx);
    cx.simulate_input("explain");
    let explain = listed_actions(&shell, cx)
        .into_iter()
        .find(|(id, _)| *id == "query.explain");
    assert_eq!(explain, Some(("query.explain", false)));
    let first = listed_actions(&shell, cx).first().copied();
    assert_eq!(first, Some(("query.explain", false)));
    press("enter", cx);
    assert!(is_open(&shell, cx), "a greyed row is not picked");
    // The shell's own actions are not greyed.
    press("escape", cx);
    press(CMD_K, cx);
    let actions = listed_actions(&shell, cx);
    assert!(actions.contains(&("shell.show_query", true)));
    assert!(actions.contains(&("app.theme_light", true)));
}

#[gpui::test]
fn the_theme_actions_switch_the_theme(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    assert_eq!(cx.update(|_, cx| cx.theme().appearance), Appearance::Dark);
    press(CMD_K, cx);
    cx.simulate_input("light");
    let first = listed_actions(&shell, cx).first().copied();
    assert_eq!(first, Some(("app.theme_light", true)));
    press("enter", cx);
    assert_eq!(cx.update(|_, cx| cx.theme().appearance), Appearance::Light);
    assert_eq!(
        cx.update(|_, cx| cx.global::<theme::ThemeState>().choice()),
        ThemeChoice::Light
    );
    cx.dispatch_action(UseDarkTheme);
    cx.run_until_parked();
    assert_eq!(cx.update(|_, cx| cx.theme().appearance), Appearance::Dark);
    cx.dispatch_action(UseAutoTheme);
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| cx.global::<theme::ThemeState>().choice()),
        ThemeChoice::Auto
    );
}

/// Issue #36, first criterion, and the registry check: on the Query tab the
/// palette lists every action the registry enables there, whatever issue
/// registered it, with the tab switches, Run, Explain and the themes among them.
#[gpui::test]
fn the_palette_lists_every_action_the_registry_enables(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    cx.run_until_parked();
    press(CMD_K, cx);
    let listed: HashSet<&str> = listed_actions(&shell, cx)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let enabled: HashSet<&str> = shell.read_with(cx, |s, _| {
        registry()
            .enabled_in(s.route())
            .map(|entry| entry.id)
            .filter(|id| *id != items::OPEN_ID)
            .collect()
    });
    assert_eq!(listed, enabled);
    // On Query every action is enabled (registry::tests).
    assert_eq!(listed.len(), registry().all().len() - 1);
    for id in [
        "shell.show_overview",
        "shell.show_query",
        "shell.show_ask",
        "shell.show_explore",
        "shell.show_ontology",
        "shell.show_schema",
        "shell.show_operate",
        "query.run",
        "query.explain",
        "app.theme_auto",
        "app.theme_dark",
        "app.theme_light",
        "database.open",
        "app.show_shortcuts",
        "app.quit",
        // Registered by other issues' providers and listed with no change
        // here: the graph's Expand neighbours (#33) and the sidebar's Save
        // (#34).
        "graph.expand",
        "saved_query.save",
    ] {
        assert!(listed.contains(id), "{id} is not in the palette");
    }
}

#[gpui::test]
fn show_shortcuts_opens_settings_on_the_shortcuts(cx: &mut TestAppContext) {
    let (shell, cx) = open_shell(cx);
    press(CMD_K, cx);
    cx.simulate_input("shortcuts");
    let first = listed_actions(&shell, cx).first().copied();
    assert_eq!(first, Some(("app.show_shortcuts", true)));
    press("enter", cx);
    // The scroll is applied while the next frame is drawn.
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().scope()),
        Scope::Settings
    );
    // Scrolled as far as it goes toward the section: its heading is in the
    // upper half of the page, not below the fold.
    let section = cx.debug_bounds("shortcuts").expect("the shortcuts section");
    let body = shell.read_with(cx, |s, _| s.palette.settings_scroll().bounds());
    let scrolled = shell.read_with(cx, |s, _| s.palette.settings_scroll().offset().y);
    assert!(scrolled < px(0.), "the page scrolled");
    assert!(
        section.top() >= body.top() && section.top() < body.top() + body.size.height / 2.,
        "{section:?} is not near the top of {body:?}"
    );
}

#[gpui::test]
fn databases_and_recents_are_listed_and_picked(cx: &mut TestAppContext) {
    let (Some((_a, first)), Some((_b, second)), Some((_c, recent))) =
        (basic_copy(), basic_copy(), basic_copy())
    else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let one = open_store(&shell, &first, cx);
    let two = open_store(&shell, &second, cx);
    shell.update(cx, |s, cx| {
        s.activate_database(one, cx);
        s.recents = vec![recent.clone(), first.clone()];
    });
    cx.run_until_parked();

    press(CMD_K, cx);
    let items: Vec<_> = listed(&shell, cx)
        .into_iter()
        .map(|(item, _)| item)
        .collect();
    assert!(items.contains(&PaletteItem::Database(one)));
    assert!(items.contains(&PaletteItem::Database(two)));
    assert!(items.contains(&PaletteItem::Recent(recent.clone())));
    assert!(
        !items.contains(&PaletteItem::Recent(first.clone())),
        "a recent already open is listed once, as a database"
    );

    // Pick the second database by its row.
    let row = shell.read_with(cx, |s, _| {
        s.palette()
            .listed()
            .iter()
            .position(|(item, _)| **item == PaletteItem::Database(two))
    });
    shell.update_in(cx, |s, window, cx| s.choose_palette(row, window, cx));
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.workspace().active_id()),
        Some(two)
    );

    // Pick the recent: it opens, read-only.
    press(CMD_K, cx);
    let row = shell.read_with(cx, |s, _| {
        s.palette()
            .listed()
            .iter()
            .position(|(item, _)| **item == PaletteItem::Recent(recent.clone()))
    });
    shell.update_in(cx, |s, window, cx| s.choose_palette(row, window, cx));
    settle(&shell, cx, "the recent opens", |s, _| {
        s.workspace().len() == 3
            && s.workspace()
                .active()
                .is_some_and(|db| db.state() == &OpenState::Open)
    });
    let active = shell.read_with(cx, |s, _| {
        s.workspace()
            .active()
            .map(|db| db.database().path().to_path_buf())
    });
    assert_eq!(active, Some(recent));
}

#[gpui::test]
fn the_palette_opens_from_the_editor_and_runs_there(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_store(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    cx.run_until_parked();
    let editor = shell.read_with(cx, |s, _| s.query.get(id).map(|tab| tab.editor.clone()));
    let editor = editor.expect("showing Query makes the tab");
    editor.update(cx, |e, cx| e.set_text("RETURN 1 AS one", cx));
    let focus = editor.read_with(cx, |e, cx| e.focus_handle(cx));
    cx.update(|window, cx| window.focus(&focus, cx));
    cx.run_until_parked();

    press(CMD_K, cx);
    assert!(is_open(&shell, cx), "⌘K opens the palette from the editor");
    let actions = listed_actions(&shell, cx);
    assert!(actions.contains(&("query.run", true)));
    assert!(
        actions.contains(&("query.explain", true)),
        "Explain reaches the Query tab"
    );
    press("escape", cx);
    assert!(
        cx.update(|window, _| focus.is_focused(window)),
        "the focus goes back to the editor"
    );

    // Run, picked in the palette, runs the editor's statement.
    press(CMD_K, cx);
    cx.simulate_input("run");
    let first = listed_actions(&shell, cx).first().copied();
    assert_eq!(first, Some(("query.run", true)));
    press("enter", cx);
    settle(&shell, cx, "the statement runs", |s, _| {
        matches!(
            s.workspace().get(id).map(|db| db.result()),
            Some(relatitor_core::shell::ResultSlot::Ready(_))
        )
    });
    assert!(cx.update(|window, _| focus.is_focused(window)));
}

/// The Shell-root fallback: Run from the palette while the focus is on the
/// shell, not the editor, still runs the Query tab's statement.
#[gpui::test]
fn run_from_the_shell_root_runs_the_query_tab(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_store(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    cx.run_until_parked();
    let editor = shell.read_with(cx, |s, _| s.query.get(id).map(|tab| tab.editor.clone()));
    editor
        .expect("the Query tab")
        .update(cx, |e, cx| e.set_text("RETURN 2 AS two", cx));
    let root = shell.read_with(cx, |s, _| s.focus_handle.clone());
    cx.update(|window, cx| window.focus(&root, cx));
    cx.dispatch_action(crate::ui::code_editor::RunStatement);
    settle(&shell, cx, "the statement runs", |s, _| {
        matches!(
            s.workspace().get(id).map(|db| db.result()),
            Some(relatitor_core::shell::ResultSlot::Ready(_))
        )
    });
}

/// Issue #198: `overview.reload` with the shell's root focused reloads the
/// Overview of the database showing.
#[gpui::test]
fn overview_reload_works_from_the_shell_root(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_store(&shell, &path, cx);
    let loaded = move |s: &Shell, cx: &gpui::App| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.catalog().is_loaded())
            && s.overview.get(id).is_some_and(|tab| !tab.is_busy(cx))
    };
    settle(&shell, cx, "the Overview loads", loaded);
    // Forget the catalog, on another tab: only a reload reads it again, since
    // the Overview has loaded for this session.
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Query, cx);
        if let Some(db) = s.route.workspace_mut().get_mut(id) {
            db.set_catalog(relatitor_core::catalog::CatalogState::NotRead);
        }
    });
    let root = shell.read_with(cx, |s, _| s.focus_handle.clone());
    cx.update(|window, cx| window.focus(&root, cx));
    for _ in 0..3 {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
    }
    let forgotten = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| !db.catalog().is_loaded())
    });
    assert!(forgotten, "nothing reads the catalog again by itself");
    cx.dispatch_action(super::super::tabs::OverviewReload);
    settle(&shell, cx, "the reload", loaded);
}

// The Nodes group (issue #53).

/// A statement that runs until it is stopped, to hold the session's thread
/// while a search waits behind it: the same as in the query runner's tests.
const ENDLESS: &str = "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

/// Opens the fixture file `name` and waits until its catalog is loaded.
fn open_loaded<'a>(
    name: &str,
    cx: &'a mut TestAppContext,
) -> Option<(
    TempFolder,
    Entity<Shell>,
    &'a mut VisualTestContext,
    DatabaseId,
)> {
    let (dir, path) = fixture_copy(name)?;
    let (shell, cx) = open_shell(cx);
    let id = open_store(&shell, &path, cx);
    settle(&shell, cx, "the catalog loads", move |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.catalog().is_loaded())
    });
    Some((dir, shell, cx, id))
}

/// Holds database `id`'s session with a statement that runs until cancelled.
fn block_session(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> relatitor_core::session::Pending<relatitor_core::result::ResultSet> {
    let blocker = shell.read_with(cx, |s, _| {
        let session = s.workspace().get(id).and_then(|db| db.session()).unwrap();
        let options = relatitor_core::session::RunOptions {
            timeout: Some(Duration::from_secs(60)),
            safe_mode: None,
            ..Default::default()
        };
        session.run(ENDLESS, relatitor_core::session::Params::new(), options)
    });
    // Let the session's thread take it up.
    std::thread::sleep(Duration::from_millis(50));
    blocker
}

fn node_search_settled(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| shell.read(cx).palette().node_search().is_settled(cx))
}

fn runner_busy(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| {
        shell
            .read(cx)
            .palette()
            .node_search()
            .runner()
            .is_some_and(|runner| runner.read(cx).is_busy())
    })
}

fn started(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> usize {
    shell.read_with(cx, |s, _| s.palette().node_search().started())
}

fn node_rows(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<NodeRow> {
    shell.read_with(cx, |s, _| s.palette().node_rows().to_vec())
}

/// The row index, past the listed entries, of the first node row that
/// `find` accepts.
fn node_row_index(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    find: impl Fn(&NodeRow) -> bool,
) -> Option<usize> {
    shell.read_with(cx, |s, _| {
        let at = s.palette().node_rows().iter().position(find)?;
        Some(s.palette().listed().len() + at)
    })
}

/// Types `text` one character at a time, without moving the clock.
fn type_quickly(text: &str, cx: &mut VisualTestContext) {
    for c in text.chars() {
        cx.simulate_input(&c.to_string());
        cx.run_until_parked();
    }
}

#[gpui::test]
fn typing_fast_arms_one_timer_and_the_fallback_shows_its_notice(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_loaded("basic.rl", cx) else {
        return;
    };
    press(CMD_K, cx);
    type_quickly("lisb", cx);
    assert!(shell.read_with(cx, |s, _| s.palette().node_search().is_armed()));
    assert_eq!(started(&shell, cx), 0, "typing starts no search");
    cx.executor()
        .advance_clock(SEARCH_DEBOUNCE - Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(started(&shell, cx), 0, "not before the wait is over");
    cx.executor().advance_clock(Duration::from_millis(2));
    cx.run_until_parked();
    assert_eq!(started(&shell, cx), 1, "one search for the last text");
    settle(&shell, cx, "the search ends", |s, cx| {
        s.palette().node_search().is_settled(cx)
    });
    assert_eq!(started(&shell, cx), 1);
    let outcome = shell.read_with(cx, |s, _| s.palette().node_search().outcome().cloned());
    let outcome = outcome.expect("an outcome");
    assert!(outcome.fallback, "basic has no fulltext index");
    assert_eq!(outcome.hits.len(), 1);
    assert_eq!(outcome.hits[0].caption, "Lisbon");

    // The group: its heading, the fallback notice, the label, the hit, the
    // pin row.
    let rows = node_rows(&shell, cx);
    assert_eq!(rows[0], NodeRow::Heading { searching: false });
    assert!(
        rows.iter().any(|row| matches!(
            row,
            NodeRow::Notice { warning: true, text } if text == FALLBACK_NOTICE
        )),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|row| matches!(row, NodeRow::Label { label, .. } if label == "City"))
    );
    let pin = rows
        .iter()
        .find_map(|row| match row {
            NodeRow::Pin { filter, words, .. } => Some((filter.clone(), words.clone())),
            _ => None,
        })
        .expect("a pin row");
    assert_eq!(pin.0.property.as_deref(), Some("name"));
    assert_eq!(pin.0.index, None);
    assert_eq!(pin.1, "Filter Explore by ‘lisb’ on City");
    assert!(
        cx.debug_bounds("command-palette").is_some(),
        "the panel draws the group"
    );

    // Down reaches the hit, skipping the heading, the notice and the label.
    let hit_row =
        node_row_index(&shell, cx, |row| matches!(row, NodeRow::Hit { .. })).expect("a hit row");
    let listed = shell.read_with(cx, |s, _| s.palette().listed().len());
    for _ in 0..listed {
        press("down", cx);
    }
    assert_eq!(shell.read_with(cx, |s, _| s.palette().selected()), hit_row);

    // Choosing the hit selects the node and closes the palette.
    let node = outcome.hits[0].element_id();
    press("enter", cx);
    assert!(!is_open(&shell, cx));
    let selection = shell.read_with(cx, |s, _| {
        s.workspace().get(id).and_then(|db| db.selection().cloned())
    });
    assert_eq!(selection, Some(Selected::Node(node)));
    // It opens on the Explore tab's Graph lens, on the hit's label (#420).
    assert_eq!(
        shell.read_with(cx, |s, _| (
            s.route().tab(),
            s.explore_frame(id).map(|f| f.lens),
            s.explore_frame(id)
                .and_then(|f| f.filter.as_ref())
                .map(|f| f.label.clone())
        )),
        (
            DatabaseTab::Explore,
            Some(relatitor_core::settings::Lens::Graph),
            Some("City".to_owned())
        )
    );
    assert_eq!(
        shell.read_with(cx, |s, _| s.palette().node_search().started()),
        0,
        "closing forgets the search"
    );
}

#[gpui::test]
fn more_typing_while_a_search_runs_never_starts_a_second(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_loaded("basic.rl", cx) else {
        return;
    };
    let blocker = block_session(&shell, id, cx);
    press(CMD_K, cx);
    type_quickly("lisb", cx);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    cx.run_until_parked();
    assert_eq!(started(&shell, cx), 1);
    assert!(
        runner_busy(&shell, cx),
        "the search waits behind the blocker"
    );
    assert!(
        node_rows(&shell, cx).contains(&NodeRow::Heading { searching: true }),
        "the group says it is searching"
    );

    // More text while it runs: the running search is stopped, and only the
    // newest text waits. No second search starts.
    for more in ["o", "n"] {
        type_quickly(more, cx);
        cx.executor().advance_clock(SEARCH_DEBOUNCE);
        cx.run_until_parked();
        assert_eq!(started(&shell, cx), 1, "never a second search");
        assert!(runner_busy(&shell, cx));
    }
    let pending = shell.read_with(cx, |s, _| {
        s.palette().node_search().pending().map(str::to_owned)
    });
    assert_eq!(pending.as_deref(), Some("lisbon"), "only the newest text");

    // The blocker ends; the stopped search ends; the pending one runs.
    blocker.cancel();
    settle(&shell, cx, "the pending search ends", |s, cx| {
        s.palette().node_search().is_settled(cx)
    });
    assert_eq!(started(&shell, cx), 2);
    let shown = shell.read_with(cx, |s, _| {
        s.palette().node_search().shown_for().map(str::to_owned)
    });
    assert_eq!(shown.as_deref(), Some("lisbon"));
    let items = shell.read_with(cx, |s, _| s.palette().node_items());
    assert_eq!(items.len(), 1);
    assert!(
        matches!(&items[0], PaletteItem::Node { db, label, .. } if *db == id && label == "City")
    );
}

#[gpui::test]
fn closing_the_palette_stops_the_search(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_loaded("basic.rl", cx) else {
        return;
    };
    let blocker = block_session(&shell, id, cx);
    press(CMD_K, cx);
    type_quickly("lisb", cx);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    cx.run_until_parked();
    let runner = shell
        .read_with(cx, |s, _| s.palette().node_search().runner().cloned())
        .expect("a runner");
    assert!(runner.read_with(cx, |r, _| r.is_busy()));

    press("escape", cx);
    assert!(!is_open(&shell, cx));
    assert!(
        shell.read_with(cx, |s, _| s.palette().node_search().runner().is_none()),
        "the palette lets go of its runner"
    );
    assert!(node_search_settled(&shell, cx));
    assert!(matches!(
        runner.read_with(cx, |r, _| r.state().clone()),
        crate::query_runner::RunState::Stopping { .. }
    ));
    blocker.cancel();
    let started_at = Instant::now();
    while runner.read_with(cx, |r, _| r.is_busy()) {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        assert!(started_at.elapsed() < PATIENCE, "the search did not stop");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        runner.read_with(cx, |r, _| r.state().clone()),
        crate::query_runner::RunState::Cancelled
    );
    // A text typed after closing searches nothing: the palette is closed.
    assert_eq!(started(&shell, cx), 0);
}

#[gpui::test]
fn the_vectors_fulltext_index_lists_hits_by_label_and_pins_a_filter(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_loaded("vectors.rl", cx) else {
        return;
    };
    press(CMD_K, cx);
    type_quickly("oceans", cx);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    settle(&shell, cx, "the search ends", |s, cx| {
        s.palette().node_search().is_settled(cx) && s.palette().node_search().outcome().is_some()
    });
    let outcome = shell
        .read_with(cx, |s, _| s.palette().node_search().outcome().cloned())
        .expect("an outcome");
    assert!(!outcome.fallback);
    assert_eq!(outcome.hits.len(), 6);
    assert!(outcome.hits.iter().all(|h| h.score.is_some()));
    let rows = node_rows(&shell, cx);
    assert!(
        !rows.iter().any(|row| matches!(row, NodeRow::Notice { .. })),
        "no fallback notice: {rows:?}"
    );
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(row, NodeRow::Hit { .. }))
            .count(),
        6
    );

    // Pin the search as the Explore tab's text filter.
    let pin =
        node_row_index(&shell, cx, |row| matches!(row, NodeRow::Pin { .. })).expect("a pin row");
    shell.update_in(cx, |s, window, cx| s.choose_palette(Some(pin), window, cx));
    cx.run_until_parked();
    assert!(!is_open(&shell, cx));
    let (tab, filter) = shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        (db.tab(), db.explore().frame.filter.clone())
    });
    assert_eq!(tab, DatabaseTab::Explore);
    let filter = filter.expect("a filter");
    assert_eq!(filter.label, "Item");
    let text = filter.text.expect("a text match");
    assert_eq!(text.index.as_deref(), Some("item_text"));
    assert_eq!(text.text, relatitor_core::search::fulltext_query("oceans"));
}

/// Issue #453: the palette's pin row must drop an extra search hit even
/// while the Graph lens is hidden and cannot notice the label change.
#[gpui::test]
fn pinning_a_search_on_another_label_drops_the_hits_node(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_explore_at_root("lens.rl", cx) else {
        return;
    };
    let settled = |s: &Shell, cx: &gpui::App| s.explore_lens_settled(id, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle(&shell, cx, "the Member sample", settled);

    // Search for a fixture member outside the sample, whatever its order.
    let name = shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        let graph = db.graph(DatabaseTab::Explore).unwrap();
        assert_eq!(graph.nodes().len(), 1_000);
        let shown: HashSet<_> = graph.nodes().iter().map(|n| n.caption.as_str()).collect();
        (0..2_000)
            .rev()
            .map(|i| format!("Member {i}"))
            .find(|name| !shown.contains(name.as_str()))
            .expect("a Member outside the sample")
    });
    press(CMD_K, cx);
    type_quickly(&name, cx);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    settle(&shell, cx, "the Member search", |s, cx| {
        s.palette().node_search().is_settled(cx)
    });
    let hit = node_row_index(&shell, cx, |row| matches!(row, NodeRow::Hit { .. })).expect("a hit");
    shell.update_in(cx, |s, window, cx| s.choose_palette(Some(hit), window, cx));
    settle(&shell, cx, "the sample with the hit", settled);
    assert!(shell.read_with(cx, |s, _| s.explore_graph_added(id)));

    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    shell.update(cx, |s, cx| {
        let filter = relatitor_core::search::contains_match("Lisbon", "name");
        s.pin_search_filter(id, "City", filter, cx);
        let frame = s.explore_frame(id).unwrap();
        assert_eq!(frame.filter.as_ref().unwrap().label, "City");
    });
    settle(&shell, cx, "the City page", settled);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Graph, cx)));
    settle(&shell, cx, "the plain Member sample", settled);
    shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        let graph = db.graph(DatabaseTab::Explore).unwrap();
        assert_eq!(graph.nodes().len(), 1_000);
        assert!(!s.explore_graph_added(id));
        assert!(graph.nodes().iter().all(|n| n.caption != name));
    });
}

// The Explore tab's actions from the shell's root (issue #395).

/// Opens the fixture file `name` on the Explore tab, waits until its type
/// profile has been read, and puts the focus on the shell's root, outside
/// the tab.
fn open_explore_at_root<'a>(
    name: &str,
    cx: &'a mut TestAppContext,
) -> Option<(
    TempFolder,
    Entity<Shell>,
    &'a mut VisualTestContext,
    DatabaseId,
)> {
    let (dir, path) = fixture_copy(name)?;
    let (shell, cx) = open_shell(cx);
    let id = open_store(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Explore, cx));
    // The tab reads the profile from its render, so redraw while waiting.
    let started = Instant::now();
    while !shell.read_with(cx, |s, _| s.explore_profile_settled(id)) {
        assert!(
            started.elapsed() < PATIENCE,
            "the type profile was not read"
        );
        cx.executor().advance_clock(POLL_INTERVAL);
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    focus_root(&shell, cx);
    Some((dir, shell, cx, id))
}

/// Puts the focus on the shell's root.
fn focus_root(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    let root = shell.read_with(cx, |s, _| s.focus_handle.clone());
    cx.update(|window, cx| window.focus(&root, cx));
    cx.run_until_parked();
    assert!(root_focused(shell, cx));
}

fn explore_lens(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Lens {
    shell.read_with(cx, |s, _| s.explore_frame(id).expect("a frame").lens)
}

#[gpui::test]
fn explore_show_cypher_works_from_the_shell_root(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_explore_at_root("typed.rl", cx) else {
        return;
    };
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    focus_root(&shell, cx);
    assert!(cx.debug_bounds("explore-cypher-popover").is_none());
    cx.dispatch_action(super::super::tabs::ExploreShowCypher);
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("explore-cypher-popover").is_some(),
        "Show Cypher is open"
    );
}

#[gpui::test]
fn explore_clear_filter_works_from_the_shell_root(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_explore_at_root("typed.rl", cx) else {
        return;
    };
    shell
        .update(cx, |s, cx| {
            s.set_explore_label(id, "Event", cx);
            s.set_explore_text(id, "summary", "a", cx)
        })
        .expect("a label is chosen");
    focus_root(&shell, cx);
    let has_conditions = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().has_conditions())
    };
    assert!(has_conditions(&shell, cx));
    cx.dispatch_action(super::super::tabs::ExploreClearFilter);
    cx.run_until_parked();
    assert!(!has_conditions(&shell, cx), "the conditions are removed");
    let label = shell.read_with(cx, |s, _| {
        s.explore_frame(id)
            .and_then(|f| f.filter.as_ref())
            .map(|f| f.label.clone())
    });
    assert_eq!(label.as_deref(), Some("Event"), "the label stays");
}

#[gpui::test]
fn explore_lens_actions_work_from_the_shell_root(cx: &mut TestAppContext) {
    use super::super::tabs::{LensGraph, LensMap, LensReader, LensTable, LensTime, LensVectors};
    let Some((_dir, shell, cx, id)) = open_explore_at_root("typed.rl", cx) else {
        return;
    };
    let steps: [(Box<dyn gpui::Action>, Lens); 6] = [
        (Box::new(LensTable), Lens::Table),
        (Box::new(LensMap), Lens::Map),
        (Box::new(LensTime), Lens::Time),
        (Box::new(LensGraph), Lens::Graph),
        // `typed` has no vectors and no document shape: refused.
        (Box::new(LensVectors), Lens::Graph),
        (Box::new(LensReader), Lens::Graph),
    ];
    for (action, expected) in steps {
        let name = action.name();
        focus_root(&shell, cx);
        cx.update(|window, cx| window.dispatch_action(action, cx));
        cx.run_until_parked();
        assert_eq!(explore_lens(&shell, id, cx), expected, "{name}");
    }
}

#[gpui::test]
fn explore_vectors_lens_works_from_the_shell_root(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_explore_at_root("vectors.rl", cx) else {
        return;
    };
    cx.dispatch_action(super::super::tabs::LensVectors);
    cx.run_until_parked();
    assert_eq!(explore_lens(&shell, id, cx), Lens::Vectors);
}

#[gpui::test]
fn explore_reader_lens_works_from_the_shell_root(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_explore_at_root("document.rl", cx) else {
        return;
    };
    cx.dispatch_action(super::super::tabs::LensReader);
    cx.run_until_parked();
    assert_eq!(explore_lens(&shell, id, cx), Lens::Reader);
}

/// Off the Explore tab the root handlers do nothing, as Run does off the
/// Query tab.
#[gpui::test]
fn explore_actions_do_nothing_from_another_tab(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_explore_at_root("typed.rl", cx) else {
        return;
    };
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    focus_root(&shell, cx);
    cx.dispatch_action(super::super::tabs::LensTable);
    cx.dispatch_action(super::super::tabs::ExploreShowCypher);
    cx.run_until_parked();
    assert_eq!(explore_lens(&shell, id, cx), Lens::Graph);
    let tab = shell.read_with(cx, |s, _| s.workspace().get(id).map(|db| db.tab()));
    assert_eq!(tab, Some(DatabaseTab::Query), "the tab is unchanged");
}
