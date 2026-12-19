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
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, Selected, SelectedElements, ShellLayout,
};

use super::super::ResultView;
use super::legend::chip_count;
use super::tools::matches_text;
use crate::query_runner::POLL_INTERVAL;
use crate::shell::edit::canvas::Command;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

const PATHS: &str = "MATCH p=(:Person)-[:WORKS_AT]->(:Company) RETURN p LIMIT 10";

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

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

/// A temporary folder, removed when dropped.
pub(super) struct TempFolder(PathBuf);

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
pub(super) fn basic_copy() -> Option<(TempFolder, PathBuf)> {
    fixture_copy("basic.rl")
}

fn fixture_copy(name: &str) -> Option<(TempFolder, PathBuf)> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(name);
    if !fixture.exists() {
        let reason = format!("fixture {name} has not been built; run scripts/build-fixtures.sh");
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

/// Opens `path` and shows its Query tab.
pub(super) fn open_query(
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
    assert!(shell.read_with(cx, |s, _| s.query.get(id).is_some()));
    id
}

/// Runs `statement` (as `kind`) in database `id`'s Query tab and waits for it
/// to end.
pub(super) fn run(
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
fn graph_eligibility(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        let id = open_query(&shell, &path, cx);
        // The headless host never makes a web view. Check the model chosen
        // for preparation and mounting, and the actual Query tools.
        let eligible_nodes = |tab, cx: &mut VisualTestContext| {
            shell.update(cx, |s, cx| s.select_tab(tab, cx));
            cx.run_until_parked();
            shell.read_with(cx, |s, _| {
                let db = s.workspace().active().unwrap();
                assert_eq!(db.tab(), tab);
                s.eligible_graph(db).map(|m| m.nodes().len())
            })
        };
        assert_eq!(eligible_nodes(DatabaseTab::Query, cx), None);
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
        assert_eq!(eligible_nodes(DatabaseTab::Query, cx), Some(0));
        assert!(cx.debug_bounds("graph-zoom").is_some());
        for tab in [DatabaseTab::Ask, DatabaseTab::Ontology, DatabaseTab::Schema] {
            assert_eq!(eligible_nodes(tab, cx), None);
        }
        assert_eq!(eligible_nodes(DatabaseTab::Query, cx), Some(0));
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_for_canvas(&shell, cx, |s| {
            s.workspace().get(id).unwrap().state() == &OpenState::Open
        });
        assert_eq!(eligible_nodes(DatabaseTab::Query, cx), None);
        assert!(cx.debug_bounds("graph-zoom").is_none());

        run(
            &shell,
            id,
            "MATCH (p:Person) RETURN p LIMIT 2",
            RunKind::Run,
            cx,
        );
        assert_eq!(eligible_nodes(DatabaseTab::Query, cx), Some(2));
        let graph = query_graph(&shell, id, cx);
        shell.update(cx, |s, _| {
            s.route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .set_graph(DatabaseTab::Ask, graph);
        });
        // Ask has a graph but the user hasn't switched to it.
        assert_eq!(eligible_nodes(DatabaseTab::Ask, cx), None);
        assert_eq!(eligible_nodes(DatabaseTab::Query, cx), Some(2));
    }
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

const PEOPLE: &str = "MATCH (p:Person) RETURN p LIMIT 30";
const COMPANIES: &str = "MATCH (c:Company) RETURN c LIMIT 5";

fn selected_elements(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> SelectedElements {
    shell.read_with(cx, |s, _| {
        s.workspace().get(id).unwrap().selected_elements().clone()
    })
}

fn select_many(
    shell: &Entity<Shell>,
    id: DatabaseId,
    elements: SelectedElements,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, _| {
        s.route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .select_many(elements);
    });
    redraw(shell, cx);
}

#[gpui::test]
fn a_different_result_clears_a_selection_it_does_not_show(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let person = first_with_label(&query_graph(&shell, id, cx), "Person");
    select_on_page(&shell, id, Selection::of_nodes([person.clone()]), cx);
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Node(person.into()))
    );

    // Companies only: the person is gone, so is the selection (issue #320).
    run(&shell, id, COMPANIES, RunKind::Run, cx);
    assert_eq!(selection(&shell, id, cx), None);
    assert!(selected_elements(&shell, id, cx).is_empty());
    assert!(query_graph(&shell, id, cx).selection().is_empty());
}

#[gpui::test]
fn a_result_that_still_shows_the_element_keeps_it(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let person = first_with_label(&query_graph(&shell, id, cx), "Person");
    select_on_page(&shell, id, Selection::of_nodes([person.clone()]), cx);

    // The same statement again: the node comes back, and stays selected.
    run(&shell, id, PATHS, RunKind::Run, cx);
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Node(person.as_str().into()))
    );
    assert_eq!(
        query_graph(&shell, id, cx).selection(),
        &Selection::of_nodes([person.clone()])
    );

    // A different result that holds the node keeps it too.
    run(&shell, id, PEOPLE, RunKind::Run, cx);
    let model = query_graph(&shell, id, cx);
    assert_eq!(model.nodes().len(), 30, "every person");
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Node(person.as_str().into()))
    );
    assert_eq!(model.selection(), &Selection::of_nodes([person]));
}

#[gpui::test]
fn several_selected_keep_those_the_new_result_shows(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let model = query_graph(&shell, id, cx);
    let person = first_with_label(&model, "Person");
    let company = first_with_label(&model, "Company");
    let works_at = model.relationships()[0].id.clone();
    select_many(
        &shell,
        id,
        SelectedElements::from_items([
            Selected::Relationship(works_at.into()),
            Selected::Node(company.into()),
            Selected::Node(person.as_str().into()),
        ]),
        cx,
    );

    // People only: the person stays; the company and the relationship go.
    run(&shell, id, PEOPLE, RunKind::Run, cx);
    assert_eq!(
        selected_elements(&shell, id, cx),
        SelectedElements::one(Selected::Node(person.as_str().into()))
    );
    assert_eq!(
        query_graph(&shell, id, cx).selection(),
        &Selection::of_nodes([person])
    );
}

#[gpui::test]
fn a_label_or_type_stays_selected_while_the_new_result_shows_it(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);

    // The legend chip selects the label; a result of people keeps it.
    shell.update(cx, |s, cx| s.toggle_graph_label(id, "Person", cx));
    redraw(&shell, cx);
    run(&shell, id, PEOPLE, RunKind::Run, cx);
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Label("Person".into()))
    );
    assert_eq!(query_graph(&shell, id, cx).selection().nodes.len(), 30);

    // A result with no person clears it.
    run(&shell, id, COMPANIES, RunKind::Run, cx);
    assert_eq!(selection(&shell, id, cx), None);
    assert!(query_graph(&shell, id, cx).selection().is_empty());

    // A type: kept by a result with its relationships, cleared by one without.
    run(&shell, id, PATHS, RunKind::Run, cx);
    shell.update(cx, |s, cx| {
        super::show_selection(
            s,
            id,
            Some(Selected::RelationshipType("WORKS_AT".into())),
            cx,
        )
    });
    run(
        &shell,
        id,
        "MATCH p=(:Person)-[:WORKS_AT]->(:Company) RETURN p LIMIT 3",
        RunKind::Run,
        cx,
    );
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::RelationshipType("WORKS_AT".into()))
    );
    assert_eq!(
        query_graph(&shell, id, cx).selection().relationships.len(),
        3
    );
    run(&shell, id, PEOPLE, RunKind::Run, cx);
    assert_eq!(selection(&shell, id, cx), None);
}

#[gpui::test]
fn exploring_is_not_a_different_result(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let person = first_with_label(&query_graph(&shell, id, cx), "Person");
    select_on_page(&shell, id, Selection::of_nodes([person.clone()]), cx);
    let want = Some(Selected::Node(person.into()));

    shell.update(cx, |s, cx| s.expand_selected(id, cx));
    settle_expansion(&shell, id, cx);
    assert_eq!(selection(&shell, id, cx), want, "after expanding");

    shell.update(cx, |s, cx| s.toggle_label_hidden(id, "Company", cx));
    redraw(&shell, cx);
    assert_eq!(selection(&shell, id, cx), want, "after hiding a label");

    shell.update(cx, |s, cx| s.set_graph_layout(id, Layout::Hierarchical, cx));
    shell.update(cx, |s, cx| s.relayout_graph(id, cx));
    redraw(&shell, cx);
    assert_eq!(selection(&shell, id, cx), want, "after a layout change");

    shell.update(cx, |s, cx| s.reset_graph_view(id, cx));
    redraw(&shell, cx);
    assert_eq!(selection(&shell, id, cx), want, "after Reset view");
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
            .select(Some(Selected::Node(node.as_str().into())));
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
        Some(Selected::Node(model.selection().nodes[0].clone().into()))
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
fn pinning_moves_the_graph_out_of_every_unpinned_view(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    assert!(!query_graph(&shell, id, cx).nodes().is_empty());
    shell.update(cx, |s, cx| {
        s.show_result_view(id, ResultView::Table, cx);
        s.pin_result(id, cx);
    });
    redraw(&shell, cx);
    assert!(cx.debug_bounds("pin-view").is_some());
    shell.update(cx, |s, cx| {
        let pin = s.query.get(id).unwrap().history.shown().unwrap().id;
        s.close_pin(id, pin, cx);
    });
    redraw(&shell, cx);
    assert!(query_graph(&shell, id, cx).nodes().is_empty());
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Explore, cx));
    redraw(&shell, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    for view in ResultView::ALL {
        shell.update(cx, |s, cx| {
            s.show_result_view(id, view, cx);
            super::restyle(s, id, cx);
        });
        redraw(&shell, cx);
        let model = query_graph(&shell, id, cx);
        assert!(model.nodes().is_empty(), "{view:?}");
        assert!(model.relationships().is_empty(), "{view:?}");
        assert!(cx.debug_bounds("pin-view").is_none());
    }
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
    assert_eq!(chip_count(&chip, false, false), "12,408");
    assert_eq!(chip_count(&chip, true, false), "12,408 · selected");
    assert_eq!(chip_count(&chip, false, true), "12,408 · hidden");
    assert_eq!(chip_count(&chip, true, true), "12,408 · selected · hidden");
    // A hidden label the graph holds none of has no count (issue #281).
    let none = relatitor_core::graph::result_view::LegendChip { count: 0, ..chip };
    assert_eq!(chip_count(&none, false, true), "hidden");
    assert_eq!(chip_count(&none, true, true), "selected · hidden");
    assert_eq!(chip_count(&none, false, false), "0");
    assert_eq!(
        super::legend::eye_tip("Person", false),
        "Hide Person from the graph"
    );
    assert_eq!(
        super::legend::eye_tip("Person", true),
        "Show Person in the graph"
    );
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

// ---- exploring (issue #33) --------------------------------------------------

use relatitor_core::graph::Point;
use relatitor_core::graph::bridge::{FromPage, Layout, SelectionSource, Target};
use relatitor_core::inspect::expand::{ExpandRequest, Expansion, load_expansion};
use relatitor_core::session::{Params, RunOptions};

use crate::query_runner::RunState;

/// Whether database `id`'s expansion runner is reading.
fn expanding(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> bool {
    shell.read_with(cx, |s, cx| {
        s.query
            .get(id)
            .unwrap()
            .views
            .graph
            .expand
            .as_ref()
            .is_some_and(|runner| runner.read(cx).is_busy())
    })
}

/// Waits for database `id`'s expansion to end, and draws again.
fn settle_expansion(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if !expanding(shell, id, cx) {
            break;
        }
        assert!(started.elapsed() < PATIENCE, "the expansion did not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    redraw(shell, cx);
}

/// Selects exactly `selection` on database `id`'s Query graph, as a click or
/// a box on the page does.
fn select_on_page(
    shell: &Entity<Shell>,
    id: DatabaseId,
    selection: Selection,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        s.handle_page_event(
            id,
            DatabaseTab::Query,
            &FromPage::SelectionChanged {
                selection,
                source: SelectionSource::Click,
            },
            cx,
        )
    });
    redraw(shell, cx);
}

/// The ids of a model's nodes and relationships, sorted.
fn element_ids(model: &GraphModel) -> (Vec<String>, Vec<String>) {
    let mut nodes: Vec<String> = model.nodes().iter().map(|n| n.id.clone()).collect();
    let mut rels: Vec<String> = model.relationships().iter().map(|r| r.id.clone()).collect();
    nodes.sort();
    rels.sort();
    (nodes, rels)
}

/// What an expansion of `request` reads, straight from the session.
fn read_expansion(
    shell: &Entity<Shell>,
    id: DatabaseId,
    request: ExpandRequest,
    cx: &mut VisualTestContext,
) -> Expansion {
    let pending = shell.read_with(cx, |s, _| {
        let session = s.workspace().get(id).and_then(|db| db.session()).unwrap();
        load_expansion(session, request, RunOptions::default())
    });
    pending.wait().expect("the expansion reads")
}

fn view_notice(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<String> {
    shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.notice.clone()
    })
}

fn exploration_empty(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> bool {
    shell.read_with(cx, |s, _| {
        s.query
            .get(id)
            .unwrap()
            .views
            .graph
            .exploration()
            .is_empty()
    })
}

fn first_with_label(model: &GraphModel, label: &str) -> String {
    model
        .nodes()
        .iter()
        .find(|n| n.labels == [label])
        .unwrap_or_else(|| panic!("a node labelled {label}"))
        .id
        .clone()
}

#[gpui::test]
fn expanding_a_node_adds_its_neighbours_once(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let before = query_graph(&shell, id, cx);
    let node = first_with_label(&before, "Person");
    select_on_page(&shell, id, Selection::of_nodes([node.clone()]), cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.selected_node(id)),
        node.parse().ok()
    );

    // The action, as the tools' Expand button and `graph.expand` run it.
    shell.update(cx, |s, cx| s.expand_selected(id, cx));
    assert!(
        expanding(&shell, id, cx),
        "the expansion reads on its runner"
    );
    assert!(
        !shell.read_with(cx, |s, cx| s
            .query
            .get(id)
            .unwrap()
            .runner
            .read(cx)
            .is_busy()),
        "the statement runner is left alone"
    );
    settle_expansion(&shell, id, cx);

    let read = read_expansion(&shell, id, ExpandRequest::all(node.parse().unwrap()), cx);
    assert!(!read.neighbours.is_empty());
    let after = query_graph(&shell, id, cx);
    let (mut want_nodes, mut want_rels) = element_ids(&before);
    for n in &read.neighbours {
        want_nodes.push(n.node.id.to_string());
        want_rels.push(n.relationship.id.to_string());
    }
    want_nodes.sort();
    want_nodes.dedup();
    want_rels.sort();
    want_rels.dedup();
    assert_eq!(element_ids(&after), (want_nodes, want_rels));
    // The nodes that were there keep their captions.
    for n in before.nodes() {
        assert_eq!(after.node(&n.id).unwrap().caption, n.caption);
    }

    // The same expansion again adds nothing, and says so.
    shell.update(cx, |s, cx| s.expand_selected(id, cx));
    settle_expansion(&shell, id, cx);
    assert_eq!(
        element_ids(&query_graph(&shell, id, cx)),
        element_ids(&after)
    );
    assert_eq!(
        view_notice(&shell, id, cx).as_deref(),
        Some(super::explore::NOTHING_NEW_TEXT)
    );

    // A restyle keeps what was added.
    shell.update(cx, |s, cx| super::restyle(s, id, cx));
    assert_eq!(
        element_ids(&query_graph(&shell, id, cx)),
        element_ids(&after)
    );
    // So does the same result again.
    run(&shell, id, PATHS, RunKind::Run, cx);
    assert_eq!(
        element_ids(&query_graph(&shell, id, cx)),
        element_ids(&after)
    );
    assert!(!exploration_empty(&shell, id, cx));
    // A different result starts afresh.
    run(
        &shell,
        id,
        "MATCH p=(:Person)-[:WORKS_AT]->(:Company) RETURN p LIMIT 3",
        RunKind::Run,
        cx,
    );
    assert_eq!(query_graph(&shell, id, cx).relationships().len(), 3);
    assert!(exploration_empty(&shell, id, cx));
}

#[gpui::test]
fn a_double_click_on_a_node_expands_it(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let before = query_graph(&shell, id, cx);
    let company = first_with_label(&before, "Company");
    let double_click = FromPage::NodeDoubleClick {
        at: None,
        id: company.clone(),
        modifiers: Default::default(),
    };
    // On another tab's graph a double click does nothing here.
    shell.update(cx, |s, cx| {
        s.handle_page_event(id, DatabaseTab::Overview, &double_click, cx)
    });
    assert!(!expanding(&shell, id, cx));
    shell.update(cx, |s, cx| {
        s.handle_page_event(id, DatabaseTab::Query, &double_click, cx)
    });
    settle_expansion(&shell, id, cx);
    let read = read_expansion(&shell, id, ExpandRequest::all(company.parse().unwrap()), cx);
    assert!(!read.neighbours.is_empty());
    let after = query_graph(&shell, id, cx);
    for n in &read.neighbours {
        assert!(after.node(&n.node.id.to_string()).is_some());
        assert!(after.relationship(&n.relationship.id.to_string()).is_some());
    }
}

#[gpui::test]
fn a_large_expansion_asks_first_and_runs_only_when_confirmed(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let before = query_graph(&shell, id, cx);
    let node = first_with_label(&before, "Company");
    // A limit the view is at already: any expansion could pass it.
    shell.update(cx, |s, _| {
        s.query.get_mut(id).unwrap().views.graph.view_limit = Some(before.nodes().len());
    });
    select_on_page(&shell, id, Selection::of_nodes([node.clone()]), cx);
    shell.update(cx, |s, cx| s.expand_selected(id, cx));
    redraw(&shell, cx);
    let pending = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.pending.clone()
    });
    let (request, warning) = pending.expect("the view asks first");
    assert_eq!(request, ExpandRequest::all(node.parse().unwrap()));
    assert_eq!(warning.in_view, before.nodes().len());
    assert!(!expanding(&shell, id, cx), "nothing runs until confirmed");
    assert!(cx.debug_bounds("graph-expand-anyway").is_some());

    // Cancel: nothing ran, nothing changed.
    let cancel = cx.debug_bounds("graph-expand-cancel").expect("Cancel");
    cx.simulate_click(cancel.center(), gpui::Modifiers::none());
    redraw(&shell, cx);
    assert!(shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.pending.is_none()
    }));
    assert!(!expanding(&shell, id, cx));
    assert_eq!(
        element_ids(&query_graph(&shell, id, cx)),
        element_ids(&before)
    );

    // Asked again and confirmed: it runs.
    shell.update(cx, |s, cx| s.expand_selected(id, cx));
    redraw(&shell, cx);
    let confirm = cx
        .debug_bounds("graph-expand-anyway")
        .expect("Expand anyway");
    cx.simulate_click(confirm.center(), gpui::Modifiers::none());
    settle_expansion(&shell, id, cx);
    assert!(query_graph(&shell, id, cx).nodes().len() > before.nodes().len());
}

#[gpui::test]
fn removing_from_the_view_runs_nothing_and_keeps_the_store(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let stored = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        let pending = shell.read_with(cx, |s, _| {
            s.workspace()
                .get(id)
                .and_then(|db| db.session())
                .unwrap()
                .run(
                    "MATCH (n) OPTIONAL MATCH (n)-[r]->() RETURN count(DISTINCT n), count(r)",
                    Params::new(),
                    RunOptions::default(),
                )
        });
        format!("{:?}", pending.wait().unwrap().rows)
    };
    let in_store = stored(&shell, cx);
    let before = query_graph(&shell, id, cx);
    let gone: Vec<String> = before
        .nodes()
        .iter()
        .take(2)
        .map(|n| n.id.clone())
        .collect();
    select_on_page(&shell, id, Selection::of_nodes(gone.clone()), cx);

    shell.update(cx, |s, cx| s.remove_from_view(id, cx));
    redraw(&shell, cx);
    // Nothing was sent to the session: both runners are idle.
    shell.read_with(cx, |s, cx| {
        let tab = s.query.get(id).unwrap();
        assert!(!tab.runner.read(cx).is_busy());
        assert!(
            tab.views
                .graph
                .expand
                .as_ref()
                .is_none_or(|r| matches!(r.read(cx).state(), RunState::Idle))
        );
    });
    let after = query_graph(&shell, id, cx);
    for gone in &gone {
        assert!(after.node(gone).is_none());
        assert!(
            after
                .relationships()
                .iter()
                .all(|r| &r.from != gone && &r.to != gone)
        );
    }
    assert_eq!(after.nodes().len(), before.nodes().len() - 2);
    assert_eq!(selection(&shell, id, cx), None);
    assert_eq!(stored(&shell, cx), in_store, "the store is as it was");

    // A restyle keeps them out.
    shell.update(cx, |s, cx| super::restyle(s, id, cx));
    assert_eq!(
        element_ids(&query_graph(&shell, id, cx)),
        element_ids(&after)
    );
    // Reset brings the result back as it came.
    shell.update(cx, |s, cx| s.reset_graph_view(id, cx));
    assert_eq!(
        element_ids(&query_graph(&shell, id, cx)),
        element_ids(&before)
    );
    assert!(exploration_empty(&shell, id, cx));
}

#[gpui::test]
fn a_legend_eye_hides_and_shows_a_label(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    redraw(&shell, cx);
    let before = query_graph(&shell, id, cx);

    // The eye is its own hit target: it hides, and does not select.
    let eye = cx
        .debug_bounds("legend-eye-Company")
        .expect("the eye is drawn");
    cx.simulate_click(eye.center(), gpui::Modifiers::none());
    redraw(&shell, cx);
    assert_eq!(selection(&shell, id, cx), None);
    let hidden = query_graph(&shell, id, cx);
    assert!(!hidden.nodes().is_empty());
    assert!(hidden.nodes().iter().all(|n| n.labels != ["Company"]));
    assert!(
        hidden.relationships().is_empty(),
        "WORKS_AT ends at a company"
    );
    // The chip stays.
    let legend = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.legend().clone()
    });
    match legend {
        Legend::Labels(chips) => assert!(chips.iter().any(|c| c.label == "Company")),
        other => panic!("a legend of labels, not {other:?}"),
    }
    assert!(cx.debug_bounds("legend-chip-Company").is_some());

    // The chip's words still select.
    shell.update(cx, |s, cx| s.toggle_graph_label(id, "Person", cx));
    assert_eq!(
        selection(&shell, id, cx),
        Some(Selected::Label("Person".into()))
    );

    // Shown again: every element is back.
    shell.update(cx, |s, cx| s.toggle_label_hidden(id, "Company", cx));
    redraw(&shell, cx);
    assert_eq!(
        element_ids(&query_graph(&shell, id, cx)),
        element_ids(&before)
    );

    // Every label hidden: the legend stays to undo it.
    shell.update(cx, |s, cx| {
        s.toggle_label_hidden(id, "Company", cx);
        s.toggle_label_hidden(id, "Person", cx);
    });
    redraw(&shell, cx);
    assert!(query_graph(&shell, id, cx).nodes().is_empty());
    assert!(cx.debug_bounds("legend-eye-Person").is_some());
}

#[gpui::test]
fn with_colour_by_on_the_legend_draws_the_groups_and_the_other_labels(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    redraw(&shell, cx);
    let company = query_graph(&shell, id, cx)
        .nodes()
        .iter()
        .find(|n| n.labels == ["Company"])
        .map(|n| n.slot)
        .expect("a company");
    assert_ne!(
        company,
        relatitor_core::graph::LABEL_SLOTS,
        "Company has a slot"
    );

    shell.update(cx, |s, cx| {
        s.change_preferences(
            id,
            |p| p.graph_style.set_colour_by("Person", Some("name".into())),
            cx,
        )
    });
    redraw(&shell, cx);
    let legend = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.legend().clone()
    });
    let Legend::Groups { groups, labels, .. } = legend else {
        panic!("a legend of groups, not {legend:?}");
    };
    // Company keeps its colour, and the groups do not take it.
    assert!(
        labels
            .iter()
            .any(|c| c.label == "Company" && c.slot == company),
        "{labels:?}"
    );
    assert!(labels.iter().all(|c| c.label != "Person"));
    assert!(groups.iter().all(|g| g.slot != company), "{groups:?}");
    assert!(
        query_graph(&shell, id, cx)
            .nodes()
            .iter()
            .filter(|n| n.labels == ["Company"])
            .all(|n| n.slot == company)
    );

    // Both parts are drawn, and the other labels' chips have their eyes.
    assert!(cx.debug_bounds("legend-colour-by").is_some());
    assert!(cx.debug_bounds("legend-labels").is_some());
    assert!(cx.debug_bounds("legend-chip-Person").is_some(), "the head");
    assert!(cx.debug_bounds("legend-chip-Company").is_some());
    let eye = cx
        .debug_bounds("legend-eye-Company")
        .expect("the eye is drawn");

    // Hiding Company from its chip still works, and its chip stays.
    cx.simulate_click(eye.center(), gpui::Modifiers::none());
    redraw(&shell, cx);
    let hidden = query_graph(&shell, id, cx);
    assert!(!hidden.nodes().is_empty());
    assert!(hidden.nodes().iter().all(|n| n.labels != ["Company"]));
    assert!(cx.debug_bounds("legend-chip-Company").is_some());
    shell.update(cx, |s, cx| s.toggle_label_hidden(id, "Company", cx));
    redraw(&shell, cx);
    assert!(
        query_graph(&shell, id, cx)
            .nodes()
            .iter()
            .any(|n| n.labels == ["Company"])
    );
}

#[gpui::test]
fn the_layout_and_the_tip_belong_to_the_query_graph(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.graph_layout(id)),
        Layout::ForceDirected
    );
    shell.update(cx, |s, cx| s.set_graph_layout(id, Layout::Hierarchical, cx));
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
    redraw(&shell, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    redraw(&shell, cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.graph_layout(id)),
        Layout::Hierarchical
    );

    // Re-run layout lets every pinned node go.
    let node = first_with_label(&query_graph(&shell, id, cx), "Person");
    let moved = FromPage::NodesMoved {
        positions: vec![NodePosition {
            id: node.clone(),
            x: 5.,
            y: 6.,
        }],
        trusted: true,
    };
    shell.update(cx, |s, cx| {
        s.handle_page_event(id, DatabaseTab::Query, &moved, cx)
    });
    assert!(
        query_graph(&shell, id, cx)
            .node(&node)
            .unwrap()
            .pinned
            .is_some()
    );
    assert!(!exploration_empty(&shell, id, cx), "the pin is kept");
    shell.update(cx, |s, cx| s.relayout_graph(id, cx));
    assert!(
        query_graph(&shell, id, cx)
            .nodes()
            .iter()
            .all(|n| n.pinned.is_none())
    );

    // The tip follows the page's hover, for the Query graph only.
    let hover = |target: Option<Target>| FromPage::Hover {
        at: target.as_ref().map(|_| Point { x: 10., y: 20. }),
        target,
    };
    let on_node = hover(Some(Target::Node { id: node.clone() }));
    shell.update(cx, |s, cx| {
        s.handle_page_event(id, DatabaseTab::Overview, &on_node, cx)
    });
    assert!(shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.hover.is_none()
    }));
    shell.update(cx, |s, cx| {
        s.handle_page_event(id, DatabaseTab::Query, &on_node, cx)
    });
    let tip = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.hover.clone()
    });
    assert_eq!(
        tip,
        Some(super::explore::HoverTip {
            target: Target::Node { id: node.clone() },
            at: Point { x: 10., y: 20. },
        })
    );
    shell.update(cx, |s, cx| {
        s.handle_page_event(id, DatabaseTab::Query, &hover(None), cx)
    });
    assert!(shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.hover.is_none()
    }));
}

#[gpui::test]
fn the_tools_count_what_is_in_view(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    redraw(&shell, cx);
    for selector in [
        "graph-counts",
        "graph-expand",
        "graph-remove",
        "graph-layout",
        "graph-relayout",
        "graph-reset",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} is drawn");
    }
}

#[test]
fn the_exploring_actions_are_registered_without_shortcuts() {
    let registry = crate::shell::registry();
    let expand = registry.get("graph.expand").expect("graph.expand");
    assert_eq!(
        expand.maps_to,
        crate::shell::MapsTo::Relate("MATCH … WHERE id(n) = $id · bounded neighbours")
    );
    for id in [
        "graph.expand",
        "graph.remove_from_view",
        "graph.reset_view",
        "graph.layout_force",
        "graph.layout_hierarchy",
        "graph.relayout",
    ] {
        let entry = registry
            .get(id)
            .unwrap_or_else(|| panic!("{id} is registered"));
        assert!(entry.shortcuts.is_empty(), "{id} has no shortcut yet (#36)");
        assert!(!entry.title.to_lowercase().contains("query"), "{id}");
        if id != "graph.expand" {
            assert_eq!(entry.maps_to, crate::shell::MapsTo::AppOnly, "{id}");
        }
    }
    assert_eq!(
        super::explore::capped_text(100),
        "Showing the first 100 neighbours. Expand a relationship group in the inspector for others."
    );
}

// ---- the search count follows a caption change (issue #250) ----------------

/// Sets the search field's text and searches, as typing would.
fn type_search(shell: &Entity<Shell>, id: DatabaseId, text: &str, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| {
        let search = s.query.get(id).unwrap().views.graph.search.clone().unwrap();
        search.update(cx, |input, cx| input.set_text(text, cx));
        s.search_graph(id, text, cx);
    });
    redraw(shell, cx);
}

/// Sets the caption property of `label` as the style panel's caption chips
/// do: None is Auto.
fn caption_by(
    shell: &Entity<Shell>,
    id: DatabaseId,
    label: &str,
    property: Option<&str>,
    cx: &mut VisualTestContext,
) {
    let label = label.to_owned();
    let property = property.map(str::to_owned);
    shell.update(cx, |s, cx| {
        s.change_preferences(
            id,
            move |p| p.graph_style.label_mut(&label).caption = property,
            cx,
        )
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_caption_change_recounts_the_search_matches(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    assert!(
        shell.read_with(cx, |s, _| s
            .workspace()
            .get(id)
            .is_some_and(|db| db.label_colours().is_some())),
        "the preferences are loaded, so the style panel can change them"
    );

    // People are captioned by name: "Person 00" and so on.
    type_search(&shell, id, "person", cx);
    assert_eq!(search_state(&shell, id, cx), ("person".into(), Some(10)));
    let selected = query_graph(&shell, id, cx).selection().clone();
    assert_eq!(selected.nodes.len(), 10);

    // Captioned by age, no person's caption holds "person": the count says so
    // at once, with no new result, and the selection is left alone.
    caption_by(&shell, id, "Person", Some("age"), cx);
    assert_eq!(search_state(&shell, id, cx), ("person".into(), Some(0)));
    assert_eq!(query_graph(&shell, id, cx).selection(), &selected);

    // Back to Auto: the names again.
    caption_by(&shell, id, "Person", None, cx);
    assert_eq!(search_state(&shell, id, cx), ("person".into(), Some(10)));

    // With no search text there is no count, whatever the captions.
    type_search(&shell, id, " ", cx);
    assert_eq!(search_state(&shell, id, cx).1, None);
    caption_by(&shell, id, "Person", Some("age"), cx);
    assert_eq!(search_state(&shell, id, cx).1, None);
}

#[test]
fn match_count_counts_only_with_search_text() {
    use relatitor_core::graph::GraphNode;
    use std::collections::HashMap;

    let mut model = GraphModel::new();
    let node = |id: &str, caption: &str| GraphNode {
        id: id.into(),
        labels: vec!["Person".into()],
        caption: caption.into(),
        slot: 0,
        size: 1.,
        pinned: None,
        amount: None,
    };
    model
        .add(vec![node("1", "Ada"), node("2", "Grace")], Vec::new())
        .unwrap();
    let mut captions = HashMap::new();
    assert_eq!(super::match_count(&model, &captions, ""), None);
    assert_eq!(super::match_count(&model, &captions, "  "), None);
    assert_eq!(super::match_count(&model, &captions, "a"), Some(2));
    assert_eq!(super::match_count(&model, &captions, "ADA"), Some(1));
    // The full captions win over the drawn ones.
    captions.insert("2".to_owned(), "Grace Hopper".to_owned());
    assert_eq!(super::match_count(&model, &captions, "hop"), Some(1));
    assert_eq!(super::match_count(&model, &captions, "zz"), Some(0));
}

/// The chip of `label` in database `id`'s legend, if it has one.
fn legend_chip(
    shell: &Entity<Shell>,
    id: DatabaseId,
    label: &str,
    cx: &mut VisualTestContext,
) -> Option<relatitor_core::graph::result_view::LegendChip> {
    let legend = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().views.graph.legend().clone()
    });
    let chips = match legend {
        Legend::Labels(chips) => chips,
        Legend::Groups { labels, .. }
        | Legend::Amounts { labels, .. }
        | Legend::Status { labels, .. } => labels,
    };
    chips.into_iter().find(|c| c.label == label)
}

fn is_hidden(
    shell: &Entity<Shell>,
    id: DatabaseId,
    label: &str,
    cx: &mut VisualTestContext,
) -> bool {
    shell.read_with(cx, |s, _| {
        s.query
            .get(id)
            .unwrap()
            .views
            .graph
            .exploration()
            .is_hidden(label)
    })
}

#[gpui::test]
fn a_hidden_label_stays_hidden_across_results(cx: &mut TestAppContext) {
    // Issue #281: hidden labels are kept while the database is open; what
    // was added, removed and pinned still starts afresh.
    const B: &str = "MATCH (p:Person)-[:WORKS_AT]->(c:Company) RETURN p, c LIMIT 3";
    const C: &str = "MATCH (p:Person) RETURN p LIMIT 4";
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);

    // A: people and companies. Hide Company, then expand a person.
    run(&shell, id, PATHS, RunKind::Run, cx);
    shell.update(cx, |s, cx| s.toggle_label_hidden(id, "Company", cx));
    redraw(&shell, cx);
    let a = query_graph(&shell, id, cx);
    assert!(a.nodes().iter().all(|n| n.labels != ["Company"]));
    let person = first_with_label(&a, "Person");
    select_on_page(&shell, id, Selection::of_nodes([person]), cx);
    shell.update(cx, |s, cx| s.expand_selected(id, cx));
    settle_expansion(&shell, id, cx);
    let expanded = query_graph(&shell, id, cx);
    assert!(
        expanded.nodes().len() > a.nodes().len(),
        "the expansion added neighbours"
    );

    // B, a different statement that holds companies: they stay hidden, and
    // the expansion made on A is gone.
    run(&shell, id, B, RunKind::Run, cx);
    let b = query_graph(&shell, id, cx);
    assert!(!b.nodes().is_empty());
    assert!(b.nodes().iter().all(|n| n.labels == ["Person"]));
    assert!(b.nodes().len() <= 3, "only B's people: {}", b.nodes().len());
    assert!(is_hidden(&shell, id, "Company", cx));
    shell.read_with(cx, |s, _| {
        let exploration = s.query.get(id).unwrap().views.graph.exploration();
        assert!(exploration.added().nodes.is_empty());
        assert!(exploration.added().relationships.is_empty());
    });
    let chip = legend_chip(&shell, id, "Company", cx).expect("Company keeps its chip");
    assert!(chip.count > 0);
    assert!(chip_count(&chip, false, true).ends_with(" · hidden"));
    assert!(cx.debug_bounds("legend-chip-Company").is_some());

    // C holds no company: the chip is still drawn, with no count, so that
    // the label can be shown again.
    run(&shell, id, C, RunKind::Run, cx);
    assert!(is_hidden(&shell, id, "Company", cx));
    let chip = legend_chip(&shell, id, "Company", cx).expect("the hidden chip stays");
    assert_eq!(chip.count, 0);
    assert_eq!(chip_count(&chip, false, true), "hidden");
    assert!(cx.debug_bounds("legend-chip-Company").is_some());

    // Its eye shows it again; with no company in C, the chip then goes.
    let eye = cx
        .debug_bounds("legend-eye-Company")
        .expect("the eye is drawn");
    cx.simulate_click(eye.center(), gpui::Modifiers::none());
    redraw(&shell, cx);
    assert!(!is_hidden(&shell, id, "Company", cx));
    assert!(legend_chip(&shell, id, "Company", cx).is_none());
    assert!(cx.debug_bounds("legend-chip-Company").is_none());

    // B again: its companies are in the graph.
    run(&shell, id, B, RunKind::Run, cx);
    assert!(
        query_graph(&shell, id, cx)
            .nodes()
            .iter()
            .any(|n| n.labels == ["Company"])
    );
    assert!(exploration_empty(&shell, id, cx));
}

#[gpui::test]
fn graph_popups_use_the_clicked_target_and_consume_the_dismissing_click(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let before = query_graph(&shell, id, cx);
    let company = first_with_label(&before, "Company");
    let at = Point { x: 580., y: 400. };
    let open = |cx: &mut VisualTestContext, target: Option<Target>| {
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.open_graph_menu(id, DatabaseTab::Query, at, target, window, cx);
            })
        });
        cx.run_until_parked();
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        open(
            cx,
            Some(Target::Node {
                id: company.clone(),
            }),
        );
        assert!(cx.debug_bounds("graph-menu-graph.expand").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));
        open(cx, None);
        assert!(cx.debug_bounds("graph-menu-graph.fit").is_some());
        assert!(cx.debug_bounds("graph-menu-graph.expand").is_none());
        cx.simulate_click(gpui::point(px(520.), px(350.)), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));
        assert_eq!(
            element_ids(&query_graph(&shell, id, cx)),
            element_ids(&before)
        );
    }
    let rel = before.relationships()[0].id.clone();
    open(cx, Some(Target::Relationship { id: rel.clone() }));
    assert!(cx.debug_bounds("graph-menu-graph.expand").is_none());
    let remove = cx
        .debug_bounds("graph-menu-graph.remove_from_view")
        .unwrap();
    cx.simulate_click(remove.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let after = query_graph(&shell, id, cx);
    assert!(after.relationship(&rel).is_none());
    assert_eq!(after.nodes().len(), before.nodes().len());
    open(cx, Some(Target::Relationship { id: rel }));
    assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));
    open(
        cx,
        Some(Target::Node {
            id: company.clone(),
        }),
    );
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(
        query_graph(&shell, id, cx).selection(),
        &Selection::of_nodes([company])
    );
}

#[gpui::test]
fn graph_editor_fields_accept_text_and_escape_in_both_themes(cx: &mut TestAppContext) {
    use relatitor_core::graph::bridge::{Popup, PopupField, PopupItem, PopupKind};
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|window, cx| {
            theme::set_choice_unsaved(choice, cx);
            shell.update(cx, |s, cx| {
                s.show_graph_popup(
                    id,
                    DatabaseTab::Query,
                    None,
                    Popup {
                        id: 0,
                        at: Point { x: 440., y: 315. },
                        kind: PopupKind::Editor,
                        title: "Edit property".into(),
                        fields: vec![PopupField {
                            label: "Name".into(),
                            value: "Renée".into(),
                        }],
                        items: vec![PopupItem {
                            action: "stage".into(),
                            label: "Stage".into(),
                            enabled: true,
                        }],
                    },
                    window,
                    cx,
                );
            });
        });
        cx.run_until_parked();
        assert!(shell.read_with(cx, |s, _| s.graph_menu_open()));
        cx.simulate_keystrokes("a b c escape");
        cx.run_until_parked();
        assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));
    }
}

#[track_caller]
fn wait_for_canvas(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    ready: impl Fn(&Shell) -> bool,
) {
    let started = Instant::now();
    while !shell.read_with(cx, |s, _| ready(s)) {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        assert!(started.elapsed() < PATIENCE, "waiting for canvas");
        std::thread::sleep(Duration::from_millis(5));
    }
    redraw(shell, cx);
}

fn wait_for_inspector(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    let started = Instant::now();
    while shell.read_with(cx, |s, cx| s.inspector.get(id).unwrap().is_busy(cx)) {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        assert!(started.elapsed() < PATIENCE, "waiting for inspector");
        std::thread::sleep(Duration::from_millis(5));
    }
    redraw(shell, cx);
}

fn wait_for_properties(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    wait_for_canvas(shell, cx, |s| s.property_target_current(id));
    wait_for_inspector(shell, id, cx);
    let bounds = cx
        .debug_bounds("graph-property-panel")
        .expect("property editor");
    assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
    assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
}

fn open_properties(
    shell: &Entity<Shell>,
    id: DatabaseId,
    target: Target,
    cx: &mut VisualTestContext,
) {
    cx.simulate_accessibility_activation();
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.open_graph_menu(
                id,
                DatabaseTab::Query,
                Point { x: 500., y: 370. },
                Some(target),
                window,
                cx,
            )
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("graph-menu-graph.edit").is_some());
    // Edit property is directly above Stage deletion for either kind.
    cx.simulate_keystrokes("up up enter");
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.property_target_current(id)));
    wait_for_properties(shell, id, cx);
}

fn replace_and_submit(text: &str, cx: &mut VisualTestContext) {
    use crate::shell::tests::press;
    press(
        if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        },
        cx,
    );
    cx.simulate_input(text);
    press("enter", cx);
}

#[gpui::test]
fn property_target_keyboard_edits_and_cancel(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    use relatitor_core::result::Value;
    const PEOPLE: &str = "MATCH (p:Person) RETURN p LIMIT 3";
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(theme, cx));
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
        run(&shell, id, PEOPLE, RunKind::Run, cx);
        let person = Target::Node { id: "20".into() };
        let chosen = Selection::of_nodes(["20"]);
        assert!(query_graph(&shell, id, cx).selection().is_empty());
        open_properties(&shell, id, person.clone(), cx);
        let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
        for text in [
            "Person 00 · Person · #20",
            "Edit active · BOOLEAN · false",
            "Edit age · INTEGER · 22",
            "Edit name · STRING · Person 00",
        ] {
            assert!(tree.contains(text), "{text}");
        }
        assert_eq!(query_graph(&shell, id, cx).selection(), &chosen);
        press("tab", cx);
        assert_eq!(focused_label(cx), "Add property");
        press("tab tab", cx);
        assert_eq!(focused_label(cx), "Edit active · BOOLEAN · false");
        press("enter", cx);
        assert!(cx.debug_bounds("inspector-boolean-1").is_some());
        let set_true = |cx: &mut VisualTestContext| {
            press("tab tab enter", cx);
            press("tab tab", cx);
            assert_eq!(focused_label(cx), "Stage");
            let bounds = cx.debug_bounds("inspector-stage").unwrap();
            assert!(bounds.bottom() < px(800.) && bounds.right() < px(1280.));
            press("enter", cx);
        };
        set_true(cx);
        let checked = |n, cx: &mut VisualTestContext| {
            wait_for_canvas(&shell, cx, |s| {
                s.edits.stage(id).unwrap().len() == n && s.edits.validation(id).is_some()
            });
            assert_eq!(query_graph(&shell, id, cx).selection(), &chosen);
        };
        checked(1, cx);
        open_properties(&shell, id, person.clone(), cx);
        assert!(
            cx.update(|w, _| w.debug_a11y_tree_json().unwrap())
                .contains("Edit active · BOOLEAN · true")
        );
        press("tab enter", cx);
        cx.simulate_input("reviewed");
        press("tab tab tab tab enter", cx);
        set_true(cx);
        checked(2, cx);
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage(id).unwrap();
            for (i, key) in ["active", "reviewed"].into_iter().enumerate() {
                assert_eq!(
                    stage.at(i).unwrap().description(),
                    format!("Set {key} on node #20")
                );
                assert_eq!(stage.compile()[i].params["value"], Value::Boolean(true));
                let diff = s.edits.validation(id).unwrap().property_diff(i).unwrap();
                assert!(diff.caption.contains("Person 00"));
            }
            s.open_review(id, cx);
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("review-description-1").is_some());
        press("escape", cx);

        // Another inspection and a duplicate graph caption must not change
        // which element is edited. Cancel restores that earlier inspection.
        shell.update(cx, |s, cx| {
            let model = s
                .route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .graph_mut(DatabaseTab::Query)
                .unwrap();
            let mut neighbour = model.node("21").unwrap().clone();
            neighbour
                .caption
                .clone_from(&model.node("20").unwrap().caption);
            model.update(vec![neighbour], vec![]).unwrap();
            cx.notify();
        });
        let prior = Selection::of_nodes(["21"]);
        select_on_page(&shell, id, prior.clone(), cx);
        open_properties(&shell, id, person.clone(), cx);
        press("tab enter", cx);
        cx.simulate_input("active");
        press("enter", cx);
        assert!(cx.debug_bounds("inspector-field-message").is_some());
        assert_eq!(query_graph(&shell, id, cx).selection(), &chosen);
        press("escape", cx);
        assert_eq!(query_graph(&shell, id, cx).selection(), &prior);
        assert_eq!(selection(&shell, id, cx), Some(Selected::Node("21".into())));

        // The writer rejects a duplicate Person.id. Keep the field, focus
        // and target until the user corrects the value or cancels.
        open_properties(&shell, id, person.clone(), cx);
        press("tab tab tab tab tab", cx);
        assert_eq!(focused_label(cx), "Edit id · INTEGER · 0");
        press("enter", cx);
        replace_and_submit("1", cx);
        wait_for_canvas(&shell, cx, |s| !s.canvas_checking(id));
        assert!(cx.debug_bounds("property-rejected").is_some());
        assert_eq!(query_graph(&shell, id, cx).selection(), &chosen);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            2
        );
        cx.simulate_input("x");
        cx.run_until_parked();
        assert!(cx.debug_bounds("inspector-field-message").is_some());
        press("escape", cx);
        assert_eq!(query_graph(&shell, id, cx).selection(), &prior);

        open_properties(&shell, id, person.clone(), cx);
        press("tab tab tab tab tab enter", cx);
        replace_and_submit("1", cx);
        wait_for_canvas(&shell, cx, |s| !s.canvas_checking(id));
        assert!(cx.debug_bounds("property-rejected").is_some());
        replace_and_submit("90", cx);
        checked(3, cx);
        assert!(cx.debug_bounds("graph-property-panel").is_none());
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            assert_eq!(stage.compile()[2].params["value"], Value::Integer(90));
            assert!(stage.undo());
            cx.notify();
        });
        redraw(&shell, cx);

        // Replacing even an identical result invalidates a half-filled form.
        open_properties(&shell, id, person, cx);
        press("tab enter", cx);
        cx.simulate_input("stale");
        run(&shell, id, PEOPLE, RunKind::Run, cx);
        assert!(cx.debug_bounds("graph-property-panel").is_none());
        press("enter", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            2
        );
    }
}

#[gpui::test]
fn property_target_replaces_inline_and_ignores_superseded_checks(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::edit::{Change, Stage, Target as EditTarget, canvas};
    use relatitor_core::result::{Map, Value};

    const PEOPLE: &str = "MATCH (p:Person) RETURN p LIMIT 3";
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(theme, cx));
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
        run(&shell, id, PEOPLE, RunKind::Run, cx);

        select_on_page(&shell, id, Selection::of_nodes(["21"]), cx);
        wait_for_inspector(&shell, id, cx);
        let inline = |cx: &mut VisualTestContext| {
            let bounds = cx.debug_bounds("inspector-edit-age").unwrap();
            cx.simulate_click(bounds.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            assert!(cx.debug_bounds("inspector-stage").is_some());
        };
        inline(cx);
        press("enter", cx);
        shell.read_with(cx, |s, _| {
            let stage = s.edits.stage(id).unwrap();
            assert_eq!(stage.at(0).unwrap().description(), "Set age on node #21");
        });
        inline(cx);

        // Inspect a different node before the read can finish. Neither the
        // previous inline form nor the query's partial row supplies a form.
        let person = Target::Node { id: "20".into() };
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.open_property_target(id, person.clone(), window, cx);
                let state = s.inspector.get(id).unwrap();
                assert!(state.is_busy(cx));
                assert!(state.property_check().is_none());
            })
        });
        wait_for_properties(&shell, id, cx);
        assert!(cx.debug_bounds("inspector-stage").is_none());
        press("tab enter", cx);
        let (old, notice) = shell.update(cx, |s, cx| {
            (
                s.inspector.get(id).unwrap().property_check().unwrap(),
                s.begin_notice(id, cx).unwrap(),
            )
        });

        select_on_page(&shell, id, Selection::of_nodes(["22"]), cx);
        wait_for_inspector(&shell, id, cx);
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.finish_property_check(id, old, Err("wrong selection".into()), notice, window, cx);
                s.finish_property_check(id, old, Ok(Stage::new()), notice, window, cx);
            })
        });
        redraw(&shell, cx);
        assert!(cx.debug_bounds("graph-property-panel").is_none());
        assert_eq!(selection(&shell, id, cx), Some(Selected::Node("22".into())));
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            1
        );

        // The same target and stage revision in a new result still belong to
        // a new form. Deliver both kinds of late reply deterministically.
        run(&shell, id, PEOPLE, RunKind::Run, cx);
        open_properties(&shell, id, person, cx);
        press("tab enter", cx);
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.finish_property_check(id, old, Err("late".into()), notice, window, cx);
            })
        });
        redraw(&shell, cx);
        assert!(cx.debug_bounds("property-rejected").is_none());
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.finish_property_check(id, old, Ok(Stage::new()), notice, window, cx);
            })
        });
        cx.simulate_input("active");
        press("enter", cx);
        assert!(cx.debug_bounds("inspector-field-message").is_some());
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            1
        );
        press("escape", cx);

        let pending = shell.update(cx, |s, cx| {
            let node = s.edits.stage_mut(id).unwrap().create_node(
                vec!["Place".into()],
                Map::from([("name".into(), Value::String("Denver".into()))]),
            );
            cx.notify();
            node
        });
        cx.run_until_parked();
        open_properties(
            &shell,
            id,
            Target::Node {
                id: canvas::graph_id(pending),
            },
            cx,
        );
        assert!(cx.debug_bounds("property-edit-name").is_some());
        assert!(cx.debug_bounds("property-edit-age").is_none());
        press("tab tab tab enter", cx);
        replace_and_submit("Boulder", cx);
        wait_for_canvas(&shell, cx, |s| !s.canvas_checking(id));
        assert!(shell.read_with(cx, |s, _| matches!(
            s.edits.stage(id).unwrap().changes().last(),
            Some(Change::SetProperty { target: EditTarget::Node(n), key, value: Value::String(value) })
                if *n == pending && key == "name" && value == "Boulder"
        )));
    }
}

#[gpui::test]
fn canvas_feedback_property_rejection_clears_on_boolean_kind_and_calendar_edits(
    cx: &mut TestAppContext,
) {
    use crate::ui::date_picker::DatePicker;
    use relatitor_core::result::{Date, Value};

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(theme, cx));
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
        run(
            &shell,
            id,
            "MATCH (p:Person) RETURN p LIMIT 3",
            RunKind::Run,
            cx,
        );
        open_properties(&shell, id, Target::Node { id: "20".into() }, cx);
        let click = |selector, cx: &mut VisualTestContext| {
            let bounds = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is drawn"));
            cx.simulate_click(bounds.center(), gpui::Modifiers::none());
            cx.run_until_parked();
        };
        let reject = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                shell.update(cx, |s, cx| {
                    let check = s.inspector.get(id).unwrap().property_check().unwrap();
                    let notice = s.begin_notice(id, cx).unwrap();
                    s.finish_property_check(
                        id,
                        check,
                        Err("synthetic refusal".into()),
                        notice,
                        window,
                        cx,
                    );
                })
            });
            redraw(&shell, cx);
            assert!(cx.debug_bounds("property-rejected").is_some());
        };
        let cleared = |cx: &mut VisualTestContext| {
            assert!(cx.debug_bounds("property-rejected").is_none());
            assert!(cx.debug_bounds("inspector-stage").is_some());
        };

        click("property-edit-active", cx);
        reject(cx);
        click("inspector-boolean-1", cx);
        cleared(cx);
        reject(cx);
        click("inspector-field-kind-0", cx);
        cleared(cx);
        assert!(cx.update(|w, _| w.debug_a11y_tree_json().unwrap().contains("true")));
        click("inspector-field-kind-4", cx);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        cx.simulate_input("2026-12-17");
        cx.run_until_parked();
        reject(cx);
        click("inspector-calendar", cx);
        assert!(cx.debug_bounds("property-rejected").is_some());
        let day = Date {
            year: 2026,
            month: 12,
            day: 18,
        };
        let day_selector = DatePicker::day_selector("inspector-field-date", day);
        click(Box::leak(day_selector.into_boxed_str()), cx);
        cleared(cx);
        click("inspector-stage", cx);
        wait_for_canvas(&shell, cx, |s| s.edits.stage(id).unwrap().len() == 1);
        assert_eq!(
            shell.read_with(cx, |s, _| {
                s.edits.stage(id).unwrap().compile()[0].params["value"].clone()
            }),
            Value::Date(day)
        );
    }
}

#[gpui::test]
fn property_target_relationship_and_vectors(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::result::Value;
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
    run(&shell, id, PATHS, RunKind::Run, cx);
    let rel = query_graph(&shell, id, cx).relationships()[0].id.clone();
    open_properties(&shell, id, Target::Relationship { id: rel.clone() }, cx);
    let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    assert!(tree.contains(&format!("WORKS_AT · relationship #{rel}")));
    assert!(tree.contains("Edit since · INTEGER"));
    press("tab tab tab enter", cx);
    replace_and_submit("2020", cx);
    wait_for_canvas(&shell, cx, |s| s.edits.stage(id).unwrap().len() == 1);
    shell.read_with(cx, |s, _| {
        let stage = s.edits.stage(id).unwrap();
        assert_eq!(
            stage.at(0).unwrap().description(),
            format!("Set since on relationship #{rel}")
        );
        assert_eq!(stage.compile()[0].params["value"], Value::Integer(2020));
    });
    let Some((_vectors, path)) = fixture_copy("vectors.rl") else {
        return;
    };
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
    run(
        &shell,
        id,
        "MATCH (n:Item) RETURN n LIMIT 1",
        RunKind::Run,
        cx,
    );
    let item = query_graph(&shell, id, cx).nodes()[0].id.clone();
    open_properties(&shell, id, Target::Node { id: item }, cx);
    assert!(cx.debug_bounds("property-edit-name").is_some());
    assert!(cx.debug_bounds("property-edit-embedding").is_none());
    assert!(cx.debug_bounds("property-edit-embeddingList").is_none());
    press("tab enter", cx);
    cx.simulate_input("embedding");
    press("enter", cx);
    assert!(cx.debug_bounds("inspector-field-message").is_some());
    assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
}

#[gpui::test]
fn graph_popups_keep_the_group_for_bulk_edit(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
    run(&shell, id, PATHS, RunKind::Run, cx);
    let (nodes, _) = element_ids(&query_graph(&shell, id, cx));
    let group = Selection::of_nodes(nodes[..2].iter().cloned());
    select_on_page(&shell, id, group.clone(), cx);
    let open = |index: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.open_graph_menu(
                    id,
                    DatabaseTab::Query,
                    Point { x: 500., y: 370. },
                    Some(Target::Node {
                        id: nodes[index].clone(),
                    }),
                    window,
                    cx,
                );
            })
        });
        cx.run_until_parked();
    };
    open(2, cx);
    assert!(cx.debug_bounds("graph-menu-edit.bulk_selection").is_none());
    cx.simulate_keystrokes("escape");
    open(0, cx);
    let edit = cx.debug_bounds("graph-menu-edit.bulk_selection").unwrap();
    cx.simulate_click(edit.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(query_graph(&shell, id, cx).selection(), &group);
    assert!(cx.debug_bounds("bulk-panel").is_some());
}

#[gpui::test]
fn canvas_gestures_validate_before_drawing_and_discard_restores_the_query(cx: &mut TestAppContext) {
    use relatitor_core::edit::Change;
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    let settle = |n: usize, cx: &mut VisualTestContext| {
        wait_for_canvas(&shell, cx, |s| {
            s.edits.stage(id).is_some_and(|st| st.len() == n)
        });
    };
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    settle(0, cx);
    run(&shell, id, PATHS, RunKind::Run, cx);
    let original = query_graph(&shell, id, cx);
    let (nodes, _) = element_ids(&original);
    let send = |event: FromPage, cx: &mut VisualTestContext| {
        cx.update(|window, cx| shell.update(cx, |s, cx| s.canvas_event(id, &event, window, cx)));
        cx.run_until_parked();
    };
    let submit = |values: &[&str], cx: &mut VisualTestContext| {
        cx.update(|window, cx| shell.update(cx, |s, cx| s.submit_graph_test(values, window, cx)));
        cx.run_until_parked();
    };
    let draw = |to: Option<String>, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| s.canvas_action(Command::Draw, window, cx))
        });
        cx.run_until_parked();
        send(
            FromPage::DrawEnded {
                from: nodes[0].clone(),
                to,
                at: Some(Point { x: 100., y: 50. }),
            },
            cx,
        );
    };
    draw(Some(nodes[1].clone()), cx);
    submit(&["", "{}"], cx);
    assert!(shell.read_with(cx, |s, _| s.graph_menu_open()
        && s.edits.stage(id).unwrap().is_empty()));
    assert_eq!(query_graph(&shell, id, cx).snapshot(), original.snapshot());
    submit(&["NEW_EDGE", "{}"], cx);
    settle(1, cx);
    assert!(shell.read_with(cx, |s, _| matches!(
        s.edits.stage(id).unwrap().changes().next(),
        Some(Change::CreateRelationship { .. })
    )));
    assert_eq!(
        query_graph(&shell, id, cx).relationships().len(),
        original.relationships().len() + 1
    );
    draw(None, cx);
    submit(&["FROM", "{}", "Place", r#"{"name":"Denver"}"#], cx);
    settle(3, cx);
    let after = query_graph(&shell, id, cx);
    let new = after
        .nodes()
        .iter()
        .find(|n| n.id.starts_with("pending:"))
        .unwrap();
    assert_eq!(new.pinned, Some(Point { x: 100., y: 50. }));
    assert!(new.caption.contains("Denver"));
    let at = Point { x: 130., y: 50. };
    send(
        FromPage::NodeDoubleClick {
            id: nodes[0].clone(),
            at: Some(at),
            modifiers: Default::default(),
        },
        cx,
    );
    wait_for_properties(&shell, id, cx);
    crate::shell::tests::press("tab enter", cx);
    cx.simulate_input("title");
    // Choosing Text moves focus to the value input.
    crate::shell::tests::press("tab enter", cx);
    cx.simulate_input("New title");
    crate::shell::tests::press("enter", cx);
    settle(4, cx);
    assert!(
        query_graph(&shell, id, cx)
            .node(&nodes[0])
            .unwrap()
            .caption
            .contains("New title")
    );
    send(FromPage::CanvasDoubleClick { at, position: at }, cx);
    submit(&["Place", "{}"], cx);
    settle(5, cx);
    let isolated = query_graph(&shell, id, cx)
        .nodes()
        .iter()
        .find(|node| node.pinned == Some(at))
        .unwrap()
        .id
        .clone();
    select_on_page(&shell, id, Selection::of_nodes([isolated.clone()]), cx);
    send(
        FromPage::UnhandledKey {
            key: "Delete".into(),
            code: "Delete".into(),
            modifiers: Default::default(),
            repeat: false,
        },
        cx,
    );
    settle(6, cx);
    assert!(
        query_graph(&shell, id, cx)
            .node(&isolated)
            .unwrap()
            .caption
            .contains('\u{336}')
    );
    shell.update(cx, |s, cx| {
        s.edits.stage_mut(id).unwrap().clear();
        cx.notify();
    });
    redraw(&shell, cx);
    assert!(selected_elements(&shell, id, cx).is_empty());
    assert_eq!(query_graph(&shell, id, cx).snapshot(), original.snapshot());
}

fn canvas_title(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> String {
    let bounds = cx.debug_bounds("graph-editor").expect("open editor");
    assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
    assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
    shell.read_with(cx, |s, _| s.graph_editor_title().unwrap())
}

#[gpui::test]
fn edge_direction_by_keyboard_and_drag(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::result::Value;
    let Some((_dir, path)) = fixture_copy("ontology.rl") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
    run(
        &shell,
        id,
        "MATCH p=(n:Person)-[:WORKS_AT]->() RETURN p ORDER BY n.id LIMIT 5",
        RunKind::Run,
        cx,
    );
    let graph = query_graph(&shell, id, cx);
    let node = |caption: &str| {
        graph
            .nodes()
            .iter()
            .find(|n| n.caption == caption)
            .unwrap()
            .id
            .clone()
    };
    let a = node("Person 01");
    let b = node("Person 02");
    let title = |cx: &mut VisualTestContext| canvas_title(&shell, cx);
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    let reverse = |cx: &mut VisualTestContext| {
        press("tab tab tab enter", cx);
        wait_for_canvas(&shell, cx, |s| s.graph_editor_title().is_some());
    };
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        press(
            if cfg!(target_os = "macos") {
                "cmd-k"
            } else {
                "ctrl-k"
            },
            cx,
        );
        cx.simulate_input("Connect nodes");
        press("enter", cx);
        assert_eq!(title(cx), "Choose nodes in view");
        cx.simulate_input("Person 01");
        press("tab", cx);
        cx.simulate_input("Person 02");
        press("enter", cx);
        assert!(title(cx).contains(&format!(
            "From  Person 01 · Person · #{a}\n→ To  Person 02 · Person · #{b}"
        )));
        press(select_all, cx);
        cx.simulate_input("KNOWS");
        press("tab", cx);
        press(select_all, cx);
        cx.simulate_input(r#"{"weight":1.5}"#);
        press("shift-tab", cx);
        reverse(cx);
        assert!(title(cx).contains(&format!(
            "From  Person 02 · Person · #{b}\n→ To  Person 01 · Person · #{a}"
        )));
        assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
        press("enter", cx);
        wait_for_canvas(&shell, cx, |s| s.edits.stage(id).unwrap().len() == 1);
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            let plan = stage.compile();
            assert!(plan[0].statement.contains("KNOWS"));
            assert_eq!(plan[0].params["p0"], Value::Float(1.5));
            assert_eq!(plan[0].params["start"], Value::Integer(b.parse().unwrap()));
            assert_eq!(plan[0].params["end"], Value::Integer(a.parse().unwrap()));
            stage.clear();
            cx.notify();
        });
        redraw(&shell, cx);

        let draw = |to: Option<String>, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                shell.update(cx, |s, cx| {
                    s.canvas_action(Command::Draw, window, cx);
                    s.canvas_event(
                        id,
                        &FromPage::DrawEnded {
                            from: a.clone(),
                            to,
                            at: None,
                        },
                        window,
                        cx,
                    );
                })
            });
            cx.run_until_parked();
        };
        // The action id is opaque. Only a choice offered on this exact
        // menu may replace the type. Keep the draft weight across the menu.
        let knows = shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            db.catalog()
                .catalog()
                .unwrap()
                .relationship_types
                .iter()
                .position(|t| t.name == "KNOWS")
                .unwrap()
        });
        let action = format!("graph.type.{knows}");
        let picker = |cx: &mut VisualTestContext| {
            draw(Some(b.clone()), cx);
            press(select_all, cx);
            cx.simulate_input("OTHER");
            press("tab", cx);
            press(select_all, cx);
            cx.simulate_input(r#"{"weight":2.5}"#);
            press("tab tab tab enter", cx);
            assert!(cx.debug_bounds("graph-menu-graph.type.0").is_some());
            shell.update(cx, |s, cx| s.graph_popup_id(cx).unwrap())
        };
        let reply = |token, key: &str, values: &[String], cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                shell.update(cx, |s, cx| s.answer_popup(token, Some(key), values, w, cx))
            });
            cx.run_until_parked();
        };
        let stale = picker(cx);
        press("escape", cx);
        for (key, values) in [
            ("graph.type.9999999", vec![]),
            ("graph.stage", vec![]),
            (action.as_str(), vec!["extra".into()]),
        ] {
            let token = picker(cx);
            reply(token, key, &values, cx);
            assert!(shell.read_with(cx, |s, _| !s.graph_menu_open()
                && !s.canvas_checking(id)
                && s.edits.stage(id).unwrap().is_empty()));
        }
        let token = picker(cx);
        reply(stale, &action, &[], cx);
        assert_eq!(shell.update(cx, |s, cx| s.graph_popup_id(cx)), Some(token));
        shell.update(cx, |s, _| {
            let popup = s.graph_popup_for_test();
            popup.items.reverse();
            for item in &mut popup.items {
                item.label = format!("Existing · {} (recommended)", item.label);
            }
        });
        reply(token, &action, &[], cx);
        assert!(title(cx).starts_with("Connect nodes"));
        // Reversing after the picker keeps both the chosen type and the edited properties.
        reverse(cx);
        assert!(title(cx).contains(&format!(
            "From  Person 02 · Person · #{b}\n→ To  Person 01 · Person · #{a}"
        )));
        press("enter", cx);
        wait_for_canvas(&shell, cx, |s| s.edits.stage(id).unwrap().len() == 1);
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            let plan = stage.compile();
            assert!(plan[0].statement.contains("KNOWS"));
            assert!(!plan[0].statement.contains("recommended"));
            assert_eq!(plan[0].params["p0"], Value::Float(2.5));
            assert_eq!(plan[0].params["start"], Value::Integer(b.parse().unwrap()));
            assert_eq!(plan[0].params["end"], Value::Integer(a.parse().unwrap()));
            assert!(stage.undo() && stage.is_empty());
            cx.notify();
        });
        redraw(&shell, cx);

        draw(Some(node("Birch Works")), cx);
        press(select_all, cx);
        cx.simulate_input("WORKS_AT");
        reverse(cx);
        assert!(title(cx).contains("The ontology does not allow WORKS_AT"));
        press("escape", cx);
        draw(None, cx);
        assert!(title(cx).contains("→ To  New node · #pending:"));
        press("tab tab", cx);
        cx.simulate_input("Person");
        press("tab tab tab tab tab enter", cx);
        assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));
        assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
    }
}

#[gpui::test]
fn edge_direction_preview_expires_and_stage_rechecks_new_endpoint(cx: &mut TestAppContext) {
    use relatitor_core::edit::canvas::{Connection, Gesture};
    use relatitor_core::result::{Map, Value};

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (Some((_dir, path)), Some((_other, other_path))) = (basic_copy(), basic_copy()) else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(theme, cx));
        let other = open_query(&shell, &other_path, cx);
        shell.update(cx, |s, cx| s.edit_warning(other, "Other store", cx));
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
        run(
            &shell,
            id,
            "MATCH (p:Person) RETURN p LIMIT 3",
            RunKind::Run,
            cx,
        );
        let position = Point { x: 137., y: 62. };
        let values = ["KNOWS", "{}", "Person", r#"{"id":90}"#];
        let reverse = |s: &mut Shell, w: &mut gpui::Window, cx: &mut gpui::Context<Shell>| {
            s.start_gesture(
                id,
                Gesture::Connect(Connection::ToNew { from: "20".into() }),
                Point { x: 48., y: 48. },
                Some(position),
                w,
                cx,
            );
            let token = s.graph_popup_id(cx).unwrap();
            s.answer_popup(
                token,
                Some("graph.reverse"),
                &values.map(String::from),
                w,
                cx,
            );
            assert!(!s.canvas_checking(id));
            assert!(s.graph_editor_title().is_none());
            s.graph_popup_id(cx).unwrap()
        };

        // Retire the popup in the same UI turn, before the worker can reply.
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                let token = reverse(s, w, cx);
                s.answer_popup(token, Some("graph.cancel"), &[], w, cx);
            })
        });
        cx.run_until_parked();
        assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                reverse(s, w, cx);
                s.canvas_action(Command::Connect, w, cx);
            })
        });
        cx.run_until_parked();
        assert_eq!(canvas_title(&shell, cx), "Choose nodes in view");
        crate::shell::tests::press("escape", cx);
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                reverse(s, w, cx);
                let stage = s.edits.stage_mut(id).unwrap();
                stage.create_node(vec!["Item".into()], Map::new());
                assert!(stage.undo());
                cx.notify();
            })
        });
        cx.run_until_parked();
        assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));
        let status = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, _| {
                s.status.shown_message(s.route()).unwrap().text.to_string()
            })
        };
        assert!(status(cx).contains("stage changed"));

        let preview = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| shell.update(cx, |s, cx| reverse(s, w, cx)));
            wait_for_canvas(&shell, cx, |s| s.graph_editor_title().is_some());
            let title = canvas_title(&shell, cx);
            assert!(title.contains("From  New node · #pending:2"));
            assert!(title.ends_with("Person · #20"));
            assert!(
                shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()
                    && s.edits.canvas(id).unwrap().positions.is_empty())
            );
        };
        preview(cx);
        // Change a valid preview to a duplicate Person.id on explicit Stage.
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.submit_graph_test(&["KNOWS", "{}", "Person", r#"{"id":1}"#], w, cx);
                assert!(s.canvas_checking(id));
            })
        });
        wait_for_canvas(&shell, cx, |s| !s.canvas_checking(id));
        assert!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()
                && s.edits.canvas(id).unwrap().positions.is_empty())
        );

        assert!(status(cx).contains("already in use"));

        // Even identical contents after redo and undo retire a pending Stage.
        preview(cx);
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.submit_graph_test(&values, w, cx);
                let stage = s.edits.stage_mut(id).unwrap();
                assert!(stage.redo() && stage.undo());
                cx.notify();
            })
        });
        wait_for_canvas(&shell, cx, |s| !s.canvas_checking(id));
        assert!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()
                && s.edits.canvas(id).unwrap().positions.is_empty())
        );

        preview(cx);
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.submit_graph_test(&values, w, cx);
                s.activate_database(other, cx);
            })
        });
        wait_for_canvas(&shell, cx, |s| !s.canvas_checking(id));
        assert_eq!(status(cx), "Other store");
        shell.update(cx, |s, cx| s.activate_database(id, cx));
        redraw(&shell, cx);
        assert!(status(cx).contains("KNOWS"));
        assert_eq!(
            query_graph(&shell, id, cx)
                .node("pending:2")
                .unwrap()
                .pinned,
            Some(position)
        );
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            let plan = stage.compile();
            assert_eq!(plan.len(), 2);
            assert_eq!(Some(plan[1].bindings["start"]), plan[0].creates);
            assert_eq!(plan[1].params["end"], Value::Integer(20));
            assert!(stage.undo() && stage.is_empty());
            cx.notify();
        });
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                reverse(s, w, cx);
                s.close_database(id, cx);
            })
        });
        wait_for_canvas(&shell, cx, |s| s.workspace().get(id).is_none());
        cx.update(|w, cx| {
            shell.update(cx, |s, cx| {
                s.check_canvas_candidate(
                    id,
                    relatitor_core::edit::Stage::new(),
                    crate::shell::edit::canvas::StageCompletion::Gesture {
                        placement: None,
                        notice: None,
                    },
                    w,
                    cx,
                );
            })
        });
        assert!(shell.read_with(cx, |s, _| !s.canvas_checking(id)
            && s.edits.stage(id).is_none()));
    }
}

#[gpui::test]
fn canvas_feedback_is_local_to_the_current_form(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    let Some((_dir, path)) = fixture_copy("ontology.rl") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    cx.simulate_accessibility_activation();
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
    run(
        &shell,
        id,
        "MATCH (p:Person) RETURN p ORDER BY p.id LIMIT 5",
        RunKind::Run,
        cx,
    );
    // The previous result remains editable after a failed query. The error,
    // underline and history must survive both correction and cancellation.
    run(&shell, id, "MATCH (p:Person) RETURNN p", RunKind::Run, cx);
    let diagnostics = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, cx| {
            let tab = s.query.get(id).unwrap();
            let failure = s.workspace().get(id).unwrap().query_failure().unwrap();
            (
                failure.clone(),
                tab.editor.read(cx).syntax_error().unwrap().clone(),
                tab.history.entries.clone(),
            )
        })
    };
    let previous = diagnostics(cx);
    let title = |cx: &mut VisualTestContext| canvas_title(&shell, cx);
    let status = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            s.status
                .shown_message(s.route())
                .map(|m| m.text.to_string())
        })
    };
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    let create = |cx: &mut VisualTestContext| {
        press(
            if cfg!(target_os = "macos") {
                "cmd-k"
            } else {
                "ctrl-k"
            },
            cx,
        );
        cx.simulate_input("Stage a new graph node");
        press("enter", cx);
        assert_eq!(title(cx), "Create node");
        cx.simulate_input("Person");
        press("tab enter", cx); // Advanced JSON
        press(select_all, cx);
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        create(cx);
        let prior_status = status(cx);
        cx.simulate_input(r#"{"id":90,"name":"Reviewer","active":true,"age":30,}"#);
        cx.run_until_parked();
        let diagnostic = "trailing comma at line 1 column 51";
        assert!(title(cx).contains(diagnostic));
        assert!(cx.update(|w, _| w.debug_a11y_tree_json().unwrap().contains(diagnostic)));
        assert_eq!(status(cx), prior_status);
        let old = shell.update(cx, |s, cx| s.graph_popup_id(cx).unwrap());
        press(select_all, cx);
        cx.simulate_input(r#"{"id":90,"name":"Reviewer","active":true,"age":30}"#);
        cx.run_until_parked();
        assert_eq!(title(cx), "Create node");
        assert!(!cx.update(|w, _| w.debug_a11y_tree_json().unwrap().contains(diagnostic)));
        assert_eq!(status(cx), prior_status);
        press("tab enter", cx);
        wait_for_canvas(&shell, cx, |s| !s.canvas_checking(id));
        let message = status(cx).unwrap();
        assert!(
            message.contains("Staged") && message.contains("Person"),
            "{message}"
        );
        assert_eq!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
            1
        );

        create(cx);
        cx.simulate_input(r#"{"id":3,}"#);
        cx.run_until_parked();
        assert!(title(cx).contains("trailing comma at line 1 column 9"));
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.answer_popup(
                    old,
                    Some("graph.stage"),
                    &["Person".into(), "{}".into()],
                    window,
                    cx,
                );
            })
        });
        assert!(title(cx).contains("column 9"));
        press("tab", cx);
        assert_eq!(crate::shell::tests::focused_label(cx), "Cancel");
        press("enter", cx);
        assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));
        assert_eq!(status(cx), Some(message));
        create(cx);
        press("escape", cx);
        assert!(!shell.read_with(cx, |s, _| s.graph_menu_open()));

        let graph = query_graph(&shell, id, cx);
        let from = graph.nodes()[0].id.clone();
        let to = graph.nodes()[1].id.clone();
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.canvas_action(Command::Draw, window, cx);
                s.canvas_event(
                    id,
                    &FromPage::DrawEnded {
                        from,
                        to: Some(to),
                        at: None,
                    },
                    window,
                    cx,
                );
            })
        });
        cx.run_until_parked();
        press(select_all, cx);
        cx.simulate_input("KNOWS");
        press("enter", cx);
        wait_for_canvas(&shell, cx, |s| !s.canvas_checking(id));
        let message = status(cx).unwrap();
        assert!(
            message.contains("Staged") && message.contains("KNOWS"),
            "{message}"
        );
        assert!(!message.contains("trailing comma"));
        assert_eq!(diagnostics(cx), previous);
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            assert_eq!(stage.len(), 2);
            stage.clear();
            cx.notify();
        });
        redraw(&shell, cx);
    }
}

#[gpui::test]
fn typed_create_rows_and_advanced_json_by_keyboard(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    use relatitor_core::result::Value;
    let Some((_dir, path)) = fixture_copy("ontology.rl") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    cx.simulate_accessibility_activation();
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    wait_for_canvas(&shell, cx, |s| s.edits.stage(id).is_some());
    run(&shell, id, PATHS, RunKind::Run, cx);
    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };
    let create = |cx: &mut VisualTestContext| {
        cx.update(|w, cx| shell.update(cx, |s, cx| s.canvas_action(Command::Create, w, cx)));
        cx.run_until_parked();
        cx.simulate_input("Person");
        cx.run_until_parked();
        assert_eq!(canvas_title(&shell, cx), "Create node");
    };
    let check = |extra: bool, cx: &mut VisualTestContext| {
        wait_for_canvas(&shell, cx, |s| s.edits.validation(id).is_some());
        let read = shell.read_with(cx, |s, _| {
            let plan = s.edits.stage(id).unwrap().compile();
            assert_eq!(plan.len(), 1);
            assert!(plan[0].statement.contains("Person"));
            let params = &plan[0].params;
            assert_eq!(params["p0"], Value::Boolean(true));
            assert_eq!(params["p1"], Value::Integer(30));
            assert_eq!(params["p2"], Value::Integer(90));
            assert_eq!(params["p3"], Value::String("Reviewer".into()));
            let issues = s.edits.validation(id).unwrap().problems();
            if extra {
                assert_eq!(params["p4"], Value::String("edited".into()));
                assert!(
                    issues
                        .iter()
                        .any(|p| p.message.contains("spare") && !p.blocking)
                );
            } else {
                assert_eq!(params.len(), 4);
                assert!(issues.is_empty());
            }
            s.workspace().get(id).unwrap().session().unwrap().run(
                "MATCH (n:Person {id:90}) RETURN n LIMIT 1",
                Default::default(),
                Default::default(),
            )
        });
        assert!(read.wait().unwrap().rows.is_empty());
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().clear();
            cx.notify();
        });
        redraw(&shell, cx);
    };
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        create(cx);
        let wait_for_hints = |cx: &mut VisualTestContext| {
            let started = Instant::now();
            loop {
                let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
                if tree.contains("id · Integer · Required") {
                    assert!(tree.contains("name · String · Required"));
                    assert!(
                        tree.contains("age · Integer")
                            && !tree.contains("age · Integer · Required")
                    );
                    assert!(tree.contains("active · Boolean"));
                    break;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(5),
                    "missing required marks"
                );
                cx.executor().advance_clock(POLL_INTERVAL);
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for_hints(cx);
        press("tab tab", cx);
        for (key, value) in [("id", "90"), ("name", "Reviewer"), ("age", "30")] {
            assert_eq!(focused_label(cx), "Search schema or enter a new key");
            cx.simulate_input(key);
            press("enter", cx);
            assert_eq!(focused_label(cx), format!("Value for {key}"));
            cx.simulate_input(value);
            press("enter", cx);
        }
        press("shift-tab shift-tab", cx);
        for label in ["City", "Person"] {
            press(select_all, cx);
            cx.simulate_input(label);
        }
        press("tab tab", cx);
        cx.simulate_input("active");
        press("enter", cx);
        assert_eq!(focused_label(cx), "active · False");
        press("enter", cx);
        assert_eq!(focused_label(cx), "active · True");
        let focus = |target: &str, key: &'static str, cx: &mut VisualTestContext| {
            for _ in 0..60 {
                if focused_label(cx) == target {
                    return;
                }
                press(key, cx);
            }
            panic!("missing {target}");
        };
        focus("Advanced JSON", "shift-tab", cx);
        press("enter", cx);
        assert_eq!(focused_label(cx), "Properties (JSON object)");
        press("shift-tab enter", cx);
        assert_eq!(focused_label(cx), "Search schema or enter a new key");
        focus("Value for id", "tab", cx);
        focus("active · True", "tab", cx);
        assert_eq!(canvas_title(&shell, cx), "Create node");
        press("tab tab", cx);
        assert_eq!(focused_label(cx), "Stage");
        press("enter", cx);
        check(false, cx);

        create(cx);
        press("tab enter", cx);
        assert_eq!(focused_label(cx), "Properties (JSON object)");
        press(select_all, cx);
        cx.simulate_input("{\n  \"id\":90,\"name\":\"Reviewer\",\"active\":true,\"age\":30,\"spare\":\"change\",\n}");
        cx.run_until_parked();
        assert!(canvas_title(&shell, cx).contains("trailing comma at line 3 column 1"));
        press(
            if cfg!(target_os = "macos") {
                "cmd-enter"
            } else {
                "ctrl-enter"
            },
            cx,
        );
        assert!(
            shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()
                && !s.canvas_checking(id))
        );
        press("tab", cx);
        assert_eq!(focused_label(cx), "Cancel", "invalid JSON disables Stage");
        press("shift-tab backspace", cx);
        assert_eq!(
            canvas_title(&shell, cx),
            "Create node",
            "Delete removes the selected comma"
        );
        press("shift-tab enter", cx);
        assert_eq!(focused_label(cx), "Search schema or enter a new key");
        press("shift-tab enter", cx);
        press(select_all, cx);
        press(
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            cx,
        );
        let copied = cx
            .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .unwrap();
        assert_eq!(
            copied,
            "{\n  \"id\":90,\"name\":\"Reviewer\",\"active\":true,\"age\":30,\"spare\":\"change\"\n}"
        );
        press("shift-tab enter", cx);
        focus("Value for spare", "tab", cx);
        press(select_all, cx);
        cx.simulate_input("edited");
        press("enter", cx);
        press("shift-tab enter", cx);
        press("tab enter", cx);
        check(true, cx);

        create(cx);
        wait_for_hints(cx);
        let stale = shell.update(cx, |s, cx| {
            let token = s.graph_popup_id(cx).unwrap();
            let popup = s.graph_popup_for_test();
            assert!(popup.items.is_empty() && popup.fields.is_empty());
            s.creation_hint_failure_for_test(token, cx);
            token
        });
        cx.run_until_parked();
        let hints_failed = |cx: &mut VisualTestContext| {
            cx.update(|w, _| {
                w.debug_a11y_tree_json()
                    .unwrap()
                    .contains("Ontology hints unavailable. Could not parse")
            })
        };
        assert!(hints_failed(cx));
        press("escape", cx);
        create(cx);
        shell.update(cx, |s, cx| s.creation_hint_failure_for_test(stale, cx));
        cx.run_until_parked();
        assert!(!hints_failed(cx));
        cx.simulate_input(", Person");
        press("enter", cx);
        let duplicate = "Give each label only once.";
        assert!(canvas_title(&shell, cx).contains(duplicate));
        press("tab enter", cx);
        press(select_all, cx);
        cx.simulate_input(r#"{"id":90,}"#);
        cx.run_until_parked();
        let title = canvas_title(&shell, cx);
        assert!(
            title.contains(duplicate) && title.contains("trailing comma"),
            "{title}"
        );
        assert_eq!(
            shell.update(cx, |s, _| s.graph_popup_for_test().title.clone()),
            "Create node"
        );
        press("backspace", cx);
        assert_eq!(
            canvas_title(&shell, cx),
            format!("Create node\n{duplicate}")
        );
        press("tab", cx);
        assert_eq!(focused_label(cx), "Cancel");
        press("shift-tab shift-tab shift-tab", cx);
        press(select_all, cx);
        cx.simulate_input("Person");
        cx.run_until_parked();
        assert_eq!(canvas_title(&shell, cx), "Create node");
        press("escape", cx);

        // Even after Undo restores the same visible graph, the original
        // editor cannot stage against another revision.
        create(cx);
        shell.update(cx, |s, _| {
            let stage = s.edits.stage_mut(id).unwrap();
            stage.create_node(vec!["Draft".into()], Default::default());
            assert!(stage.undo() && stage.is_empty());
        });
        press("enter", cx);
        assert!(shell.read_with(cx, |s, _| !s.graph_menu_open()
            && !s.canvas_checking(id)
            && s.edits.stage(id).unwrap().is_empty()));
    }
}
