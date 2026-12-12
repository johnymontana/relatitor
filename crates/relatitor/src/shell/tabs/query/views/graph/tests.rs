//! The Graph view, headless (issue #24): a result becomes the Query graph, a
//! rerun with the same elements keeps it, the graph follows the inspector,
//! the legend and the search select, and a result with no nodes opens on the
//! Table. No graph surface is made (`SurfacePolicy::Never`), so these run on
//! every platform in CI.
//!
//! The tests copy `basic.rl` from `fixtures/out` into a temporary folder
//! first. CI builds the fixtures and sets `RELATITOR_REQUIRE_FIXTURES=1`;
//! elsewhere a missing fixture skips the test with a message.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use relatitor_core::graph::style::{Legend, label_slot};
use relatitor_core::graph::{GraphModel, NodePosition, Selection};
use relatitor_core::query::RunKind;
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, Selected, ShellLayout,
};

use super::super::ResultView;
use super::legend::chip_count;
use super::tools::matches_text;
use crate::query_runner::POLL_INTERVAL;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

const PATHS: &str = "MATCH p=(:Person)-[:WORKS_AT]->(:Company) RETURN p LIMIT 10";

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
        let path = std::env::temp_dir().join(format!(
            "relatitor-graph-view-test-{}-{n}",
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

/// Opens `path` and shows its Query tab.
fn open_query(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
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
    assert!(shell.read_with(cx, |s, _| s.query.get(id).is_some()));
    id
}

/// Runs `statement` (as `kind`) in database `id`'s Query tab and waits for it
/// to end.
fn run(
    shell: &Entity<Shell>,
    id: DatabaseId,
    statement: &str,
    kind: RunKind,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        let editor = s.query.get(id).unwrap().editor.clone();
        editor.update(cx, |e, cx| e.set_text(statement, cx));
    });
    cx.run_until_parked();
    shell.update(cx, |s, cx| s.run_query(id, kind, cx));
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
    redraw(shell, cx);
}

/// Draws the shell again, which runs `prepare` first.
fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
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

fn selection(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<Selected> {
    shell.read_with(cx, |s, _| {
        s.workspace().get(id).unwrap().selection().cloned()
    })
}

#[gpui::test]
fn a_result_of_paths_becomes_the_query_graph_with_label_slots(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);

    let model = query_graph(&shell, id, cx);
    assert_eq!(model.relationships().len(), 10, "ten WORKS_AT");
    let people = model
        .nodes()
        .iter()
        .filter(|n| n.labels == ["Person"])
        .count();
    let companies = model
        .nodes()
        .iter()
        .filter(|n| n.labels == ["Company"])
        .count();
    assert_eq!(people, 10);
    assert!((1..=10).contains(&companies));
    assert_eq!(model.nodes().len(), people + companies);
    for rel in model.relationships() {
        assert_eq!(rel.rel_type, "WORKS_AT");
        assert_eq!(model.node(&rel.from).unwrap().labels, ["Person"]);
        assert_eq!(model.node(&rel.to).unwrap().labels, ["Company"]);
    }

    let (view, legend, tab_view) = shell.read_with(cx, |s, _| {
        let tab = s.query.get(id).unwrap();
        (
            tab.views.graph.select_mode,
            match tab.views.graph.legend() {
                Legend::Labels(chips) => chips.clone(),
                other => panic!("a legend of labels, not {other:?}"),
            },
            tab.view,
        )
    });
    assert!(!view, "a drag pans until select mode is chosen");
    assert_eq!(tab_view, ResultView::Graph);
    // One chip per label, most nodes first, each in the slot its nodes draw in.
    let labels: Vec<&str> = legend.iter().map(|c| c.label.as_str()).collect();
    assert!(labels == ["Person", "Company"] || labels == ["Company", "Person"]);
    // The slots are the database's saved ones once the catalog has assigned
    // them (issue #30), and by count in the result before.
    let colours = shell.read_with(cx, |s, _| {
        s.workspace().get(id).unwrap().label_colours().cloned()
    });
    match colours.filter(|c| !c.is_empty()) {
        Some(colours) => {
            for chip in &legend {
                let want = label_slot(Some(&colours), std::slice::from_ref(&chip.label));
                assert_eq!(chip.slot, want, "{}", chip.label);
            }
        }
        None => {
            assert_eq!(legend[0].slot, 0);
            assert_eq!(legend[1].slot, 1);
        }
    }
    for chip in &legend {
        let want = if chip.label == "Person" {
            people
        } else {
            companies
        };
        assert_eq!(chip.count, want);
        for node in model.nodes().iter().filter(|n| n.labels[0] == chip.label) {
            assert_eq!(node.slot, chip.slot);
        }
    }
    // People are captioned by name, companies too.
    assert!(
        model
            .nodes()
            .iter()
            .filter(|n| n.labels == ["Person"])
            .all(|n| n.caption.starts_with("Person "))
    );
    assert!(
        model
            .nodes()
            .iter()
            .filter(|n| n.labels == ["Company"])
            .all(|n| n.caption.ends_with(" Works"))
    );
}

#[gpui::test]
fn the_same_elements_again_keep_the_model(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    // The user moved a node: it is pinned in the model.
    let first = query_graph(&shell, id, cx).nodes()[0].id.clone();
    shell.update(cx, |s, _| {
        let model = s
            .route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .graph_mut(DatabaseTab::Query)
            .unwrap();
        model.record_moves(&[NodePosition {
            id: first.clone(),
            x: 40.,
            y: -12.,
        }]);
    });
    let before = query_graph(&shell, id, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let after = query_graph(&shell, id, cx);
    assert_eq!(
        after, before,
        "the same elements keep the model and its positions"
    );
    assert!(after.node(&first).unwrap().pinned.is_some());

    // A different result replaces it.
    run(
        &shell,
        id,
        "MATCH p=(:Person)-[:LIVES_IN]->(:City) RETURN p LIMIT 5",
        RunKind::Run,
        cx,
    );
    let other = query_graph(&shell, id, cx);
    assert_eq!(other.relationships().len(), 5);
    assert!(other.nodes().iter().all(|n| n.pinned.is_none()));
}

#[gpui::test]
fn the_graph_follows_what_the_inspector_shows(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let node = query_graph(&shell, id, cx).nodes()[2].id.clone();

    // Another view (the Table) picks a node: the graph selects it.
    shell.update(cx, |s, _| {
        s.route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .select(Some(Selected::Node(node.clone())));
    });
    redraw(&shell, cx);
    assert_eq!(
        query_graph(&shell, id, cx).selection(),
        &Selection::of_nodes([node.clone()])
    );

    // A relationship type selects its relationships.
    shell.update(cx, |s, cx| {
        super::show_selection(
            s,
            id,
            Some(Selected::RelationshipType("WORKS_AT".into())),
            cx,
        )
    });
    let model = query_graph(&shell, id, cx);
    assert_eq!(model.selection().relationships.len(), 10);
    assert!(model.selection().nodes.is_empty());

    // The inspector clears: so does the graph.
    shell.update(cx, |s, cx| super::show_selection(s, id, None, cx));
    assert!(query_graph(&shell, id, cx).selection().is_empty());
}

#[gpui::test]
fn a_legend_chip_selects_its_label_and_a_second_click_clears(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);

    shell.update(cx, |s, cx| s.toggle_graph_label(id, "Person", cx));
    redraw(&shell, cx);
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Label("Person".into()))
    );
    let model = query_graph(&shell, id, cx);
    assert_eq!(model.selection().nodes.len(), 10);
    assert!(
        model
            .selection()
            .nodes
            .iter()
            .all(|id| model.node(id).unwrap().labels == ["Person"])
    );

    shell.update(cx, |s, cx| s.toggle_graph_label(id, "Person", cx));
    redraw(&shell, cx);
    assert_eq!(selection(&shell, id, cx), None);
    assert!(query_graph(&shell, id, cx).selection().is_empty());
}

#[gpui::test]
fn the_search_selects_nodes_by_caption_and_counts_them(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    assert!(
        shell.read_with(cx, |s, _| s
            .query
            .get(id)
            .unwrap()
            .views
            .graph
            .search
            .is_some()),
        "prepare makes the search field"
    );

    shell.update(cx, |s, cx| s.search_graph(id, "PERSON", cx));
    redraw(&shell, cx);
    let matches = shell.read_with(cx, |s, _| s.query.get(id).unwrap().views.graph.matches);
    assert_eq!(matches, Some(10));
    let model = query_graph(&shell, id, cx);
    assert_eq!(
        model.selection().nodes.len(),
        10,
        "the box of matches stays"
    );
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Node(model.selection().nodes[0].clone()))
    );

    shell.update(cx, |s, cx| s.search_graph(id, "zzz", cx));
    redraw(&shell, cx);
    let matches = shell.read_with(cx, |s, _| s.query.get(id).unwrap().views.graph.matches);
    assert_eq!(matches, Some(0));
    assert!(query_graph(&shell, id, cx).selection().is_empty());

    // Empty text hides the count and leaves the selection alone.
    shell.update(cx, |s, cx| s.search_graph(id, " ", cx));
    let matches = shell.read_with(cx, |s, _| s.query.get(id).unwrap().views.graph.matches);
    assert_eq!(matches, None);
}

#[gpui::test]
fn a_result_with_no_nodes_opens_on_the_table_and_empties_the_graph(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    assert!(!query_graph(&shell, id, cx).nodes().is_empty());

    run(
        &shell,
        id,
        "MATCH (p:Person) RETURN p.name AS name LIMIT 3",
        RunKind::Run,
        cx,
    );
    assert!(query_graph(&shell, id, cx).nodes().is_empty());
    let (view, legend) = shell.read_with(cx, |s, _| {
        let tab = s.query.get(id).unwrap();
        (tab.view, tab.views.graph.legend().len())
    });
    assert_eq!(view, ResultView::Table);
    assert_eq!(legend, 0);

    // An Explain runs nothing, so it draws no graph either.
    run(&shell, id, PATHS, RunKind::Run, cx);
    run(&shell, id, PATHS, RunKind::Explain, cx);
    assert!(query_graph(&shell, id, cx).nodes().is_empty());

    // A failed statement leaves the graph as it was.
    run(&shell, id, PATHS, RunKind::Run, cx);
    let before = query_graph(&shell, id, cx);
    run(&shell, id, "MATCH (n RETURN n", RunKind::Run, cx);
    assert_eq!(query_graph(&shell, id, cx), before);
}

#[gpui::test]
fn the_tools_wait_for_the_surface_and_select_mode_is_kept(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    // No surface in a headless run: zoom and fit do nothing and do not fail.
    shell.update(cx, |s, cx| {
        assert!(s.surfaces.tab_of(id).is_none());
        s.zoom_graph(id, DatabaseTab::Query, super::ZOOM_STEP, cx);
        s.fit_graph(id, DatabaseTab::Query, cx);
        s.toggle_graph_select_mode(id, DatabaseTab::Query, cx);
    });
    redraw(&shell, cx);
    let select = shell.read_with(cx, |s, cx| s.graph_select_mode(id, DatabaseTab::Query, cx));
    assert!(select);
    shell.update(cx, |s, cx| {
        s.toggle_graph_select_mode(id, DatabaseTab::Query, cx)
    });
    let select = shell.read_with(cx, |s, cx| s.graph_select_mode(id, DatabaseTab::Query, cx));
    assert!(!select);
}

#[test]
fn counts_read_as_words() {
    assert_eq!(matches_text(0), "No matches");
    assert_eq!(matches_text(1), "1 match");
    assert_eq!(matches_text(2048), "2,048 matches");
    let chip = relatitor_core::graph::result_view::LegendChip {
        label: "Person".into(),
        slot: 0,
        count: 12_408,
    };
    assert_eq!(chip_count(&chip, false), "12,408");
    assert_eq!(chip_count(&chip, true), "12,408 · selected");
}

#[test]
fn the_graph_actions_are_registered_app_only_with_no_shortcut() {
    let registry = crate::shell::registry();
    for id in [
        "graph.zoom_in",
        "graph.zoom_out",
        "graph.fit",
        "graph.toggle_select",
    ] {
        let entry = registry
            .get(id)
            .unwrap_or_else(|| panic!("{id} is registered"));
        assert_eq!(entry.maps_to, crate::shell::MapsTo::AppOnly, "{id}");
        assert!(entry.shortcuts.is_empty(), "{id} has no shortcut yet (#36)");
    }
}

/// The search field's text and the match count it shows.
fn search_state(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> (String, Option<usize>) {
    shell.read_with(cx, |s, cx| {
        let view = &s.query.get(id).unwrap().views.graph;
        let text = view.search.as_ref().unwrap().read(cx).text().to_owned();
        (text, view.matches)
    })
}

#[gpui::test]
fn a_new_graph_clears_the_search_and_the_same_one_keeps_it(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);

    // Text typed in the field: set it, then search as typing would.
    let type_search = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.update(cx, |s, cx| {
            let search = s.query.get(id).unwrap().views.graph.search.clone().unwrap();
            search.update(cx, |input, cx| input.set_text("person", cx));
            s.search_graph(id, "person", cx);
        });
        redraw(shell, cx);
    };
    type_search(&shell, cx);
    assert_eq!(search_state(&shell, id, cx), ("person".into(), Some(10)));

    // A result with other elements replaces the graph: the field empties and
    // the count is hidden.
    run(
        &shell,
        id,
        "MATCH p=(:Person)-[:LIVES_IN]->(:City) RETURN p LIMIT 5",
        RunKind::Run,
        cx,
    );
    assert_eq!(search_state(&shell, id, cx), (String::new(), None));

    // The same elements again keep the graph, the text and the selection, and
    // the count is worked out again.
    run(&shell, id, PATHS, RunKind::Run, cx);
    type_search(&shell, cx);
    let selected = query_graph(&shell, id, cx).selection().clone();
    run(&shell, id, PATHS, RunKind::Run, cx);
    assert_eq!(search_state(&shell, id, cx), ("person".into(), Some(10)));
    assert_eq!(query_graph(&shell, id, cx).selection(), &selected);
}
