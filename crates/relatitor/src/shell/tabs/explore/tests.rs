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
    ChipKind, NO_POINTS, NO_VECTORS, availability_in, lens_output,
};
use relatitor_core::query::param_row;
use relatitor_core::settings::{Guardrails, Lens, SettingsStore, ThemeChoice};
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, ShellLayout};

use super::filter_bar::{CHOOSE_LABEL, chip_selector};
use super::lens_arrives;
use super::state::{ExplorePopover, KEY_RECHECK};
use crate::query_runner::POLL_INTERVAL;
use crate::shell::tabs::profile_run_options;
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
    // Tests run in parallel, and the clock can give two of them the same
    // time: the counter keeps their folders apart.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let from = fixture(name)?;
    let dir = std::env::temp_dir().join(format!(
        "relatitor-explore-{name}-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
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
    let options = profile_run_options(&defaults);
    assert_eq!(options.timeout, Some(defaults.timeout()));
    assert_eq!(options.safe_mode, None);
    assert_eq!(options.row_limit, None);
    assert!(KEY_RECHECK >= Duration::from_secs(1));
}

/// Acceptance 1, `basic`: only Graph and Table are offered, and Time for
/// `Company.founded`, integer years (issue #336); the others are drawn
/// disabled with their reasons.
#[gpui::test]
fn basic_offers_only_graph_and_table(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    assert_eq!(
        offered(&shell, id, cx),
        [Lens::Graph, Lens::Table, Lens::Time]
    );
    let row = shell.read_with(cx, |s, _| s.explore_lenses(id));
    assert_eq!(availability_in(&row, Lens::Map).reason(), Some(NO_POINTS));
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
            crate::shell::preferences::identity(s.workspace().get(id).unwrap())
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

/// Waits until the lens showing has read for the filter as it is.
fn settle_lens(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext, what: &str) {
    settle(shell, cx, what, |s, cx| s.explore_lens_settled(id, cx));
}

fn graph_counts(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<super::graph::Counts> {
    shell.read_with(cx, |s, _| s.explore.get(id).and_then(|t| t.graph.counts()))
}

fn table_page_at(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<super::table::PageAt> {
    shell.read_with(cx, |s, _| s.explore.get(id).and_then(|t| t.table.page()))
}

fn explore_nodes(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> usize {
    shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Explore))
            .map_or(0, |m| m.nodes().len())
    })
}

/// The id of the node in row `n` of the Table lens's page.
fn table_node(
    shell: &Entity<Shell>,
    id: DatabaseId,
    n: usize,
    cx: &mut VisualTestContext,
) -> String {
    shell.read_with(cx, |s, cx| {
        s.explore
            .get(id)
            .and_then(|t| t.table.table())
            .and_then(|t| t.read(cx).node_id_at(n))
            .expect("the page has that row")
    })
}

/// Issue #337: with no label, each lens says to choose one.
#[gpui::test]
fn with_no_label_the_lenses_ask_for_one(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    assert!(drawn("explore-choose-label", cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    cx.run_until_parked();
    assert!(drawn("explore-choose-label", cx));
    assert!(!drawn("explore-lens-placeholder", cx));
    // The Map lens (issue #49) draws its own body, not the placeholder of a
    // lens that is not built.
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    cx.run_until_parked();
    assert!(drawn("explore-lens-body", cx));
    assert!(!drawn("explore-lens-placeholder", cx));
}

/// Acceptance: a filter set in one lens is active in the others. The label
/// set on the Graph lens is what the Table lens reads when it shows.
#[gpui::test]
fn a_filter_set_on_the_graph_lens_is_active_in_the_table_lens(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    assert_eq!(lens_of(&shell, id, cx), Lens::Graph);
    shell.update(cx, |s, cx| s.set_explore_label(id, "City", cx));
    settle_lens(&shell, id, cx, "the City sample");
    assert_eq!(
        graph_counts(&shell, id, cx),
        Some(super::graph::Counts {
            nodes: 12,
            relationships: 14,
            total: Some(12),
        })
    );
    assert_eq!(explore_nodes(&shell, id, cx), 12);
    // Every node shown, so no cap line; no surface here, so its empty state.
    assert!(!drawn("explore-graph-cap", cx));
    assert!(drawn("explore-graph-no-surface", cx));
    assert!(shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().draws_graph()));

    // The Table lens draws no graph surface.
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    assert!(!shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().draws_graph()));
    settle_lens(&shell, id, cx, "the City page");
    let filter = shell.read_with(cx, |s, _| {
        s.explore_frame(id).unwrap().filter.clone().unwrap()
    });
    assert_eq!(filter, Filter::label("City"));
    let ran = shell.read_with(cx, |s, _| {
        s.explore.get(id).unwrap().table.ran_for().cloned().unwrap()
    });
    assert_eq!(
        ran,
        relatitor_core::explore::graph::table_query(&filter, 0).unwrap()
    );
    assert_eq!(
        table_page_at(&shell, id, cx),
        Some(super::table::PageAt {
            skip: 0,
            shown: 12,
            total: Some(12),
        })
    );
    assert!(drawn("result-table", cx));
    assert!(drawn("explore-table-pager", cx));

    // A condition set while the table shows is active on the graph next time.
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "o", cx))
        .unwrap();
    settle_lens(&shell, id, cx, "the narrowed page");
    let narrowed = table_page_at(&shell, id, cx).unwrap();
    assert!(narrowed.shown < 12 && narrowed.shown > 0, "{narrowed:?}");
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Graph, cx)));
    settle_lens(&shell, id, cx, "the narrowed sample");
    assert_eq!(
        graph_counts(&shell, id, cx).map(|c| c.nodes),
        Some(narrowed.shown)
    );
}

/// Changing the filter re-reads the lens showing; a cut sample says so.
#[gpui::test]
fn changing_the_filter_rereads_the_lens_showing(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample");
    let counts = graph_counts(&shell, id, cx).unwrap();
    assert_eq!(counts.nodes, 1_000);
    assert_eq!(counts.total, Some(2_000));
    assert!(drawn("explore-graph-cap", cx));

    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "member 1", cx))
        .unwrap();
    settle_lens(&shell, id, cx, "the narrowed sample");
    // Member 1, 10 to 19, 100 to 199 and 1000 to 1999.
    assert_eq!(graph_counts(&shell, id, cx).unwrap().total, Some(1_111));

    // The table pages through all of them.
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    settle_lens(&shell, id, cx, "the first page");
    assert_eq!(
        table_page_at(&shell, id, cx),
        Some(super::table::PageAt {
            skip: 0,
            shown: 1_000,
            total: Some(1_111),
        })
    );
    assert!(!shell.update(cx, |s, cx| s.explore_table_page(id, false, cx)));
    assert!(shell.update(cx, |s, cx| s.explore_table_page(id, true, cx)));
    settle_lens(&shell, id, cx, "the second page");
    assert_eq!(
        table_page_at(&shell, id, cx),
        Some(super::table::PageAt {
            skip: 1_000,
            shown: 111,
            total: Some(1_111),
        })
    );
    assert!(!shell.update(cx, |s, cx| s.explore_table_page(id, true, cx)));
    // A new filter starts at the first page again.
    shell.update(cx, |s, cx| s.clear_explore_filter(id, cx));
    settle_lens(&shell, id, cx, "the cleared page");
    assert_eq!(table_page_at(&shell, id, cx).map(|p| p.skip), Some(0));
}

/// One selection: a chip click in the table selects the node for the
/// inspector; a selection made on the graph highlights its row; and the
/// graph selects what was selected in the table.
#[gpui::test]
fn the_lenses_share_one_selection(cx: &mut TestAppContext) {
    use relatitor_core::graph::Selection;
    use relatitor_core::shell::Selected;

    use crate::shell::tabs::query::views::table::TableSelection;

    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "City", cx));
    settle_lens(&shell, id, cx, "the City sample");
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    settle_lens(&shell, id, cx, "the City page");
    cx.run_until_parked();

    // The first row's node chip selects that node, for the inspector.
    click("chip-0-0", cx);
    let first = table_node(&shell, id, 0, cx);
    let selected = shell.read_with(cx, |s, _| {
        s.workspace().get(id).and_then(|db| db.selection().cloned())
    });
    assert_eq!(selected, Some(Selected::Node(first)));

    // Selected on the graph, as a click on the page records it: the table
    // highlights that node's row.
    let third = table_node(&shell, id, 2, cx);
    shell.update(cx, |s, cx| {
        s.record_page_selection(id, DatabaseTab::Explore, Selection::of_nodes([third]), cx)
    });
    settle(&shell, cx, "the row highlighted", |s, cx| {
        s.explore
            .get(id)
            .and_then(|t| t.table.table())
            .is_some_and(|t| {
                matches!(t.read(cx).selection(), TableSelection::Rows { rows, .. } if rows.contains(&2))
            })
    });

    // Selected in the table (the start word does what a chip click does):
    // the Graph lens selects it.
    shell
        .update(cx, |s, cx| s.select_lens_node(id, 1, cx))
        .unwrap();
    let second = table_node(&shell, id, 1, cx);
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Graph, cx)));
    settle(&shell, cx, "the graph mirrors the selection", |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Explore))
            .is_some_and(|m| m.selection().nodes == [second.clone()])
    });
}

/// Closing the database drops both lenses with the tab's state, and the
/// Explore graph with the database.
#[gpui::test]
fn closing_the_database_drops_the_lenses(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "City", cx));
    settle_lens(&shell, id, cx, "the City sample");
    let runner = shell
        .read_with(cx, |s, _| {
            s.explore.get(id).map(|t| t.graph.runner().downgrade())
        })
        .expect("the lens has a runner");
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.explore.get(id).is_none()));
    assert!(shell.read_with(cx, |s, _| s.workspace().get(id).is_none()));
    assert!(runner.upgrade().is_none(), "the runner went with the lens");
}

/// The node ids of the Explore graph of `id`.
fn explore_node_ids(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Explore))
            .map(|m| m.nodes().iter().map(|n| n.id.clone()).collect())
            .unwrap_or_default()
    })
}

/// The element id of a `label` node of `id` whose id is not among `not`,
/// read through the database's session with parameters.
fn node_outside(
    shell: &Entity<Shell>,
    id: DatabaseId,
    label: &str,
    not: &[String],
    cx: &mut VisualTestContext,
) -> String {
    use relatitor_core::result::Value;
    use relatitor_core::session::{Params, RunOptions};

    let ids: Vec<Value> = not
        .iter()
        .map(|n| Value::Integer(n.parse().expect("an engine id")))
        .collect();
    let mut params = Params::new();
    params.insert("ids".into(), Value::List(ids));
    params.insert("label".into(), Value::String(label.to_owned()));
    let rows = shell.read_with(cx, |s, _| {
        let session = s.workspace().get(id).and_then(|db| db.session()).unwrap();
        session
            .run(
                "MATCH (n) WHERE $label IN labels(n) AND NOT id(n) IN $ids RETURN n LIMIT 1",
                params,
                RunOptions::background(),
            )
            .wait()
            .expect("the read runs")
    });
    match rows.rows.first().and_then(|row| row.first()) {
        Some(Value::Node(node)) => node.id.to_string(),
        other => panic!("no {label} node outside the sample: {other:?}"),
    }
}

/// The tab, the lens, the filter's label and the selection of `id`.
fn after_hit(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> (
    DatabaseTab,
    Lens,
    Option<String>,
    Option<relatitor_core::shell::Selected>,
) {
    shell.read_with(cx, |s, _| {
        let frame = s.explore_frame(id).unwrap();
        (
            s.route().tab(),
            frame.lens,
            frame.filter.as_ref().map(|f| f.label.clone()),
            s.workspace().get(id).and_then(|db| db.selection().cloned()),
        )
    })
}

fn graph_added(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> bool {
    shell.read_with(cx, |s, _| s.explore_graph_added(id))
}

/// Issue #420: a search hit whose node is not in the Graph lens's first
/// sample shows on the lens, added to the sample, selected, and in the
/// inspector.
#[gpui::test]
fn a_search_hit_outside_the_sample_shows_on_the_graph_lens(cx: &mut TestAppContext) {
    use relatitor_core::shell::Selected;

    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample");
    let sample = explore_node_ids(&shell, id, cx);
    assert_eq!(sample.len(), 1_000);
    assert!(!graph_added(&shell, id, cx));
    let node = node_outside(&shell, id, "Member", &sample, cx);

    // Chosen while another tab shows.
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    cx.run_until_parked();
    shell.update(cx, |s, cx| s.open_search_hit(id, &node, "Member", cx));
    settle_lens(&shell, id, cx, "the sample with the hit");
    assert_eq!(
        after_hit(&shell, id, cx),
        (
            DatabaseTab::Explore,
            Lens::Graph,
            Some("Member".to_owned()),
            Some(Selected::Node(node.clone()))
        )
    );
    let shown = explore_node_ids(&shell, id, cx);
    assert!(shown.contains(&node), "the hit is on the graph");
    assert_eq!(shown.len(), 1_001);
    assert!(graph_added(&shell, id, cx));
    assert_eq!(
        graph_counts(&shell, id, cx).map(|c| (c.nodes, c.total)),
        Some((1_000, Some(2_000)))
    );
    // The lens marks it once the sample arrives.
    settle(&shell, cx, "the graph marks the hit", |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Explore))
            .is_some_and(|m| m.selection().nodes == [node.clone()])
    });
    // The inspector shows the node.
    let started = Instant::now();
    while !drawn("inspector-node", cx) {
        assert!(
            started.elapsed() < PATIENCE,
            "the inspector did not show the node"
        );
        cx.executor().advance_clock(POLL_INTERVAL);
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    // The cap line says the node was added.
    assert!(drawn("explore-graph-cap", cx));
}

/// Issue #420: a hit the sample already holds adds nothing: no read by id.
#[gpui::test]
fn a_search_hit_inside_the_sample_adds_nothing(cx: &mut TestAppContext) {
    use relatitor_core::shell::Selected;

    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample");
    let node = explore_node_ids(&shell, id, cx)[3].clone();
    shell.update(cx, |s, cx| s.open_search_hit(id, &node, "Member", cx));
    settle_lens(&shell, id, cx, "the sample with the hit");
    assert_eq!(
        after_hit(&shell, id, cx).3,
        Some(Selected::Node(node.clone()))
    );
    assert!(!graph_added(&shell, id, cx));
    let shown = explore_node_ids(&shell, id, cx);
    assert_eq!(shown.len(), 1_000);
    assert!(shown.contains(&node));
}

/// Issue #420: a hit under another label switches the filter's label, which
/// drops the other conditions; choosing another label drops the hit again.
#[gpui::test]
fn a_search_hit_on_another_label_switches_the_label(cx: &mut TestAppContext) {
    use relatitor_core::shell::Selected;

    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "City", cx));
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "o", cx))
        .unwrap();
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    settle_lens(&shell, id, cx, "the City page");
    let node = node_outside(&shell, id, "Member", &[], cx);
    shell.update(cx, |s, cx| s.open_search_hit(id, &node, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample with the hit");
    assert_eq!(
        after_hit(&shell, id, cx),
        (
            DatabaseTab::Explore,
            Lens::Graph,
            Some("Member".to_owned()),
            Some(Selected::Node(node.clone()))
        )
    );
    assert_eq!(
        shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().filter.clone()),
        Some(Filter::label("Member")),
        "the City conditions are dropped"
    );
    assert!(explore_node_ids(&shell, id, cx).contains(&node));

    // The person's own label choice wins: the hit is no longer kept.
    shell.update(cx, |s, cx| s.set_explore_label(id, "City", cx));
    settle_lens(&shell, id, cx, "the City sample");
    let ran = shell.read_with(cx, |s, _| {
        s.explore.get(id).unwrap().graph.ran_for().cloned().unwrap()
    });
    assert_eq!(
        ran,
        relatitor_core::explore::graph::graph_query(&Filter::label("City")).unwrap()
    );
    assert!(!graph_added(&shell, id, cx));
    assert_eq!(explore_nodes(&shell, id, cx), 12);
    // Back on Member, the hit stays dropped.
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample again");
    assert!(!graph_added(&shell, id, cx));
}

fn day(year: i64, month: u8, day: u8) -> relatitor_core::result::Date {
    relatitor_core::result::Date { year, month, day }
}

/// The shared date range of `id` as its two values.
fn shared_dates(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<(relatitor_core::result::Value, relatitor_core::result::Value)> {
    shell.read_with(cx, |s, _| {
        s.explore_frame(id)
            .and_then(|f| f.filter.as_ref())
            .and_then(|f| f.dates.as_ref())
            .map(|r| (r.from(), r.to()))
    })
}

/// The words of the dates chip of `id`, from the core.
fn dates_chip(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Option<String> {
    shell.read_with(cx, |s, _| {
        let filter = s.explore_frame(id)?.filter.as_ref()?;
        relatitor_core::explore::frame::chips(filter)
            .into_iter()
            .find(|chip| chip.kind == ChipKind::Dates)
            .map(|chip| chip.text)
    })
}

/// Puts the keyboard focus in `picker`.
fn focus_picker(picker: &Entity<crate::ui::date_picker::DatePicker>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let focus = gpui::Focusable::focus_handle(picker.read(cx), cx);
        window.focus(&focus, cx);
    });
    cx.run_until_parked();
}

/// Issue #44, acceptance 2 and 3: in the Time lens's right panel a day is
/// chosen with the keyboard alone; it sets the shared date filter to that
/// day, half-open, and the Map lens shows the same chip.
#[gpui::test]
fn a_day_chosen_by_keyboard_in_the_time_panel_shows_as_the_chip_in_the_map_lens(
    cx: &mut TestAppContext,
) {
    use relatitor_core::result::Value;
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Event", cx);
        assert!(s.select_lens(id, Lens::Time, cx));
    });
    settle(&shell, cx, "the property", |s, _| {
        s.time_lens(id).is_some_and(|l| l.state.property.is_some())
    });
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Event.on", cx)
            .expect("Event.on is a date property");
        s.set_time_year(id, 2024, cx);
    });
    let panel = shell
        .read_with(cx, |s, _| s.explore_dates(id).map(|d| d.panel.clone()))
        .expect("the panel's picker");
    // The panel follows the lens's year once its counts are read: on the
    // last day with data, 24 December 2024, shaded by the lens's counts.
    settle(&shell, cx, "the panel on 2024", |_, cx| {
        let picker = panel.read(cx);
        picker.state().shown == (2024, 12) && picker.counts().is_some_and(|c| c.year == 2024)
    });
    assert!(drawn("explore-time-panel", cx));
    assert!(drawn("explore-time-picker-summary-empty", cx));
    assert_eq!(
        panel.read_with(cx, |p, _| p.state().cursor),
        day(2024, 12, 24)
    );
    // Keyboard only: nine months back to 24 March, a week and two days back
    // to 15 March, which holds an event, then Enter.
    focus_picker(&panel, cx);
    for _ in 0..9 {
        cx.simulate_keystrokes("pageup");
    }
    cx.simulate_keystrokes("up left left enter");
    cx.run_until_parked();
    assert_eq!(
        shared_dates(&shell, id, cx),
        Some((Value::Date(day(2024, 3, 15)), Value::Date(day(2024, 3, 16))))
    );
    let (chip, _) = chip_selector(ChipKind::Dates);
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn(chip, cx));
    let words = dates_chip(&shell, id, cx).expect("a dates chip");
    assert_eq!(
        shell.read_with(cx, |s, _| s.explore_dates_words(id)),
        Some("Fri 15 Mar 2024".to_owned())
    );
    // The summary: the count from the day counts and the top titles.
    settle(&shell, cx, "the summary", |s, cx| {
        s.explore_dates(id).is_some_and(|d| !d.is_busy(cx))
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("explore-time-picker-summary-count", cx));
    assert!(drawn("explore-time-picker-summary-top", cx));
    // Shift and the arrows extend; Enter sets the range.
    cx.simulate_keystrokes("shift-down enter");
    cx.run_until_parked();
    assert_eq!(
        shared_dates(&shell, id, cx),
        Some((Value::Date(day(2024, 3, 15)), Value::Date(day(2024, 3, 23))))
    );
    let words_week = dates_chip(&shell, id, cx).expect("a dates chip");
    assert_ne!(words_week, words);

    // The Map lens shows the same chip, with the same words.
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(lens_of(&shell, id, cx), Lens::Map);
    assert!(drawn(chip, cx));
    assert_eq!(dates_chip(&shell, id, cx), Some(words_week));
    assert!(drawn("explore-dates", cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.explore_dates_words(id)),
        Some("15 – 22 Mar 2024".to_owned())
    );
}

/// Issue #44: the filter bar's date popover, opened on the Graph lens, reads
/// the counts of the latest year with data and shades its days; choosing by
/// keyboard sets the shared filter, and stepping back a year reads that year.
#[gpui::test]
fn the_date_popover_reads_the_years_counts_and_shades_them(cx: &mut TestAppContext) {
    use super::dates::POPOVER_PICKER;
    use crate::ui::date_picker::DatePicker;
    use relatitor_core::result::Value;
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    assert_eq!(lens_of(&shell, id, cx), Lens::Graph);
    assert!(drawn("explore-dates", cx));
    assert!(!drawn("explore-dates-disabled", cx));
    click("explore-dates", cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.explore.get(id).and_then(|t| t.popover)),
        Some(ExplorePopover::Dates)
    );
    let picker = shell
        .read_with(cx, |s, _| s.explore_dates(id).map(|d| d.picker.clone()))
        .expect("the popover's picker");
    settle(&shell, cx, "the counts of 2025", |_, cx| {
        let p = picker.read(cx);
        p.state().shown == (2025, 12) && p.counts().is_some_and(|c| c.year == 2025)
    });
    let (total, property) = shell.read_with(cx, |s, _| {
        let counts = s.explore_dates(id).unwrap().counts();
        (
            counts.days().map(|d| d.total()),
            counts.property.as_ref().map(|p| p.name()),
        )
    });
    assert_eq!((total, property.as_deref()), (Some(12), Some("Event.on")));
    assert!(drawn("explore-dates-popover", cx));
    // The last day with data, 27 December 2025, is filled; the day after
    // has none.
    assert_eq!(
        picker.read_with(cx, |p, _| p.state().cursor),
        day(2025, 12, 27)
    );
    let with = DatePicker::empty_selector(POPOVER_PICKER, day(2025, 12, 27));
    let without = DatePicker::empty_selector(POPOVER_PICKER, day(2025, 12, 28));
    assert!(cx.debug_bounds(Box::leak(with.into_boxed_str())).is_none());
    assert!(
        cx.debug_bounds(Box::leak(without.into_boxed_str()))
            .is_some()
    );
    // The picker has the focus: Enter chooses the cursor's day.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        shared_dates(&shell, id, cx),
        Some((
            Value::Date(day(2025, 12, 27)),
            Value::Date(day(2025, 12, 28))
        ))
    );
    // The Month mode chooses the whole month, by the keyboard too.
    picker.update(cx, |p, cx| {
        p.set_mode(relatitor_core::explore::calendar::PickMode::Month, cx)
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        shared_dates(&shell, id, cx),
        Some((Value::Date(day(2025, 12, 1)), Value::Date(day(2026, 1, 1))))
    );
    // A year back: the popover reads 2024.
    for _ in 0..12 {
        cx.simulate_keystrokes("pageup");
    }
    settle(&shell, cx, "the counts of 2024", |_, cx| {
        picker.read(cx).counts().is_some_and(|c| c.year == 2024)
    });
    let total = shell.read_with(cx, |s, _| {
        s.explore_dates(id)
            .unwrap()
            .counts()
            .days()
            .map(|d| d.total())
    });
    assert_eq!(total, Some(8));
}

/// Issue #44: a label without a date property shows the date control
/// disabled, with the reason.
#[gpui::test]
fn a_label_without_dates_disables_the_date_control(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Place", cx));
    cx.run_until_parked();
    assert!(drawn("explore-dates-disabled", cx));
    let why = shell.read_with(cx, |s, _| super::dates::control_property(s, id).err());
    assert_eq!(why.as_deref(), Some("No date property on Place"));
    click("explore-dates", cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.explore.get(id).and_then(|t| t.popover)),
        None
    );
    assert!(
        shell
            .update(cx, |s, cx| s.open_explore_dates(id, cx))
            .is_err()
    );
}

fn focus_requests(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<(String, usize)> {
    shell.read_with(cx, |s, _| {
        s.explore_graph_focus_requests(id)
            .map(|(node, times)| (node.to_owned(), times))
    })
}

fn graph_ran_for(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<relatitor_core::explore::graph::LensQuery> {
    shell.read_with(cx, |s, _| {
        s.explore
            .get(id)
            .and_then(|tab| tab.graph.ran_for().cloned())
    })
}

/// Issue #436: once the sample holds a search hit's node, the lens asks the
/// graph surface to bring it into view; headless there is no surface, so the
/// request is recorded and nothing waits on an answer.
#[gpui::test]
fn a_search_hit_asks_the_graph_to_bring_its_node_into_view(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample");
    // A sample without a hit asks for nothing.
    assert_eq!(focus_requests(&shell, id, cx), None);
    let sample = explore_node_ids(&shell, id, cx);
    let node = node_outside(&shell, id, "Member", &sample, cx);
    shell.update(cx, |s, cx| s.open_search_hit(id, &node, "Member", cx));
    // Not before the sample holds the node.
    assert_eq!(focus_requests(&shell, id, cx), None);
    settle_lens(&shell, id, cx, "the sample with the hit");
    settle(&shell, cx, "the focus request", |s, _| {
        s.explore_graph_focus_requested(id).is_some()
    });
    assert!(explore_node_ids(&shell, id, cx).contains(&node));
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .explore_graph_focus_requested(id)
            .map(str::to_owned)),
        Some(node.clone())
    );
    assert_eq!(focus_requests(&shell, id, cx), Some((node, 1)));
}

/// Issue #436: the same hit chosen again reads nothing new, and still asks
/// for the node to be brought into view again.
#[gpui::test]
fn the_same_hit_twice_asks_again(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample");
    let sample = explore_node_ids(&shell, id, cx);
    let node = node_outside(&shell, id, "Member", &sample, cx);
    shell.update(cx, |s, cx| s.open_search_hit(id, &node, "Member", cx));
    settle_lens(&shell, id, cx, "the sample with the hit");
    settle(&shell, cx, "the first focus request", |s, _| {
        s.explore_graph_focus_requests(id).map(|(_, n)| n) == Some(1)
    });
    let ran = graph_ran_for(&shell, id, cx);
    shell.update(cx, |s, cx| s.open_search_hit(id, &node, "Member", cx));
    settle(&shell, cx, "the second focus request", |s, _| {
        s.explore_graph_focus_requests(id).map(|(_, n)| n) == Some(2)
    });
    // No new read: the sample already held the node.
    assert_eq!(graph_ran_for(&shell, id, cx), ran);
    assert_eq!(focus_requests(&shell, id, cx), Some((node, 2)));
}

/// Issue #436: a new sample that comes without a hit (a condition changed)
/// asks for no focus; the hit's request is not repeated.
#[gpui::test]
fn a_new_sample_without_a_hit_asks_for_no_focus(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample");
    let sample = explore_node_ids(&shell, id, cx);
    let node = node_outside(&shell, id, "Member", &sample, cx);
    shell.update(cx, |s, cx| s.open_search_hit(id, &node, "Member", cx));
    settle_lens(&shell, id, cx, "the sample with the hit");
    settle(&shell, cx, "the focus request", |s, _| {
        s.explore_graph_focus_requested(id).is_some()
    });
    let ran = graph_ran_for(&shell, id, cx);
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "name", "1", cx))
        .unwrap();
    settle(&shell, cx, "the narrowed sample", |s, cx| {
        s.explore_lens_settled(id, cx)
            && s.explore.get(id).and_then(|tab| tab.graph.ran_for()) != ran.as_ref()
    });
    // A few more frames, which would ask again if anything were waiting.
    for _ in 0..5 {
        cx.executor().advance_clock(POLL_INTERVAL);
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
    assert_eq!(focus_requests(&shell, id, cx), Some((node, 1)));
}

/// Issue #437: a label changed while the Table lens shows drops a search
/// hit's node, so the Graph lens does not add it back when the label returns.
#[gpui::test]
fn a_label_change_on_the_table_lens_drops_the_hits_node(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member sample");
    let sample = explore_node_ids(&shell, id, cx);
    let node = node_outside(&shell, id, "Member", &sample, cx);
    shell.update(cx, |s, cx| s.open_search_hit(id, &node, "Member", cx));
    settle_lens(&shell, id, cx, "the sample with the hit");
    assert!(graph_added(&shell, id, cx));
    assert!(explore_node_ids(&shell, id, cx).contains(&node));

    // Another label and back, while the Table lens shows.
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    settle_lens(&shell, id, cx, "the Member page");
    shell.update(cx, |s, cx| s.set_explore_label(id, "City", cx));
    settle_lens(&shell, id, cx, "the City page");
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle_lens(&shell, id, cx, "the Member page again");

    // The Graph lens reads the plain sample: the hit is not added.
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Graph, cx)));
    settle_lens(&shell, id, cx, "the plain Member sample");
    let ran = shell.read_with(cx, |s, _| {
        s.explore.get(id).unwrap().graph.ran_for().cloned().unwrap()
    });
    assert_eq!(
        ran,
        relatitor_core::explore::graph::graph_query(&Filter::label("Member")).unwrap()
    );
    assert!(!graph_added(&shell, id, cx));
    let shown = explore_node_ids(&shell, id, cx);
    assert_eq!(shown.len(), 1_000);
    assert!(!shown.contains(&node), "the hit's node is not on the graph");
}

/// The Explore filter and the popover open, for the Add control's tests.
fn filter_of(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Option<Filter> {
    shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().filter.clone())
}

fn popover_of(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<ExplorePopover> {
    shell.read_with(cx, |s, _| s.explore.get(id).and_then(|t| t.popover))
}

/// Types `text` into the Add control's field.
fn type_condition(shell: &Entity<Shell>, id: DatabaseId, text: &str, cx: &mut VisualTestContext) {
    let input = shell.read_with(cx, |s, _| s.explore.get(id).unwrap().add.input.clone());
    input.update(cx, |i, cx| i.set_text(text, cx));
    cx.run_until_parked();
}

/// Show Cypher shows exactly what the compiler makes of the frame's filter
/// for the lens showing.
fn assert_show_cypher_matches(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    let (filter, lens) = shell.read_with(cx, |s, _| {
        let frame = s.explore_frame(id).unwrap();
        (frame.filter.clone().unwrap(), frame.lens)
    });
    let expected = compile(&filter, &lens_output(lens)).unwrap();
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("it compiles");
    assert_eq!(shown.statement, expected.statement);
    assert_eq!(shown.params, expected.params);
    cx.run_until_parked();
    assert!(drawn("explore-cypher-statement", cx));
    shell.update(cx, |s, cx| s.close_explore_popover(id, cx));
    cx.run_until_parked();
}

fn text_condition_through_the_ui(choice: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(choice, None, cx);
    let id = open_explore(&shell, &path, cx);
    // Before a label, Add is disabled.
    assert!(drawn("explore-add-condition-disabled", cx));
    click("explore-add-condition", cx);
    assert_eq!(popover_of(&shell, id, cx), None);

    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    assert!(!drawn("explore-add-condition-disabled", cx));
    click("explore-add-condition", cx);
    assert_eq!(
        popover_of(&shell, id, cx),
        Some(ExplorePopover::AddCondition)
    );
    assert!(drawn("explore-add-menu", cx));
    click("explore-add-text", cx);
    assert_eq!(popover_of(&shell, id, cx), Some(ExplorePopover::AddText));
    assert!(drawn("explore-add-step", cx));
    // Only strings are listed; the mixed `code` and the integer `year` are
    // not.
    assert!(drawn("explore-add-property-title", cx));
    assert!(!drawn("explore-add-property-code", cx));
    assert!(!drawn("explore-add-property-year", cx));
    click("explore-add-property-title", cx);
    // An empty field adds nothing and says why.
    click("explore-add-submit", cx);
    assert!(drawn("explore-add-error", cx));
    assert_eq!(filter_of(&shell, id, cx), Some(Filter::label("Event")));
    type_condition(&shell, id, "2024-0", cx);
    click("explore-add-submit", cx);
    assert_eq!(popover_of(&shell, id, cx), None);
    let filter = filter_of(&shell, id, cx).unwrap();
    assert_eq!(
        filter.text,
        Some(TextMatch {
            text: "2024-0".into(),
            property: Some("title".into()),
            index: None,
        })
    );
    let (chip, remove) = chip_selector(ChipKind::Text);
    assert!(drawn(chip, cx));
    assert_show_cypher_matches(&shell, id, cx);
    // The engine runs it: the six events of January to June 2024.
    settle_lens(&shell, id, cx, "the Graph lens on the text");
    assert_eq!(explore_nodes(&shell, id, cx), 6);
    click(remove, cx);
    assert!(!drawn(chip, cx));
    assert_eq!(filter_of(&shell, id, cx), Some(Filter::label("Event")));
}

/// Issue #396: a text condition added through the Add control shows as a
/// chip, Show Cypher matches the compiler, and its × removes it.
#[gpui::test]
fn a_text_condition_adds_a_removable_chip(cx: &mut TestAppContext) {
    text_condition_through_the_ui(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn a_text_condition_adds_a_removable_chip_in_the_light_theme(cx: &mut TestAppContext) {
    text_condition_through_the_ui(ThemeChoice::Light, cx);
}

/// Issue #396: a fulltext index on the label that covers the property is
/// used (provisional).
#[gpui::test]
fn a_text_condition_uses_a_fulltext_index_when_one_covers_the_property(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Item", cx));
    shell
        .update(cx, |s, cx| s.add_explore_text(id, "text", "red", cx))
        .expect("the text match is added");
    cx.run_until_parked();
    let filter = filter_of(&shell, id, cx).unwrap();
    assert_eq!(
        filter.text.as_ref().and_then(|t| t.index.as_deref()),
        Some("item_text")
    );
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .unwrap()
        .unwrap();
    assert!(
        shown
            .statement
            .starts_with("CALL db.index.fulltext.queryNodes($textIndex, $text)"),
        "{}",
        shown.statement
    );
    assert_show_cypher_matches(&shell, id, cx);
    assert!(drawn(chip_selector(ChipKind::Text).0, cx));
    // The engine runs it: the six red items.
    settle_lens(&shell, id, cx, "the Graph lens on the index");
    assert_eq!(explore_nodes(&shell, id, cx), 6);
}

/// Issue #456: switching properties in the open Equals step changes the
/// example, including back to the plain prompt for a whole number.
fn check_equals_example(choice: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(choice, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    click("explore-add-equals", cx);
    let input = shell.read_with(cx, |s, _| s.explore.get(id).unwrap().add.input.clone());
    for (selector, expected) in [
        ("explore-add-property-year", "Value"),
        ("explore-add-property-on", "2024-05-01"),
        ("explore-add-property-startsAt", "2024-05-01T09:30:00+02:00"),
        ("explore-add-property-year", "Value"),
    ] {
        click(selector, cx);
        assert!(drawn("explore-add-input", cx));
        input.read_with(cx, |i, _| {
            assert!(i.text().is_empty());
            assert_eq!(i.placeholder_text().as_str(), expected, "{selector}");
        });
    }

    // No property click when a new label makes the old choice unavailable.
    click("explore-add-property-on", cx);
    type_condition(&shell, id, "draft", cx);
    shell.update(cx, |s, cx| {
        s.explore_frame_mut(id).unwrap().set_label("Place");
        cx.notify();
    });
    cx.run_until_parked();
    input.read_with(cx, |i, _| {
        assert_eq!(i.text(), "draft");
        assert_eq!(i.placeholder_text().as_str(), "Value");
    });
}

#[gpui::test]
fn equals_example_follows_the_property_in_dark(cx: &mut TestAppContext) {
    check_equals_example(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn equals_example_follows_the_property_in_light(cx: &mut TestAppContext) {
    check_equals_example(ThemeChoice::Light, cx);
}

/// Issue #396: an equals condition, read as the property's kind; a value
/// that does not read shows why and adds nothing.
#[gpui::test]
fn an_equals_condition_adds_a_removable_chip(cx: &mut TestAppContext) {
    use relatitor_core::result::Value;
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    click("explore-add-equals", cx);
    assert_eq!(popover_of(&shell, id, cx), Some(ExplorePopover::AddEquals));
    // Long text is not offered for equality.
    assert!(!drawn("explore-add-property-summary", cx));
    click("explore-add-property-year", cx);
    type_condition(&shell, id, "abc", cx);
    click("explore-add-submit", cx);
    assert!(drawn("explore-add-error", cx));
    let error = shell.read_with(cx, |s, _| {
        s.explore.get(id).unwrap().add.error().map(str::to_owned)
    });
    assert_eq!(error.as_deref(), Some("The value is not a whole number."));
    assert_eq!(filter_of(&shell, id, cx).unwrap().equals, None);
    assert_eq!(popover_of(&shell, id, cx), Some(ExplorePopover::AddEquals));

    type_condition(&shell, id, "2024", cx);
    click("explore-add-submit", cx);
    assert_eq!(popover_of(&shell, id, cx), None);
    let equals = filter_of(&shell, id, cx).unwrap().equals.unwrap();
    assert_eq!(
        (equals.property.as_str(), equals.value),
        ("year", Value::Integer(2024))
    );
    let (chip, remove) = chip_selector(ChipKind::Equals);
    assert!(drawn(chip, cx));
    assert_show_cypher_matches(&shell, id, cx);
    // The engine runs it: the eight events of 2024.
    settle_lens(&shell, id, cx, "the Graph lens on the year");
    assert_eq!(explore_nodes(&shell, id, cx), 8);
    click(remove, cx);
    assert!(!drawn(chip, cx));
    assert_eq!(filter_of(&shell, id, cx).unwrap().equals, None);
}

/// Issue #396: the Equals step lists the property's commonest values, read
/// by the core's bounded statement; clicking one adds it.
#[gpui::test]
fn the_value_picker_lists_top_values(cx: &mut TestAppContext) {
    use relatitor_core::result::Value;
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    click("explore-add-equals", cx);
    click("explore-add-property-year", cx);
    let year_choices = move |s: &Shell| {
        s.explore
            .get(id)
            .and_then(|t| t.add.choices().cloned())
            .and_then(Result::ok)
            .filter(|rows| {
                !rows.is_empty()
                    && rows
                        .iter()
                        .all(|(v, _)| matches!(v, Value::Integer(y) if *y > 2000))
            })
    };
    settle(&shell, cx, "the year choices", move |s, _| {
        year_choices(s).is_some()
    });
    assert_eq!(
        shell.read_with(cx, |s, _| year_choices(s)),
        Some(vec![(Value::Integer(2025), 12), (Value::Integer(2024), 8)])
    );
    assert!(drawn("explore-add-choices", cx));
    click("explore-add-choice-0", cx);
    let equals = filter_of(&shell, id, cx).unwrap().equals.unwrap();
    assert_eq!(
        (equals.property.as_str(), equals.value),
        ("year", Value::Integer(2025))
    );
    assert_eq!(popover_of(&shell, id, cx), None);
    assert!(drawn(chip_selector(ChipKind::Equals).0, cx));
    assert!(shell.read_with(cx, |s, cx| !s.explore.get(id).unwrap().add.is_busy(cx)));
}

/// Issue #396: the Date row opens the date control's own picker.
#[gpui::test]
fn the_date_row_opens_the_date_picker(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    assert!(!drawn("explore-add-date-reason", cx));
    click("explore-add-date", cx);
    assert_eq!(popover_of(&shell, id, cx), Some(ExplorePopover::Dates));
    assert!(drawn("explore-dates-popover", cx));
}

/// Issue #396: the Area rows show the Map lens with its Box or Circle tool.
#[gpui::test]
fn the_area_row_shows_the_map_lens_with_the_box_tool(cx: &mut TestAppContext) {
    use crate::ui::map::MapTool;
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Place", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    assert!(!drawn("explore-add-box-reason", cx));
    // Place has no date property: the Date row says so.
    assert!(drawn("explore-add-date-reason", cx));
    click("explore-add-box", cx);
    assert_eq!(lens_of(&shell, id, cx), Lens::Map);
    assert_eq!(popover_of(&shell, id, cx), None);
    assert_eq!(
        shell.read_with(cx, |s, cx| s.map_tool(id, cx)),
        Some(MapTool::Box)
    );
    click("explore-add-condition", cx);
    assert!(!drawn("explore-add-circle-reason", cx));
    click("explore-add-circle", cx);
    assert_eq!(filter_of(&shell, id, cx), Some(Filter::label("Place")));
    assert_eq!(
        shell.read_with(cx, |s, cx| s.map_tool(id, cx)),
        Some(MapTool::Circle)
    );
}

fn disabled_area_rows(fixture: &str, label: &str, cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of(fixture) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, label, cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    assert!(drawn("explore-add-box-reason", cx));
    assert!(drawn("explore-add-circle-reason", cx));
    click("explore-add-box", cx);
    click("explore-add-circle", cx);
    assert_eq!(filter_of(&shell, id, cx), Some(Filter::label(label)));
    assert_eq!(lens_of(&shell, id, cx), Lens::Graph);
    assert_eq!(
        popover_of(&shell, id, cx),
        Some(ExplorePopover::AddCondition)
    );
}

/// Issue #396: with no points in the database, Area shows the Map lens's reason.
#[gpui::test]
fn the_area_row_is_disabled_without_points(cx: &mut TestAppContext) {
    disabled_area_rows("basic", "Person", cx);
}

/// Issue #455: Place has points, but the filter is on Event.
#[gpui::test]
fn the_area_rows_are_disabled_without_points_on_the_chosen_label(cx: &mut TestAppContext) {
    disabled_area_rows("typed", "Event", cx);
}
