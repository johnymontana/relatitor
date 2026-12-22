//! Label colours and graph style, headless (issue #30): saved slots reach the
//! Query graph, the legend and the table's chips; a swap and a style change
//! restyle in place and are saved; a second run with the same settings folder
//! gives the same colours. No graph surface is made (`SurfacePolicy::Never`),
//! so these run on every platform in CI. Each test keeps its settings in a
//! temporary folder.
//!
//! The tests copy `basic.rl` from `fixtures/out` first. CI builds the fixtures
//! and sets `RELATITOR_REQUIRE_FIXTURES=1`; elsewhere a missing fixture skips
//! the test with a message. The test of Other on the amounts scale (issue
//! #251) builds its own small store with the embedded engine instead.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::graph::style::{Colouring, Legend, MAX_NODE_SIZE, MIN_NODE_SIZE};
use relatitor_core::graph::{GraphModel, LABEL_SLOTS};
use relatitor_core::query::RunKind;
use relatitor_core::query::history::store_identity;
use relatitor_core::settings::{ColourSlot, Lens, SettingsStore, ThemeChoice};
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, ShellLayout};

use crate::query_runner::POLL_INTERVAL;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

const ALL: &str = "MATCH (n) RETURN n LIMIT 50";
const KNOWS: &str = "MATCH p=(:Person)-[:KNOWS]->(:Person) RETURN p LIMIT 20";

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

fn open_shell(
    store: Option<SettingsStore>,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    open_shell_in(ThemeChoice::Dark, store, cx)
}

/// A shell in a window, in theme `choice`.
fn open_shell_in(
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
            std::env::temp_dir().join(format!("relatitor-style-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of the `basic.rl` fixture in a temporary folder, beside a
/// `settings` folder, or None, with a message, when the fixtures are not
/// built.
fn basic_copy() -> Option<(TempFolder, PathBuf, PathBuf)> {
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
    let settings = dir.0.join("settings");
    std::fs::create_dir_all(&settings).expect("a settings folder");
    Some((dir, path, settings))
}

/// A directory store the embedded engine writes in a temporary folder: five
/// `Person` nodes with an `age`, two without one, and two `Company` nodes.
/// No fixture has nodes of a label without a number property.
fn ages_store() -> (TempFolder, PathBuf) {
    let dir = TempFolder::new();
    let path = dir.0.join("ages");
    let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
    let mut conn = db.connect().expect("connect");
    for statement in [
        "UNWIND [20, 30, 40, 50, 60] AS age CREATE (:Person {name: 'aged', age: age})",
        "UNWIND range(1, 2) AS i CREATE (:Person {name: 'ageless ' + toString(i)})",
        "UNWIND range(1, 2) AS i CREATE (:Company {name: 'company ' + toString(i)})",
    ] {
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
    drop(db);
    (dir, path)
}

/// Runs the executor and draws until `done` holds.
fn wait_until(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        if shell.read_with(cx, |s, _| done(s)) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "{what} did not happen");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens `path`, shows its Query tab, and waits until its colours are
/// assigned from the catalog.
fn open_query(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    wait_until(shell, cx, "the store opening", |s| {
        s.workspace().get(id).map(|db| db.state()) == Some(&OpenState::Open)
    });
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    wait_until(shell, cx, "the colours being assigned", |s| {
        s.workspace()
            .get(id)
            .and_then(|db| db.label_colours())
            .is_some_and(|c| c.slot("Company").is_some())
    });
    id
}

/// Runs `statement` in database `id`'s Query tab and waits for it to end.
fn run(shell: &Entity<Shell>, id: DatabaseId, statement: &str, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| {
        let editor = s.query.get(id).unwrap().editor.clone();
        editor.update(cx, |e, cx| e.set_text(statement, cx));
    });
    cx.run_until_parked();
    shell.update(cx, |s, cx| s.run_query(id, RunKind::Run, cx));
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        let busy = shell.read_with(cx, |s, cx| {
            s.query.get(id).unwrap().runner.read(cx).is_busy()
        });
        if !busy {
            break;
        }
        assert!(started.elapsed() < PATIENCE, "the statement did not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

fn query_graph(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> GraphModel {
    shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Query))
            .cloned()
            .unwrap()
    })
}

/// The slot every node of `label` draws in; panics if they differ.
fn slot_of(model: &GraphModel, label: &str) -> u32 {
    let slots: Vec<u32> = model
        .nodes()
        .iter()
        .filter(|n| n.labels.first().map(String::as_str) == Some(label))
        .map(|n| n.slot)
        .collect();
    assert!(!slots.is_empty(), "no {label} node");
    assert!(slots.iter().all(|s| *s == slots[0]), "{label}: {slots:?}");
    slots[0]
}

fn legend(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Legend {
    shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.legend().clone()
    })
}

fn table_slot(
    shell: &Entity<Shell>,
    id: DatabaseId,
    label: &str,
    cx: &mut VisualTestContext,
) -> Option<u32> {
    shell.read_with(cx, |s, cx| {
        let table = s.query.get(id)?.views.table.table.clone()?;
        table.read(cx).slots().get(label).copied()
    })
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_query_graph_takes_the_saved_slots_and_a_second_run_keeps_them(cx: &mut TestAppContext) {
    let Some((_dir, path, settings)) = basic_copy() else {
        return;
    };
    let store = SettingsStore::at(&settings);
    {
        let mut app = cx.clone();
        let (shell, cx) = open_shell(Some(store.clone()), &mut app);
        let id = open_query(&shell, &path, cx);
        run(&shell, id, ALL, cx);
        let model = query_graph(&shell, id, cx);
        // By node count in the store: Person 30, then City and Company (10
        // each) by name.
        assert_eq!(slot_of(&model, "Person"), 0);
        assert_eq!(slot_of(&model, "City"), 1);
        assert_eq!(slot_of(&model, "Company"), 2);
        assert_eq!(table_slot(&shell, id, "Company", cx), Some(2));
        let Legend::Labels(chips) = legend(&shell, id, cx) else {
            panic!("a legend of labels");
        };
        assert!(chips.iter().any(|c| c.label == "Company" && c.slot == 2));

        // Swap Person into slot 4: City and Company keep theirs.
        shell.update(cx, |s, cx| {
            s.change_preferences(
                id,
                |p| {
                    p.label_colours
                        .assign("Person", ColourSlot::new(3).unwrap())
                },
                cx,
            )
        });
        cx.run_until_parked();
        let model = query_graph(&shell, id, cx);
        assert_eq!(slot_of(&model, "Person"), 3);
        assert_eq!(slot_of(&model, "City"), 1);
        assert_eq!(table_slot(&shell, id, "Person", cx), Some(3));
        let Legend::Labels(chips) = legend(&shell, id, cx) else {
            panic!("a legend of labels");
        };
        assert!(chips.iter().any(|c| c.label == "Person" && c.slot == 3));
        store.flush().expect("the colours are saved");
    }
    let saved = SettingsStore::at(&settings)
        .load_database(&store_identity(&DatabaseRef::from_path(&path)))
        .unwrap();
    assert_eq!(saved.label_colours.slot("Person"), ColourSlot::new(3));
    assert_eq!(saved.label_colours.slot("Company"), ColourSlot::new(2));

    // A second run, on the same settings folder: the same colours.
    let mut app = cx.clone();
    let (shell, cx) = open_shell(Some(SettingsStore::at(&settings)), &mut app);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, ALL, cx);
    let model = query_graph(&shell, id, cx);
    assert_eq!(slot_of(&model, "Person"), 3);
    assert_eq!(slot_of(&model, "City"), 1);
    assert_eq!(slot_of(&model, "Company"), 2);
}

#[gpui::test]
fn a_lens_edit_leaves_query_styling_current(cx: &mut TestAppContext) {
    let Some((_dir, path, _settings)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, ALL, cx);
    let applied = |s: &Shell| {
        let db = s.workspace().get(id).unwrap();
        let relatitor_core::shell::PreferencesState::Loaded(prefs) = db.preferences() else {
            panic!("preferences loaded")
        };
        s.query
            .get(id)
            .unwrap()
            .applied_style
            .as_ref()
            .unwrap()
            .matches(&prefs.label_colours, &prefs.graph_style, db.is_composed())
    };
    shell.update(cx, |s, cx| {
        assert!(applied(s));
        s.change_preferences(id, |p| p.lenses.last_lens = Some(Lens::Map), cx);
        assert!(applied(s));
        s.change_preferences(
            id,
            |p| p.label_colours.assign("City", ColourSlot::new(4).unwrap()),
            cx,
        );
        assert!(!applied(s));
        s.change_preferences(id, |p| p.lenses.last_lens = Some(Lens::Time), cx);
        assert!(!applied(s));
    });
    cx.run_until_parked();
    assert_eq!(slot_of(&query_graph(&shell, id, cx), "City"), 4);
    assert_eq!(table_slot(&shell, id, "City", cx), Some(4));
    assert!(shell.read_with(cx, |s, _| applied(s)));
}

#[gpui::test]
fn colour_by_a_property_size_by_a_number_and_width_by_weight(cx: &mut TestAppContext) {
    let Some((_dir, path, settings)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(Some(SettingsStore::at(&settings)), cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, ALL, cx);

    // City by country: ten countries, so five groups and Other.
    shell.update(cx, |s, cx| {
        s.change_preferences(
            id,
            |p| p.graph_style.set_colour_by("City", Some("country".into())),
            cx,
        )
    });
    cx.run_until_parked();
    let Legend::Groups { groups, other, .. } = legend(&shell, id, cx) else {
        panic!("a legend of groups");
    };
    assert_eq!(groups.len(), 5);
    assert_eq!(other, 5);
    let model = query_graph(&shell, id, cx);
    let before = slot_of(&model, "Person");
    assert_ne!(before, LABEL_SLOTS);
    let Legend::Groups { labels, .. } = legend(&shell, id, cx) else {
        panic!("a legend of groups");
    };
    assert!(
        labels
            .iter()
            .any(|c| c.label == "Person" && c.slot == before),
        "other labels keep their colours: {labels:?}"
    );

    // Person by age: the amounts scale.
    shell.update(cx, |s, cx| {
        s.change_preferences(
            id,
            |p| {
                p.graph_style.set_colour_by("Person", Some("age".into()));
                p.graph_style.label_mut("Person").size_by = Some("age".into());
            },
            cx,
        )
    });
    cx.run_until_parked();
    assert!(matches!(legend(&shell, id, cx), Legend::Amounts { .. }));
    let model = query_graph(&shell, id, cx);
    let people: Vec<_> = model
        .nodes()
        .iter()
        .filter(|n| n.labels == ["Person"])
        .collect();
    assert!(people.iter().all(|n| n.amount.is_some()));
    assert!(people.iter().any(|n| n.size == MIN_NODE_SIZE));
    assert!(people.iter().any(|n| n.size == MAX_NODE_SIZE));

    // KNOWS by weight.
    run(&shell, id, KNOWS, cx);
    shell.update(cx, |s, cx| {
        s.change_preferences(
            id,
            |p| p.graph_style.relationship_mut("KNOWS").width_by = Some("weight".into()),
            cx,
        )
    });
    cx.run_until_parked();
    let widths: Vec<f64> = query_graph(&shell, id, cx)
        .relationships()
        .iter()
        .map(|r| r.width)
        .collect();
    assert!(!widths.is_empty());
    assert!(widths.iter().any(|w| *w != widths[0]), "{widths:?}");
}

#[gpui::test]
fn the_style_panel_swaps_a_label_into_a_slot(cx: &mut TestAppContext) {
    let Some((_dir, path, settings)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(Some(SettingsStore::at(&settings)), cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, ALL, cx);
    click("graph-style", cx);
    assert!(shell.read_with(cx, |s, _| s.query.get(id).unwrap().views.graph.style_open()));
    assert!(cx.debug_bounds("graph-style-panel").is_some());
    click("style-target-City", cx);
    // Slot 4 is free: City moves there and nobody else moves.
    click("style-slot-4", cx);
    let model = query_graph(&shell, id, cx);
    assert_eq!(slot_of(&model, "City"), 3);
    assert_eq!(slot_of(&model, "Person"), 0);
    // Slot 1 is Person's: the two swap.
    click("style-slot-1", cx);
    let model = query_graph(&shell, id, cx);
    assert_eq!(slot_of(&model, "City"), 0);
    assert_eq!(slot_of(&model, "Person"), 3);
    // Neutral, and it stays neutral.
    click("style-slot-neutral", cx);
    let model = query_graph(&shell, id, cx);
    assert_eq!(slot_of(&model, "City"), LABEL_SLOTS);
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(slot_of(&query_graph(&shell, id, cx), "City"), LABEL_SLOTS);
}

#[gpui::test]
fn with_no_settings_store_the_colours_come_from_the_catalog(cx: &mut TestAppContext) {
    let Some((_dir, path, _settings)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, ALL, cx);
    let model = query_graph(&shell, id, cx);
    assert_eq!(slot_of(&model, "Person"), 0);
    assert_eq!(slot_of(&model, "Company"), 2);
}

#[gpui::test]
fn nodes_without_the_number_are_counted_in_other_and_the_legend_names_both_parts(
    cx: &mut TestAppContext,
) {
    let (_db, path) = ages_store();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let settings = TempFolder::new();
        let mut app = cx.clone();
        let (shell, cx) = open_shell_in(choice, Some(SettingsStore::at(&settings.0)), &mut app);
        let id = open_query(&shell, &path, cx);
        run(&shell, id, ALL, cx);
        assert!(cx.debug_bounds("legend-other").is_none(), "{choice:?}");

        shell.update(cx, |s, cx| {
            s.change_preferences(
                id,
                |p| p.graph_style.set_colour_by("Person", Some("age".into())),
                cx,
            )
        });
        cx.run_until_parked();
        let Legend::Amounts { steps, other, .. } = legend(&shell, id, cx) else {
            panic!("a legend of amounts");
        };
        assert_eq!(steps.iter().map(|s| s.count).sum::<usize>(), 5);
        assert_eq!(other, 2, "the two Person nodes without an age");
        let model = query_graph(&shell, id, cx);
        let ageless: Vec<_> = model
            .nodes()
            .iter()
            .filter(|n| n.labels == ["Person"] && n.amount.is_none())
            .collect();
        assert_eq!(ageless.len(), 2);
        assert!(ageless.iter().all(|n| n.slot == LABEL_SLOTS));

        // The legend draws Other after the steps, with its count.
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let last_step = cx
            .debug_bounds("legend-step-4")
            .unwrap_or_else(|| panic!("the steps are not drawn in {choice:?}"));
        let other_chip = cx
            .debug_bounds("legend-other")
            .unwrap_or_else(|| panic!("Other is not drawn in {choice:?}"));
        assert!(other_chip.left() > last_step.left() || other_chip.top() > last_step.top());

        // The legend's two parts: the steps, then the other labels.
        let colour_by = cx
            .debug_bounds("legend-colour-by")
            .unwrap_or_else(|| panic!("the colour-by part is not drawn in {choice:?}"));
        let labels = cx
            .debug_bounds("legend-labels")
            .unwrap_or_else(|| panic!("the labels part is not drawn in {choice:?}"));
        assert!(labels.left() > colour_by.left() || labels.top() > colour_by.top());
        assert!(
            cx.debug_bounds("legend-eye-Company").is_some(),
            "{choice:?}"
        );

        // Back to colour by label: no Other, one part.
        click("graph-style", cx);
        click("style-target-Person", cx);
        click("style-colour-label", cx);
        assert!(matches!(legend(&shell, id, cx), Legend::Labels(_)));
        assert!(cx.debug_bounds("legend-other").is_none(), "{choice:?}");
        assert!(cx.debug_bounds("legend-labels").is_none(), "{choice:?}");
    }
}

/// A directory store of three tasks (and a company, which open_query waits
/// for) tagged as a composed graph tags them.
fn composed_store() -> (TempFolder, PathBuf) {
    let dir = TempFolder::new();
    let path = dir.0.join("composed");
    let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
    let mut conn = db.connect().expect("connect");
    conn.query(
        "UNWIND ['agreed', 'added', 'contradicted'] AS s \
         CREATE (:Task {name: s, rt_sources: 'AB', rt_status: s}) \
         WITH count(*) AS n CREATE (:Company {name: 'company'})",
    )
    .expect("create");
    drop(conn);
    db.checkpoint().expect("checkpoint");
    drop(db);
    (dir, path)
}

#[gpui::test]
fn a_composed_session_starts_coloured_by_status_and_an_ordinary_one_by_label(
    cx: &mut TestAppContext,
) {
    let (_db, composed) = composed_store();
    let (_ages, ordinary) = ages_store();
    let settings = TempFolder::new();
    let (shell, cx) = open_shell(Some(SettingsStore::at(&settings.0)), cx);

    let id = open_query(&shell, &composed, cx);
    run(&shell, id, ALL, cx);
    let Legend::Status { statuses, .. } = legend(&shell, id, cx) else {
        panic!("a composed graph starts coloured by status");
    };
    assert_eq!(statuses.iter().map(|c| c.count).sum::<usize>(), 3);

    // The Style panel's choice switches to label colours.
    shell.update(cx, |s, cx| {
        s.set_status_colouring(id, Colouring::Labels, cx)
    });
    cx.run_until_parked();
    assert!(matches!(legend(&shell, id, cx), Legend::Labels(_)));

    let id = open_query(&shell, &ordinary, cx);
    run(&shell, id, ALL, cx);
    assert!(matches!(legend(&shell, id, cx), Legend::Labels(_)));
}
