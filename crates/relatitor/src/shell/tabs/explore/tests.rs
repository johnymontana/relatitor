//! The Explore tab, headless (issue #42). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests open copies of fixtures from `fixtures/out` in a
//! temporary folder. A missing fixture skips with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::explore::filter::{Filter, TextMatch, compile};
use relatitor_core::explore::frame::{
    ChipKind, NO_DATES, NO_POINTS, NO_VECTORS, availability_in, lens_output,
};
use relatitor_core::query::param_row;
use relatitor_core::settings::{Guardrails, Lens, SettingsStore, ThemeChoice};
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, ShellLayout};

use super::filter_bar::{CHOOSE_LABEL, chip_selector};
use super::lens_arrives;
use super::state::{ExplorePopover, KEY_RECHECK, profile_run_options};
use crate::query_runner::POLL_INTERVAL;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

fn open_shell(
    choice: ThemeChoice,
    store: Option<SettingsStore>,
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
            store,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1600.), px(900.)));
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

/// Copies the store at `from` (a folder or a file) to `to`.
fn copy_store(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::copy(from, to).expect("the file copies");
        return;
    }
    std::fs::create_dir_all(to).expect("the folder is made");
    for entry in std::fs::read_dir(from).expect("a readable folder") {
        let entry = entry.expect("a folder entry");
        copy_store(&entry.path(), &to.join(entry.file_name()));
    }
}

/// A temporary folder, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of fixture `name` in a new temporary folder, and a settings folder
/// beside it, kept until the returned guard is dropped.
fn copy_of(name: &str) -> Option<(Scratch, PathBuf, PathBuf)> {
    let from = fixture(name)?;
    let dir = std::env::temp_dir().join(format!(
        "relatitor-explore-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let to = dir.join(name);
    copy_store(&from, &to);
    let settings = dir.join("settings");
    std::fs::create_dir_all(&settings).expect("a settings folder");
    Some((Scratch(dir), to, settings))
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

/// Runs the app, advancing the test clock so the runners poll and redrawing
/// so the tab prepares, until `done` holds. Fails after [`PATIENCE`].
fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell, &gpui::App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        if cx.update(|_, cx| done(shell.read(cx), cx)) {
            return;
        }
        if started.elapsed() > PATIENCE {
            panic!("{what} did not happen");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens `path` on the Explore tab and waits until it is open and its type
/// profile has been read.
fn open_explore(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(DatabaseTab::Explore, cx);
        id
    });
    settle(shell, cx, "the open", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() != &OpenState::Opening)
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.workspace().get(id).map(|d| d.state().clone())),
        Some(OpenState::Open)
    );
    settle(shell, cx, "the type profile", |s, _| {
        s.explore_profile_settled(id)
    });
    id
}

fn offered(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<Lens> {
    shell.read_with(cx, |s, _| {
        s.explore_lenses(id)
            .into_iter()
            .filter(|(_, a)| a.is_offered())
            .map(|(l, _)| l)
            .collect()
    })
}

fn lens_of(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Lens {
    shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().lens)
}

#[test]
fn every_lens_names_what_builds_it() {
    assert_eq!(
        lens_arrives(Lens::Graph),
        "The Graph lens arrives with issue #337 (M2)"
    );
    assert_eq!(
        lens_arrives(Lens::Reader),
        "The Reader lens arrives with issue #94 (M6)"
    );
}

#[test]
fn the_profile_runs_with_the_default_timeout_and_the_sessions_safe_mode() {
    let defaults = Guardrails::default();
    let session = relatitor_core::session::Session::open_snapshot(
        &relatitor_core::engine::RelateEngine,
        &relatitor_core::session::Location::Memory,
    )
    .expect("a store in memory");
    let options = profile_run_options(&session, &defaults);
    assert_eq!(options.timeout, Some(defaults.timeout()));
    assert_eq!(options.safe_mode, session.safe_mode());
    assert_eq!(options.row_limit, None);
    assert!(KEY_RECHECK >= Duration::from_secs(1));
}

/// Acceptance 1, `basic`: only Graph and Table are offered; the others are
/// drawn disabled with their reasons.
#[gpui::test]
fn basic_offers_only_graph_and_table(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    assert_eq!(offered(&shell, id, cx), [Lens::Graph, Lens::Table]);
    let row = shell.read_with(cx, |s, _| s.explore_lenses(id));
    assert_eq!(availability_in(&row, Lens::Map).reason(), Some(NO_POINTS));
    assert_eq!(availability_in(&row, Lens::Time).reason(), Some(NO_DATES));
    assert_eq!(
        availability_in(&row, Lens::Vectors).reason(),
        Some(NO_VECTORS)
    );
    // Disabled, not hidden.
    for tab in [
        "tab-Graph",
        "tab-Table",
        "tab-Map",
        "tab-Time",
        "tab-Vectors",
        "tab-Reader",
    ] {
        assert!(drawn(tab, cx), "{tab}");
    }
    assert!(!drawn("explore-checking", cx));
    // A disabled lens cannot be picked.
    click("tab-Map", cx);
    assert_eq!(lens_of(&shell, id, cx), Lens::Graph);
    assert!(!shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    // An offered one can.
    click("tab-Table", cx);
    assert_eq!(lens_of(&shell, id, cx), Lens::Table);
    assert!(drawn("explore-lens-body", cx));
}

/// Acceptance 1, `typed`: Map and Time are offered too.
#[gpui::test]
fn typed_adds_map_and_time(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    assert_eq!(
        offered(&shell, id, cx),
        [Lens::Graph, Lens::Table, Lens::Map, Lens::Time]
    );
    click("tab-Map", cx);
    assert_eq!(lens_of(&shell, id, cx), Lens::Map);
}

/// The label pill, the chips and Clear.
#[gpui::test]
fn removing_a_chip_changes_the_filter(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    assert!(drawn("explore-label-pill", cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().filter.clone()),
        None,
        "{CHOOSE_LABEL}"
    );
    // The pill lists the catalog's labels.
    click("explore-label-pill", cx);
    assert!(drawn("explore-label-list", cx));
    shell.update(cx, |s, cx| s.set_explore_label(id, "Person", cx));
    cx.run_until_parked();
    assert!(!drawn("explore-label-list", cx));
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "person 0", cx))
        .expect("a label is chosen");
    cx.run_until_parked();
    let (chip, remove) = chip_selector(ChipKind::Text);
    assert!(drawn(chip, cx));
    assert!(drawn("explore-clear", cx));
    click(remove, cx);
    let filter = shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().filter.clone());
    assert_eq!(filter, Some(Filter::label("Person")));
    assert!(!drawn(chip, cx));
    assert!(!drawn("explore-clear", cx));

    // Clear removes every condition and keeps the label.
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "x", cx))
        .unwrap();
    cx.run_until_parked();
    click("explore-clear", cx);
    let filter = shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().filter.clone());
    assert_eq!(filter, Some(Filter::label("Person")));
}

/// Acceptance 2: Show Cypher shows what the filter compiler produced, and
/// Open in Query loads it with its parameters, running nothing.
#[gpui::test]
fn show_cypher_matches_the_compiler_and_opens_in_query(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    // Before a label, Show Cypher has nothing to compile.
    click("explore-show-cypher", cx);
    assert!(drawn("explore-cypher-popover", cx));
    assert!(!drawn("explore-cypher-statement", cx));
    shell.update(cx, |s, cx| s.close_explore_popover(id, cx));

    shell.update(cx, |s, cx| s.set_explore_label(id, "Person", cx));
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "person 0", cx))
        .unwrap();
    cx.run_until_parked();
    let expected = {
        let mut filter = Filter::label("Person");
        filter.text = Some(TextMatch {
            text: "person 0".into(),
            property: Some("name".into()),
            index: None,
        });
        compile(&filter, &lens_output(Lens::Graph)).unwrap()
    };
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("it compiles");
    assert_eq!(shown, expected);
    cx.run_until_parked();
    assert!(drawn("explore-cypher-statement", cx));
    assert!(drawn("explore-cypher-params", cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.explore.get(id).unwrap().popover),
        Some(ExplorePopover::Cypher)
    );

    click("explore-cypher-open-in-query", cx);
    let (tab, text, rows) = shell.read_with(cx, |s, cx| {
        let query = s.query.get(id).expect("the Query tab is made");
        (
            s.route().tab(),
            query.editor.read(cx).text().to_owned(),
            query.params.to_rows(cx),
        )
    });
    assert_eq!(tab, DatabaseTab::Query);
    assert_eq!(text, expected.statement);
    for (name, value) in &expected.params {
        assert!(rows.contains(&param_row(name, value)), "${name}");
    }
    assert_eq!(rows.len(), expected.params.len());
    assert!(shell.read_with(cx, |s, cx| !s.query.get(id).unwrap().is_busy(cx)));
}

#[gpui::test]
fn a_filter_that_does_not_compile_shows_why(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Person", cx));
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "", "ada", cx))
        .unwrap();
    let shown = shell.update(cx, |s, cx| s.open_show_cypher(id, cx));
    assert!(matches!(shown, Some(Err(_))));
    cx.run_until_parked();
    assert!(drawn("explore-cypher-error", cx));
    assert!(!drawn("explore-cypher-open-in-query", cx));
}

/// The lens picked is saved, and comes back after a restart once it is
/// offered.
#[gpui::test]
fn the_last_lens_comes_back_after_a_restart(cx: &mut TestAppContext) {
    let Some((_dir, path, settings)) = copy_of("typed") else {
        return;
    };
    let key = {
        let store = SettingsStore::at(&settings);
        let mut app = cx.clone();
        let (shell, cx) = open_shell(ThemeChoice::Dark, Some(store.clone()), &mut app);
        let id = open_explore(&shell, &path, cx);
        settle(&shell, cx, "the preferences", |s, _| {
            s.workspace()
                .get(id)
                .is_some_and(|db| db.label_colours().is_some())
        });
        assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Time, cx)));
        let key = shell.read_with(cx, |s, _| {
            crate::shell::style::identity(s.workspace().get(id).unwrap())
        });
        store.flush().expect("the lens is saved");
        shell.update(cx, |s, cx| s.close_database(id, cx));
        cx.run_until_parked();
        key
    };
    let saved = SettingsStore::at(&settings).load_database(&key).unwrap();
    assert_eq!(saved.lenses.last_lens, Some(Lens::Time));

    let mut app = cx.clone();
    let (shell, cx) = open_shell(
        ThemeChoice::Dark,
        Some(SettingsStore::at(&settings)),
        &mut app,
    );
    let id = open_explore(&shell, &path, cx);
    settle(&shell, cx, "the saved lens", |s, _| {
        s.explore_frame(id).is_some_and(|f| f.lens == Lens::Time)
    });
    assert!(
        availability_in(
            &shell.read_with(cx, |s, _| s.explore_lenses(id)),
            Lens::Time
        )
        .is_offered()
    );
}

/// A saved lens the data does not support is passed over: Graph shows.
#[gpui::test]
fn a_saved_lens_not_offered_is_passed_over(cx: &mut TestAppContext) {
    let Some((_dir, path, settings)) = copy_of("basic") else {
        return;
    };
    let store = SettingsStore::at(&settings);
    let key = relatitor_core::query::history::store_identity(&DatabaseRef::from_path(&path));
    let mut prefs = relatitor_core::settings::DatabasePreferences::default();
    prefs.lenses.last_lens = Some(Lens::Map);
    store.save_database(&key, &prefs);
    store.flush().unwrap();
    let (shell, cx) = open_shell(ThemeChoice::Dark, Some(SettingsStore::at(&settings)), cx);
    let id = open_explore(&shell, &path, cx);
    settle(&shell, cx, "the saved lens is settled", |s, _| {
        s.explore.get(id).is_some_and(|tab| tab.restored)
    });
    assert_eq!(lens_of(&shell, id, cx), Lens::Graph);
}

/// The frame lives with the database: closing it drops the tab's state.
#[gpui::test]
fn closing_the_database_drops_the_explore_state(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    assert!(shell.read_with(cx, |s, _| s.explore.get(id).is_some()));
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.explore.get(id).is_none()));
}
