//! The inspector, headless (issue #31). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests copy `typed.rl`, `vectors.rl` or `basic.rl` from
//! `fixtures/out` into a temporary folder first. CI builds the fixtures and
//! sets `RELATITOR_REQUIRE_FIXTURES=1`; elsewhere a missing fixture skips the
//! test with a message. The store with a node of 500 relationships is built
//! here, with the embedded engine.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{ClipboardItem, Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::catalog::Count;
use relatitor_core::graph::LABEL_SLOTS;
use relatitor_core::graph::Selection;
use relatitor_core::graph::bridge::{FromPage, SelectionSource};
use relatitor_core::graph::result_view::result_graph;
use relatitor_core::inspect::{NEIGHBOUR_PAGE, OPEN_NODE, OPEN_RELATIONSHIP};
use relatitor_core::query::{ParamKind, QueryOutput, QueryRequest, QueryResult, RunKind};
use relatitor_core::result::table::cell_text;
use relatitor_core::result::{Node, Value};
use relatitor_core::session::{Params, RunOptions, SessionError};
use relatitor_core::settings::{ColourSlot, DatabasePreferences, ThemeChoice};
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, Mode, OpenState, PreferencesState, ResultSlot, Selected,
    SelectedElements, ShellLayout,
};

use super::chip_slot;
use super::many::count_title;
use super::node::{
    PropertyCells, group_title, identical_notes, more_error_text, more_text, reload_error_text,
    stale_text,
};
use super::schema_type::{count_text, property_text};
use super::state::{
    Details, GroupView, LIVE_REFRESH, PageOutcome, RelRow, groups_to_check, missing_from,
    page_outcome, relationship_rows, reload_count,
};
use crate::query_runner::{POLL_INTERVAL, RunState};
use crate::shell::{Shell, SurfacePolicy, key_bindings, registry};
use crate::theme;
use crate::ui;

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
    // Tall, so a node's properties are all drawn in the panel.
    cx.simulate_resize(size(px(1280.), px(2400.)));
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
            "relatitor-inspector-test-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of fixture `name`'s `.rl` file in a temporary folder, or None, with
/// a message, when the fixtures are not built.
fn fixture_copy(name: &str) -> Option<(TempFolder, PathBuf)> {
    let file = format!("{name}.rl");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(&file);
    if !fixture.exists() {
        let reason = format!("fixture `{file}` has not been built; run scripts/build-fixtures.sh");
        if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
            panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
        }
        eprintln!("SKIPPED: {reason}");
        return None;
    }
    let dir = TempFolder::new();
    let path = dir.path().join(&file);
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    Some((dir, path))
}

/// A directory store with a hub node: 500 outgoing `:LINKS` to leaves and one
/// incoming `:OWNS`.
fn hub_store() -> (TempFolder, PathBuf) {
    let dir = TempFolder::new();
    let path = dir.path().join("hub");
    let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
    let mut conn = db.connect().expect("connect");
    for statement in [
        "CREATE (:Hub {name: 'hub'})",
        "MATCH (h:Hub) UNWIND range(1, 500) AS i \
         CREATE (h)-[:LINKS]->(:Leaf {name: 'leaf ' + toString(i)})",
        "MATCH (h:Hub) CREATE (:Owner {name: 'owner'})-[:OWNS]->(h)",
    ] {
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
    drop(db);
    (dir, path)
}

fn open(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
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
            return id;
        }
        assert!(started.elapsed() < PATIENCE, "the store did not open");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs `statement` on database `id`'s session from the test, waiting.
fn query(
    shell: &Entity<Shell>,
    id: DatabaseId,
    statement: &str,
    cx: &mut VisualTestContext,
) -> Vec<Vec<Value>> {
    let pending = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.session())
            .expect("an open session")
            .run(statement, Params::new(), RunOptions::default())
    });
    pending.wait().expect("the test statement runs").rows
}

fn nodes(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<Node> {
    query(shell, id, "MATCH (n) RETURN n LIMIT 1000", cx)
        .into_iter()
        .filter_map(|row| match row.into_iter().next() {
            Some(Value::Node(node)) => Some(node),
            _ => None,
        })
        .collect()
}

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

fn select(
    shell: &Entity<Shell>,
    id: DatabaseId,
    selected: Option<Selected>,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        if let Some(db) = s.route.workspace_mut().get_mut(id) {
            db.select(selected);
        }
        cx.notify();
    });
    cx.run_until_parked();
}

/// Waits until the inspector of `id` has read what it shows.
fn read(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    settle(shell, cx, "the inspector reads", |s, cx| {
        s.inspector.get(id).is_some_and(|state| {
            !state.is_busy(cx) && !matches!(state.details(), Details::Loading { .. })
        })
    });
}

fn details(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Details {
    shell.read_with(cx, |s, _| {
        s.inspector.get(id).expect("an inspector").details().clone()
    })
}

fn drawn(selector: String, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(Box::leak(selector.into_boxed_str()))
        .is_some()
}

fn click(selector: String, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(Box::leak(selector.clone().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

fn clipboard(cx: &mut VisualTestContext) -> String {
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

/// Every node of `fixture`, one at a time: the inspector reads it and draws a
/// row for each of its properties.
fn every_node_renders(fixture: &str, cx: &mut TestAppContext) -> Option<usize> {
    let (_dir, path) = fixture_copy(fixture)?;
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let all = nodes(&shell, id, cx);
    assert!(!all.is_empty());
    let mut identical = 0;
    for node in &all {
        select(&shell, id, Some(Selected::Node(node.id.to_string())), cx);
        read(&shell, id, cx);
        let Details::Node(read) = details(&shell, id, cx) else {
            panic!("node {} reads as a node", node.id);
        };
        assert_eq!(read.node.properties, node.properties);
        assert!(drawn("inspector-node".into(), cx));
        for key in node.properties.keys() {
            assert!(
                drawn(format!("inspector-property-{key}"), cx),
                "{fixture}: node {} draws its `{key}` row",
                node.id
            );
        }
        if drawn("inspector-identical".into(), cx) {
            identical += 1;
        }
    }
    Some(identical)
}

#[gpui::test]
fn every_property_type_in_the_typed_fixture_renders(cx: &mut TestAppContext) {
    every_node_renders("typed", cx);
}

#[gpui::test]
fn every_property_type_in_the_vectors_fixture_renders(cx: &mut TestAppContext) {
    let Some(identical) = every_node_renders("vectors", cx) else {
        return;
    };
    // Each item holds the same vector as a VECTOR and as a LIST<FLOAT>.
    assert!(identical > 0, "the identical-vectors note shows");
}

#[gpui::test]
fn a_table_chip_and_a_graph_selection_fill_the_same_inspector(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    // A result the Query tab would hold, and its graph.
    let statement = "MATCH (p:Person)-[k:KNOWS]->(q:Person) RETURN p, k, q LIMIT 5";
    let rows = shell
        .read_with(cx, |s, _| {
            s.workspace()
                .get(id)
                .and_then(|db| db.session())
                .unwrap()
                .run(statement, Params::new(), RunOptions::default())
        })
        .wait()
        .unwrap();
    let person = match &rows.rows[0][0] {
        Value::Node(n) => n.clone(),
        other => panic!("not a node: {other:?}"),
    };
    let model = result_graph(&rows, None).model;
    shell.update(cx, |s, cx| {
        let db = s.route.workspace_mut().get_mut(id).unwrap();
        db.set_result(ResultSlot::Ready(Box::new(QueryResult {
            request: QueryRequest {
                statement: statement.into(),
                params: Params::new(),
                kind: RunKind::Run,
                options: RunOptions::default(),
            },
            output: QueryOutput::Rows(rows.clone()),
            took: Duration::ZERO,
            snapshot_at: std::time::SystemTime::now(),
        })));
        db.set_graph(DatabaseTab::Query, model);
        cx.notify();
    });

    // The table's chip: through `select_result_element`.
    let key = person.id.to_string();
    shell.update(cx, |s, cx| {
        s.select_result_element(id, Some(Selected::Node(key.clone())), cx)
    });
    cx.run_until_parked();
    // The result holds the node: it shows at once, before the read ends.
    let first = details(&shell, id, cx);
    match &first {
        Details::Loading { node: Some(n), .. } => assert_eq!(n.id, person.id),
        Details::Node(d) => assert_eq!(d.node.id, person.id),
        other => panic!("the node shows at once, not {other:?}"),
    }
    read(&shell, id, cx);
    let from_table = details(&shell, id, cx);
    assert!(matches!(&from_table, Details::Node(d) if d.node.id == person.id));

    // Cleared, then the same node clicked on the graph page.
    select(&shell, id, None, cx);
    assert!(drawn("inspector-empty".into(), cx));
    shell.update(cx, |s, cx| {
        s.record_page_selection(
            id,
            DatabaseTab::Query,
            Selection::of_nodes([key.clone()]),
            cx,
        )
    });
    cx.run_until_parked();
    read(&shell, id, cx);
    assert_eq!(details(&shell, id, cx), from_table);
    assert!(drawn("inspector-node".into(), cx));

    // Copy as JSON and Copy Cypher.
    shell.update(cx, |s, cx| s.inspector_copy_json(cx));
    let json: serde_json::Value = serde_json::from_str(&clipboard(cx)).expect("JSON");
    assert_eq!(json["type"], "NODE");
    assert_eq!(json["value"]["id"], person.id);
    shell.update(cx, |s, cx| s.inspector_copy_cypher(cx));
    assert_eq!(
        clipboard(cx),
        format!("MATCH (n) WHERE id(n) = {key} RETURN n LIMIT 1")
    );
    let message = shell.read_with(cx, |s, _| s.status_bar().message().cloned());
    assert!(message.is_some_and(|m| m.text.contains("statement")));

    // A relationship from the graph: its type and two ends.
    let rel = match &rows.rows[0][1] {
        Value::Relationship(r) => r.clone(),
        other => panic!("not a relationship: {other:?}"),
    };
    shell.update(cx, |s, cx| {
        s.record_page_selection(
            id,
            DatabaseTab::Query,
            Selection {
                nodes: Vec::new(),
                relationships: vec![rel.id.to_string()],
            },
            cx,
        )
    });
    // The query result can supply the property row before the ends arrive.
    cx.run_until_parked();
    shell.read_with(cx, |s, _| {
        let cells = &s.inspector.get(id).unwrap().cells;
        assert_eq!(
            cell_pairs(cells),
            vec![("weight".into(), rel.properties["weight"].clone())]
        );
    });
    read(&shell, id, cx);
    let Details::Relationship(d) = details(&shell, id, cx) else {
        panic!("a relationship reads as one");
    };
    assert_eq!((d.start.id, d.end.id), (rel.start, rel.end));
    assert!(drawn("inspector-relationship".into(), cx));
    assert!(drawn("inspector-start".into(), cx) && drawn("inspector-end".into(), cx));
    shell.update(cx, |s, cx| s.inspector_copy_cypher(cx));
    assert_eq!(
        clipboard(cx),
        format!("MATCH ()-[r]->() WHERE id(r) = {} RETURN r LIMIT 1", rel.id)
    );
    // Its end selects that node.
    click("inspector-end".into(), cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.route.selection().cloned()),
        Some(Selected::Node(rel.end.to_string()))
    );
}

#[gpui::test]
fn a_box_of_three_nodes_shows_a_count_and_a_list(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let three: Vec<String> = nodes(&shell, id, cx)
        .iter()
        .take(3)
        .map(|n| n.id.to_string())
        .collect();
    shell.update(cx, |s, cx| {
        let db = s.route.workspace_mut().get_mut(id).unwrap();
        db.select_many(SelectedElements::from_graph(&Selection::of_nodes(
            three.clone(),
        )));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(drawn("inspector-many-count".into(), cx));
    assert_eq!(count_title(3), "3 selected");
    shell.read_with(cx, |s, _| {
        let state = s.inspector.get(id).unwrap();
        assert_eq!(state.showing(), None, "nothing is read for several");
    });
    // A click on the second narrows to it.
    click("inspector-many-1".into(), cx);
    let selected = shell.read_with(cx, |s, _| s.route.selected_elements().clone());
    assert_eq!(
        selected,
        SelectedElements::one(Selected::Node(three[1].clone()))
    );
    read(&shell, id, cx);
    assert!(matches!(details(&shell, id, cx), Details::Node(_)));
}

#[gpui::test]
fn a_label_shows_its_count_properties_and_constraints(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    // Leave the Overview, so the inspector is what asks for the catalog.
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Schema, cx));
    select(&shell, id, Some(Selected::Label("Person".into())), cx);
    settle(&shell, cx, "the catalog loads", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.catalog().is_loaded())
    });
    cx.run_until_parked();
    assert!(drawn("inspector-type-count".into(), cx));
    assert!(drawn("inspector-type-property-id".into(), cx));
    shell.update(cx, |s, cx| s.inspector_copy_json(cx));
    let json: serde_json::Value = serde_json::from_str(&clipboard(cx)).expect("JSON");
    assert_eq!(json["name"], "Person");
    assert_eq!(json["count"], 30);
    assert!(
        json["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "person_id_unique")
    );
}

#[gpui::test]
fn a_node_with_500_relationships_reads_a_page_per_click(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    select(&shell, id, Some(Selected::Node(hub.id.to_string())), cx);
    read(&shell, id, cx);
    let groups = shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().groups().to_vec());
    assert_eq!(groups[0].group.count, 500);
    assert_eq!(groups[0].loaded.len(), NEIGHBOUR_PAGE, "capped at a page");
    assert!(groups[0].open);
    let rows = relationship_rows(&groups, None);
    assert!(rows.contains(&RelRow::More(0)), "with Show more");
    assert!(drawn("inspector-relationships".into(), cx));
    assert!(drawn("inspector-group-0".into(), cx));

    // Two clicks before the first page arrives read one page.
    shell.update(cx, |s, cx| {
        s.inspector_show_more(id, 0, cx);
        s.inspector_show_more(id, 0, cx);
    });
    read(&shell, id, cx);
    let loaded = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            s.inspector.get(id).unwrap().groups()[0].loaded.len()
        })
    };
    assert_eq!(loaded(&shell, cx), 2 * NEIGHBOUR_PAGE);
    shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
    read(&shell, id, cx);
    assert_eq!(loaded(&shell, cx), 3 * NEIGHBOUR_PAGE);

    // Closing and opening a group keeps what it read.
    shell.update(cx, |s, cx| s.inspector_toggle_group(id, 0, cx));
    shell.update(cx, |s, cx| s.inspector_toggle_group(id, 0, cx));
    assert_eq!(loaded(&shell, cx), 3 * NEIGHBOUR_PAGE);

    // A click on a neighbour selects it and puts it on the Query graph.
    let first = shell.read_with(cx, |s, _| {
        s.inspector.get(id).unwrap().groups()[0].loaded[0].clone()
    });
    click(format!("inspector-neighbour-{}", first.relationship.id), cx);
    let (selected, graph) = shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        (
            db.selection().cloned(),
            db.graph(DatabaseTab::Query).unwrap().clone(),
        )
    });
    assert_eq!(selected, Some(Selected::Node(first.node.id.to_string())));
    assert!(graph.node(&first.node.id.to_string()).is_some());
    assert!(graph.node(&hub.id.to_string()).is_some());
    assert!(
        graph
            .relationship(&first.relationship.id.to_string())
            .is_some()
    );
}

#[test]
fn the_relationship_rows_follow_the_groups() {
    use relatitor_core::inspect::NeighbourGroup;
    let group = |rel_type: &str, outgoing, count, open, loaded: usize| GroupView {
        group: NeighbourGroup {
            rel_type: rel_type.into(),
            outgoing,
            count,
        },
        open,
        loaded: (0..loaded)
            .map(|i| relatitor_core::inspect::Neighbour {
                relationship: relatitor_core::result::Relationship {
                    id: i as i64,
                    start: 0,
                    end: 1,
                    rel_type: rel_type.into(),
                    properties: Default::default(),
                },
                node: Node {
                    id: 1,
                    labels: Vec::new(),
                    properties: Default::default(),
                },
            })
            .collect(),
        stale: false,
    };
    let groups = vec![
        group("LINKS", true, 3, true, 2),
        group("OWNS", false, 1, false, 0),
        group("SELF", true, 1, true, 1),
    ];
    assert_eq!(
        relationship_rows(&groups, None),
        [
            RelRow::Header(0),
            RelRow::Neighbour(0, 0),
            RelRow::Neighbour(0, 1),
            RelRow::More(0),
            RelRow::Header(1),
            RelRow::Header(2),
            RelRow::Neighbour(2, 0),
        ]
    );
    // A failed page: its error under the group's Show more.
    assert_eq!(
        relationship_rows(&groups, Some(0)),
        [
            RelRow::Header(0),
            RelRow::Neighbour(0, 0),
            RelRow::Neighbour(0, 1),
            RelRow::More(0),
            RelRow::MoreError(0),
            RelRow::Header(1),
            RelRow::Header(2),
            RelRow::Neighbour(2, 0),
        ]
    );
    // Not under a closed group, nor one with nothing more to read.
    assert_eq!(
        relationship_rows(&groups, Some(1)),
        relationship_rows(&groups, None)
    );
    assert_eq!(
        relationship_rows(&groups, Some(2)),
        relationship_rows(&groups, None)
    );
    // An out-of-date open group says so under its heading, with a failed
    // read again under that, not under Show more (issue #271). A closed one
    // shows no rows.
    let mut stale = groups.clone();
    stale[0].stale = true;
    stale[1].stale = true;
    assert_eq!(
        relationship_rows(&stale, Some(0)),
        [
            RelRow::Header(0),
            RelRow::Stale(0),
            RelRow::MoreError(0),
            RelRow::Neighbour(0, 0),
            RelRow::Neighbour(0, 1),
            RelRow::More(0),
            RelRow::Header(1),
            RelRow::Header(2),
            RelRow::Neighbour(2, 0),
        ]
    );
    assert_eq!(relationship_rows(&stale, None)[1], RelRow::Stale(0));
    assert_eq!(relationship_rows(&stale, None).len(), 8);
    assert_eq!(group_title(&groups[0]), "→ LINKS");
    assert_eq!(group_title(&groups[1]), "← OWNS");
    assert_eq!(more_text(&groups[0], false), "Show more · 1 more");
    assert_eq!(more_text(&groups[0], true), "Loading…");
    assert_eq!(stale_text(true, false), "Out of date · reading again…");
    assert_eq!(stale_text(false, true), "Out of date");
    assert_eq!(reload_error_text("boom"), "Could not read again: boom");
    // Read again to the end of the last page read, never past the count.
    assert_eq!(reload_count(1, 2), 2);
    assert_eq!(reload_count(1, 80), NEIGHBOUR_PAGE);
    assert_eq!(reload_count(3 * NEIGHBOUR_PAGE, 499), 3 * NEIGHBOUR_PAGE);
    assert_eq!(reload_count(3 * NEIGHBOUR_PAGE, 120), 120);
    assert_eq!(reload_count(120, 500), 3 * NEIGHBOUR_PAGE);
    assert_eq!(reload_count(0, 0), 1);
}

#[test]
fn words_for_types_and_counts() {
    assert_eq!(count_text(Count::Known(1024)), "1,024");
    assert_eq!(count_text(Count::Unknown), "unknown");
    let property = relatitor_core::catalog::PropertyEntry {
        name: "id".into(),
        types: vec!["INTEGER NOT NULL".into()],
        mandatory: Some(true),
    };
    assert_eq!(property_text(&property), "INTEGER NOT NULL · mandatory");
    let vectors = relatitor_core::result::Map::from([
        (
            "a".to_owned(),
            Value::List((0..8).map(|i| Value::Float(i as f64)).collect()),
        ),
        (
            "b".to_owned(),
            Value::List((0..8).map(|i| Value::Float(i as f64)).collect()),
        ),
        ("c".to_owned(), Value::Integer(1)),
    ]);
    assert_eq!(identical_notes(&vectors), ["a and b hold the same vector."]);
}

#[test]
fn only_missing_elements_are_added_to_the_graph() {
    let node = |id: i64| Node {
        id,
        labels: vec!["Person".into()],
        properties: Default::default(),
    };
    let rel = relatitor_core::result::Relationship {
        id: 10,
        start: 1,
        end: 2,
        rel_type: "KNOWS".into(),
        properties: Default::default(),
    };
    let dangling = relatitor_core::result::Relationship {
        id: 11,
        start: 1,
        end: 99,
        ..rel.clone()
    };
    let mut model = relatitor_core::graph::GraphModel::new();
    let (nodes, rels) = missing_from(&mut model, &[node(1)], &[]);
    model.add(nodes, rels).unwrap();
    let (nodes, rels) = missing_from(&mut model, &[node(1), node(2), node(2)], &[rel, dangling]);
    assert_eq!(
        nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        ["2"]
    );
    assert_eq!(
        rels.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
        ["10"]
    );
}

#[test]
fn the_inspector_registers_its_copy_actions() {
    let registry = registry();
    for id in [
        "inspector.copy_json",
        "inspector.copy_cypher",
        "inspector.open_in_query",
    ] {
        let entry = registry
            .get(id)
            .unwrap_or_else(|| panic!("{id} is registered"));
        assert!(entry.shortcuts.is_empty());
    }
}

/// Once the database's preferences are loaded, a label chip takes the label's
/// saved slot (issue #30), as the graph and the table do, here slot 4 where
/// the count order would give Person the first; a label with no saved slot is
/// neutral.
#[gpui::test]
fn a_label_chip_takes_the_saved_slot(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let slot_of = |label: &str, shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        let labels = [label.to_owned()];
        shell.read_with(cx, |s, _| {
            chip_slot(s.workspace().get(id).expect("open"), &labels)
        })
    };
    let person = ColourSlot::new(3).expect("a slot");
    let mut prefs = DatabasePreferences::default();
    prefs.label_colours.assign("Person", person);
    shell.update(cx, |s, _| {
        s.route
            .workspace_mut()
            .get_mut(id)
            .expect("open")
            .set_preferences(PreferencesState::Loaded(Box::new(prefs)));
    });
    assert_eq!(slot_of("Person", &shell, cx), person.graph_slot());
    assert_eq!(slot_of("Nowhere", &shell, cx), LABEL_SLOTS);
}

// ---- expanding from the inspector, and a box on the page (issue #33) --------

/// Waits for the Graph view's expansion of database `id` to end.
fn expanded(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    settle(shell, cx, "the expansion ends", |s, cx| {
        s.query
            .get(id)
            .is_some_and(|tab| tab.views.graph.expansion_ended(cx))
    });
    cx.run_until_parked();
}

fn query_graph_counts(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> (usize, usize) {
    shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Query))
            .map_or((0, 0), |m| (m.nodes().len(), m.relationships().len()))
    })
}

#[gpui::test]
fn the_inspector_expands_a_node_and_a_group(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    select(&shell, id, Some(Selected::Node(hub.id.to_string())), cx);
    read(&shell, id, cx);
    assert!(drawn("inspector-expand".into(), cx));
    assert!(drawn("inspector-group-expand-0".into(), cx));

    // The `:LINKS` group: 500, read to the cap of 100 in id order, with the
    // hub, and a notice that there may be more.
    click("inspector-group-expand-0".into(), cx);
    expanded(&shell, id, cx);
    assert_eq!(
        query_graph_counts(&shell, id, cx),
        (1 + relatitor_core::graph::explore::EXPAND_LIMIT, 100)
    );
    let notice = shell.read_with(cx, |s, _| {
        s.query
            .get(id)
            .unwrap()
            .views
            .graph
            .notice()
            .map(str::to_owned)
    });
    assert_eq!(
        notice.as_deref(),
        Some(
            "Showing the first 100 neighbours. Expand a relationship group in the inspector for others."
        )
    );
    // The click on the button did not close the group.
    assert!(shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().groups()[0].open));

    // The `:OWNS` group adds its one owner. Close `:LINKS` so its header is
    // in view.
    shell.update(cx, |s, cx| s.inspector_toggle_group(id, 0, cx));
    cx.run_until_parked();
    click("inspector-group-expand-1".into(), cx);
    expanded(&shell, id, cx);
    assert_eq!(query_graph_counts(&shell, id, cx), (102, 101));

    // Expand neighbours reads every relationship either way, to the cap:
    // nothing new here, so the counts stay.
    click("inspector-expand".into(), cx);
    expanded(&shell, id, cx);
    let (nodes_after, rels_after) = query_graph_counts(&shell, id, cx);
    assert!(nodes_after >= 102 && rels_after >= 101);
}

#[gpui::test]
fn a_box_on_the_page_shows_how_many_are_selected(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    let three: Vec<String> = nodes(&shell, id, cx)
        .iter()
        .take(3)
        .map(|n| n.id.to_string())
        .collect();
    shell.update(cx, |s, cx| {
        s.handle_page_event(
            id,
            DatabaseTab::Query,
            &FromPage::SelectionChanged {
                selection: Selection::of_nodes(three.clone()),
                source: SelectionSource::Box,
            },
            cx,
        )
    });
    cx.run_until_parked();
    assert!(drawn("inspector-many-count".into(), cx));
    let selected = shell.read_with(cx, |s, _| s.route.selected_elements().clone());
    assert_eq!(
        selected,
        SelectedElements::from_graph(&Selection::of_nodes(three))
    );
    assert_eq!(count_title(3), "3 selected");
}

// ---- a failed page, and following a store live (issue #248) ---------------

/// Draws the shell again, so a test sees what a state change draws.
fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

#[gpui::test]
fn a_failed_page_shows_why_and_show_more_tries_again(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    select(&shell, id, Some(Selected::Node(hub.id.to_string())), cx);
    read(&shell, id, cx);
    let loaded = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            s.inspector.get(id).unwrap().groups()[0].loaded.clone()
        })
    };
    let first_page = loaded(&shell, cx);
    assert_eq!(first_page.len(), NEIGHBOUR_PAGE);

    // The next page fails, with the engine's words.
    let failure = SessionError::Engine {
        message: "the disk went away".into(),
    };
    let words = failure.to_string();
    shell.update(cx, |s, cx| {
        s.inspector.get_mut(id).unwrap().fail_next_page = Some(failure);
        s.inspector_show_more(id, 0, cx);
    });
    read(&shell, id, cx);
    let (error, rows) = shell.read_with(cx, |s, _| {
        let state = s.inspector.get(id).unwrap();
        (
            state.page_error.clone(),
            relationship_rows(state.groups(), state.page_error.as_ref().map(|e| e.0)),
        )
    });
    assert_eq!(error, Some((0, words.clone())));
    assert_eq!(loaded(&shell, cx), first_page, "the rows read stay");
    // The end of the group: the last neighbours, Show more, the error under it.
    let more = rows
        .iter()
        .position(|r| *r == RelRow::More(0))
        .expect("Show more stays");
    assert_eq!(rows[more + 1], RelRow::MoreError(0));
    shell.update(cx, |s, _| {
        s.inspector.get(id).unwrap().rows.scroll_to(more - 3);
    });
    redraw(&shell, cx);
    assert!(drawn("inspector-more-error-0".into(), cx));
    assert!(drawn(
        format!(
            "inspector-neighbour-{}",
            first_page[NEIGHBOUR_PAGE - 1].relationship.id
        ),
        cx
    ));
    assert_eq!(
        more_error_text(&words),
        format!("Could not read more: {words}")
    );

    // Show more again: this time it reads, and the error goes.
    click("inspector-more-0".into(), cx);
    read(&shell, id, cx);
    redraw(&shell, cx);
    assert_eq!(loaded(&shell, cx).len(), 2 * NEIGHBOUR_PAGE);
    assert_eq!(
        shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().page_error.clone()),
        None
    );
    assert!(!drawn("inspector-more-error-0".into(), cx));
}

#[test]
fn a_page_ends_loaded_failed_or_stopped() {
    let page = vec![relatitor_core::inspect::Neighbour {
        relationship: relatitor_core::result::Relationship {
            id: 1,
            start: 0,
            end: 2,
            rel_type: "LINKS".into(),
            properties: Default::default(),
        },
        node: Node {
            id: 2,
            labels: Vec::new(),
            properties: Default::default(),
        },
    }];
    let finished = RunState::Finished {
        took: Duration::ZERO,
    };
    assert_eq!(
        page_outcome(&finished, Some(page.clone())),
        PageOutcome::Loaded(page)
    );
    let failure = SessionError::Engine {
        message: "boom".into(),
    };
    assert_eq!(
        page_outcome(&RunState::Failed(failure.clone()), None),
        PageOutcome::Failed(failure.to_string())
    );
    assert_eq!(
        page_outcome(
            &RunState::TimedOut {
                limit: Duration::from_secs(30)
            },
            None
        ),
        PageOutcome::Failed("Reading stopped after 30 s, the timeout.".into())
    );
    // Stopped: a newer selection replaced it, so there is nothing to say.
    assert_eq!(
        page_outcome(&RunState::Cancelled, None),
        PageOutcome::Stopped
    );
    assert_eq!(page_outcome(&finished, None), PageOutcome::Stopped);
}

/// A directory store of two people, one of whom knows the other.
fn people_store() -> (TempFolder, PathBuf) {
    let dir = TempFolder::new();
    let path = dir.path().join("people");
    let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
    let mut conn = db.connect().expect("connect");
    let statement = "CREATE (:Person {id: 1, name: 'Ada'})\
                     -[:KNOWS {since: 2020}]->(:Person {id: 2, name: 'Bob'})";
    conn.query(statement)
        .unwrap_or_else(|err| panic!("{statement}: {err}"));
    drop(conn);
    db.checkpoint().expect("checkpoint");
    drop(db);
    (dir, path)
}

/// Lets the live read again come round, by the test clock, until `done`
/// holds for what the inspector of `id` shows.
fn refreshed_until(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Details) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(LIVE_REFRESH);
        cx.run_until_parked();
        read(shell, id, cx);
        if done(&details(shell, id, cx)) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "{what} did not show");
        // The engine is real: give the live reader a moment to see the commit.
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn property(details: &Details, key: &str) -> Option<Value> {
    match details {
        Details::Node(d) => d.node.properties.get(key).cloned(),
        Details::Relationship(d) => d.relationship.properties.get(key).cloned(),
        _ => None,
    }
}

#[gpui::test]
fn a_live_store_updates_the_selected_node(cx: &mut TestAppContext) {
    let (_dir, path) = people_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    let rows = query(
        &shell,
        id,
        "MATCH (a:Person {id: 1})-[k:KNOWS]->() RETURN a, k LIMIT 1",
        cx,
    );
    let (ada, knows) = match (&rows[0][0], &rows[0][1]) {
        (Value::Node(a), Value::Relationship(k)) => (a.clone(), k.clone()),
        other => panic!("a node and a relationship, not {other:?}"),
    };
    let refreshes = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().refresh.is_some())
    };

    // A snapshot cannot change: nothing is read again.
    select(&shell, id, Some(Selected::Node(ada.id.to_string())), cx);
    read(&shell, id, cx);
    assert_eq!(
        property(&details(&shell, id, cx), "name"),
        Some(Value::String("Ada".into()))
    );
    assert!(!refreshes(&shell, cx));

    // Following live: the inspector is made again for the new session.
    shell.update(cx, |s, cx| s.toggle_live(cx));
    settle(&shell, cx, "live", |s, _| {
        s.route().mode() == Mode::ReadOnlyLive
    });
    read(&shell, id, cx);
    assert!(refreshes(&shell, cx));
    assert_eq!(
        property(&details(&shell, id, cx), "name"),
        Some(Value::String("Ada".into()))
    );

    // A writer changes the node: the inspector shows the new name.
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    writer
        .connect()
        .expect("connect the writer")
        .query("MATCH (p:Person {id: 1}) SET p.name = 'Grace'")
        .expect("write");
    refreshed_until(&shell, id, cx, "the new name", |d| {
        property(d, "name") == Some(Value::String("Grace".into()))
    });
    assert!(drawn("inspector-node".into(), cx));
    // The groups stay: one KNOWS, open, with Bob.
    let groups = shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().groups().to_vec());
    assert_eq!(groups.len(), 1);
    assert!(groups[0].open);
    assert_eq!(groups[0].loaded.len(), 1);

    // And a relationship.
    select(
        &shell,
        id,
        Some(Selected::Relationship(knows.id.to_string())),
        cx,
    );
    read(&shell, id, cx);
    assert!(refreshes(&shell, cx));
    assert_eq!(
        property(&details(&shell, id, cx), "since"),
        Some(Value::Integer(2020))
    );
    writer
        .connect()
        .expect("connect the writer")
        .query("MATCH ()-[k:KNOWS]->() SET k.since = 2021")
        .expect("write");
    refreshed_until(&shell, id, cx, "the new year", |d| {
        property(d, "since") == Some(Value::Integer(2021))
    });
    assert!(drawn("inspector-relationship".into(), cx));

    // The writer goes before the reader.
    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

// ---- out-of-date neighbour rows on a live store (issue #271) ---------------

/// Lets the live read again come round, by the test clock, until `done`
/// holds for the inspector of `id`.
fn state_refreshed_until(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&super::state::InspectorState) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(LIVE_REFRESH);
        cx.run_until_parked();
        read(shell, id, cx);
        if shell.read_with(cx, |s, _| done(s.inspector.get(id).expect("an inspector"))) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "{what} did not show");
        // The engine is real: give the live reader a moment to see the commit.
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Follows database `id` live with node `node` selected in the inspector.
fn follow_live(shell: &Entity<Shell>, id: DatabaseId, node: i64, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    select(shell, id, Some(Selected::Node(node.to_string())), cx);
    read(shell, id, cx);
    shell.update(cx, |s, cx| s.toggle_live(cx));
    settle(shell, cx, "live", |s, _| {
        s.route().mode() == Mode::ReadOnlyLive
    });
    read(shell, id, cx);
}

fn ids(rows: &[relatitor_core::inspect::Neighbour]) -> Vec<i64> {
    rows.iter().map(|n| n.relationship.id).collect()
}

/// The relationship ids of the rows whose neighbour is named one of `names`.
fn ids_named(rows: &[relatitor_core::inspect::Neighbour], names: &[&str]) -> Vec<i64> {
    rows.iter()
        .filter(|n| {
            names
                .iter()
                .any(|name| n.node.properties.get("name") == Some(&Value::String((*name).into())))
        })
        .map(|n| n.relationship.id)
        .collect()
}

fn groups(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<GroupView> {
    shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().groups().to_vec())
}

/// Runs `statement` on the writer.
fn write(writer: &relate::Database, statement: &str) {
    writer
        .connect()
        .expect("connect the writer")
        .query(statement)
        .unwrap_or_else(|err| panic!("{statement}: {err}"));
}

#[gpui::test]
fn a_group_opened_by_hand_follows_a_live_store(cx: &mut TestAppContext) {
    use relatitor_core::inspect::OPEN_GROUPS;
    // A node with more groups than are read with it.
    let dir = TempFolder::new();
    let path = dir.path().join("centre");
    {
        let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
        let mut conn = db.connect().expect("connect");
        let statement = "CREATE (c:Centre {name: 'centre'}) \
                         CREATE (c)-[:A]->(:Leaf {name: 'a'}), (c)-[:B]->(:Leaf {name: 'b'}), \
                         (c)-[:C]->(:Leaf {name: 'c'}), (c)-[:D]->(:Leaf {name: 'd'})";
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
        drop(conn);
        db.checkpoint().expect("checkpoint");
    }
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let centre = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Centre"])
        .expect("the centre");
    follow_live(&shell, id, centre.id, cx);
    let last = OPEN_GROUPS;
    let before = groups(&shell, id, cx);
    assert_eq!(before.len(), OPEN_GROUPS + 1);
    assert_eq!(before[last].group.rel_type, "D");
    assert!(!before[last].open && before[last].loaded.is_empty());

    // Opened by hand: it reads its first page.
    shell.update(cx, |s, cx| s.inspector_toggle_group(id, last, cx));
    read(&shell, id, cx);
    assert_eq!(groups(&shell, id, cx)[last].loaded.len(), 1);

    // The writer adds a D: the group shows it, and agrees with its count.
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (c:Centre) CREATE (c)-[:D]->(:Leaf {name: 'new'})",
    );
    state_refreshed_until(&shell, id, cx, "the new neighbour", |state| {
        state.groups()[last].loaded.len() == 2
    });
    let group = groups(&shell, id, cx)[last].clone();
    assert_eq!(group.group.count, 2);
    assert!(!group.stale, "read again");
    assert!(group.open);
    assert_eq!(ids_named(&group.loaded, &["new"]).len(), 1);
    redraw(&shell, cx);
    assert!(!drawn(format!("inspector-stale-{last}"), cx));

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_group_paged_past_one_page_follows_a_live_store(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    follow_live(&shell, id, hub.id, cx);
    // Show more twice: three pages.
    for _ in 0..2 {
        shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
        read(&shell, id, cx);
    }
    let before = groups(&shell, id, cx)[0].loaded.clone();
    assert_eq!(before.len(), 3 * NEIGHBOUR_PAGE);

    // The writer takes away one of the first page and one of the third, and
    // adds one: every row shown after the first moves.
    let gone = ids_named(&before, &["leaf 10", "leaf 121"]);
    assert_eq!(gone.len(), 2);
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (:Hub)-[r:LINKS]->(l:Leaf) WHERE l.name IN ['leaf 10', 'leaf 121'] DELETE r",
    );
    write(
        &writer,
        "MATCH (h:Hub) CREATE (h)-[:LINKS]->(:Leaf {name: 'leaf 501'})",
    );
    state_refreshed_until(&shell, id, cx, "the rows read again", |state| {
        let group = &state.groups()[0];
        group.group.count == 499
            && !group.stale
            && !group
                .loaded
                .iter()
                .any(|n| gone.contains(&n.relationship.id))
    });
    let group = groups(&shell, id, cx)[0].clone();
    assert_eq!(
        group.loaded.len(),
        3 * NEIGHBOUR_PAGE,
        "as many as were shown"
    );
    // The same rows as a fresh read of that many.
    let fresh = shell.read_with(cx, |s, _| {
        let session = s.workspace().get(id).and_then(|db| db.session()).unwrap();
        relatitor_core::inspect::reload_neighbours(
            session,
            hub.id,
            &group.group,
            3 * NEIGHBOUR_PAGE,
            RunOptions::default(),
        )
    });
    assert_eq!(
        ids(&group.loaded),
        ids(&fresh.wait().expect("a fresh read"))
    );

    // Show more goes on from there, with no row twice.
    shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
    read(&shell, id, cx);
    let more = groups(&shell, id, cx)[0].loaded.clone();
    assert_eq!(more.len(), 4 * NEIGHBOUR_PAGE);
    let unique: std::collections::HashSet<i64> = ids(&more).into_iter().collect();
    assert_eq!(unique.len(), more.len());

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_failed_read_again_keeps_the_rows_and_says_why(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    follow_live(&shell, id, hub.id, cx);
    shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
    read(&shell, id, cx);
    let before = groups(&shell, id, cx)[0].loaded.clone();
    assert_eq!(before.len(), 2 * NEIGHBOUR_PAGE);
    let gone = ids_named(&before, &["leaf 3"]);
    assert_eq!(gone.len(), 1);

    // The read again after the writer's change fails.
    let failure = SessionError::Engine {
        message: "the disk went away".into(),
    };
    let words = failure.to_string();
    shell.update(cx, |s, _| {
        s.inspector.get_mut(id).unwrap().fail_next_page = Some(failure);
    });
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (:Hub)-[r:LINKS]->(l:Leaf {name: 'leaf 3'}) DELETE r",
    );
    state_refreshed_until(&shell, id, cx, "the failed read again", |state| {
        state.page_error.is_some()
    });
    let (error, group, rows) = shell.read_with(cx, |s, _| {
        let state = s.inspector.get(id).unwrap();
        (
            state.page_error.clone(),
            state.groups()[0].clone(),
            relationship_rows(state.groups(), state.page_error.as_ref().map(|e| e.0)),
        )
    });
    assert_eq!(error, Some((0, words.clone())));
    assert!(group.stale, "still out of date");
    // The count is 499, or still 500 when the live reader saw the commit
    // between the node's statements; the next round has it either way.
    assert!((499..=500).contains(&group.group.count));
    // The rows read stay. They are those read before the change, or, when
    // a round's quiet check (issue #309) saw the commit before the node's
    // read did, the rows that check read, already without the one taken away.
    assert_eq!(group.loaded.len(), before.len(), "the rows read stay");
    assert!(
        ids(&group.loaded) == ids(&before) || !ids(&group.loaded).contains(&gone[0]),
        "the rows read stay"
    );
    assert_eq!(
        rows[..3],
        [RelRow::Header(0), RelRow::Stale(0), RelRow::MoreError(0)]
    );
    redraw(&shell, cx);
    assert!(drawn("inspector-stale-0".into(), cx));
    assert!(drawn("inspector-more-error-0".into(), cx));

    // The next round reads them again, and the error goes.
    state_refreshed_until(&shell, id, cx, "the rows read again", |state| {
        !state.groups()[0].stale && state.groups()[0].group.count == 499
    });
    let (error, group) = shell.read_with(cx, |s, _| {
        let state = s.inspector.get(id).unwrap();
        (state.page_error.clone(), state.groups()[0].clone())
    });
    assert_eq!(error, None);
    assert_eq!(group.loaded.len(), 2 * NEIGHBOUR_PAGE);
    assert!(!ids(&group.loaded).contains(&gone[0]));
    redraw(&shell, cx);
    assert!(!drawn("inspector-stale-0".into(), cx));
    assert!(!drawn("inspector-more-error-0".into(), cx));

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

// ---- rows that change with the same count on a live store (issue #309) -----

#[test]
fn the_groups_checked_are_those_the_node_read_does_not_cover() {
    use relatitor_core::inspect::{Neighbour, NeighbourGroup};
    let group = |loaded: usize, stale: bool| GroupView {
        group: NeighbourGroup {
            rel_type: "T".into(),
            outgoing: true,
            count: 500,
        },
        open: loaded > 0,
        loaded: (0..loaded)
            .map(|i| Neighbour {
                relationship: relatitor_core::result::Relationship {
                    id: i as i64,
                    start: 0,
                    end: 1,
                    rel_type: "T".into(),
                    properties: Default::default(),
                },
                node: Node {
                    id: 1,
                    labels: Vec::new(),
                    properties: Default::default(),
                },
            })
            .collect(),
        stale,
    };
    let groups = vec![
        // Read with the node, one page: its first page covers it.
        group(NEIGHBOUR_PAGE, false),
        // Paged past one page.
        group(2 * NEIGHBOUR_PAGE, false),
        // Paged past one page, but out of date: it is read again anyway.
        group(2 * NEIGHBOUR_PAGE, true),
        // Not read with the node and never opened: nothing shown.
        group(0, false),
        // Opened by hand.
        group(1, false),
        // Opened by hand and out of date.
        group(1, true),
    ];
    assert_eq!(groups_to_check(&groups, 3), [1, 4]);
    // With no first pages, every group that shows rows and is current.
    assert_eq!(groups_to_check(&groups, 0), [0, 1, 4]);
    assert_eq!(groups_to_check(&[], 3), Vec::<usize>::new());
}

#[gpui::test]
fn a_group_paged_past_one_page_notices_rows_changed_with_the_same_count(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    follow_live(&shell, id, hub.id, cx);
    // Show more twice: three pages.
    for _ in 0..2 {
        shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
        read(&shell, id, cx);
    }
    let before = groups(&shell, id, cx)[0].loaded.clone();
    assert_eq!(before.len(), 3 * NEIGHBOUR_PAGE);
    let gone = ids_named(&before, &["leaf 121"]);
    assert_eq!(gone.len(), 1);

    // In one statement the writer takes away one of the third page and adds
    // one at the end: the count stays 500 and the first page is the same, so
    // the node read again is the same.
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (:Hub)-[r:LINKS]->(:Leaf {name: 'leaf 121'}) DELETE r \
         WITH count(*) AS gone \
         MATCH (h:Hub) CREATE (h)-[:LINKS]->(:Leaf {name: 'leaf 501'})",
    );
    state_refreshed_until(&shell, id, cx, "the changed rows", |state| {
        let group = &state.groups()[0];
        // Quiet: never out of date, never Loading….
        assert!(!group.stale, "the group is not marked out of date");
        assert_eq!(state.loading_group, None, "nothing shows as loading");
        group.loaded.len() == 3 * NEIGHBOUR_PAGE
            && !group
                .loaded
                .iter()
                .any(|n| gone.contains(&n.relationship.id))
    });
    let group = groups(&shell, id, cx)[0].clone();
    assert_eq!(group.group.count, 500);
    assert!(!group.stale);
    // The same rows as a fresh read of that many.
    let fresh = shell.read_with(cx, |s, _| {
        let session = s.workspace().get(id).and_then(|db| db.session()).unwrap();
        relatitor_core::inspect::reload_neighbours(
            session,
            hub.id,
            &group.group,
            3 * NEIGHBOUR_PAGE,
            RunOptions::default(),
        )
    });
    assert_eq!(group.loaded, fresh.wait().expect("a fresh read"));
    redraw(&shell, cx);
    assert!(!drawn("inspector-stale-0".into(), cx));

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_group_opened_by_hand_notices_rows_changed_with_the_same_count(cx: &mut TestAppContext) {
    use relatitor_core::inspect::OPEN_GROUPS;
    // A node with more groups than are read with it.
    let dir = TempFolder::new();
    let path = dir.path().join("centre");
    {
        let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
        let mut conn = db.connect().expect("connect");
        let statement = "CREATE (c:Centre {name: 'centre'}) \
                         CREATE (c)-[:A]->(:Leaf {name: 'a'}), (c)-[:B]->(:Leaf {name: 'b'}), \
                         (c)-[:C]->(:Leaf {name: 'c'}), (c)-[:D]->(:Leaf {name: 'd'})";
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
        drop(conn);
        db.checkpoint().expect("checkpoint");
    }
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let centre = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Centre"])
        .expect("the centre");
    follow_live(&shell, id, centre.id, cx);
    let last = OPEN_GROUPS;
    assert_eq!(groups(&shell, id, cx)[last].group.rel_type, "D");

    // Opened by hand: it reads its first page.
    shell.update(cx, |s, cx| s.inspector_toggle_group(id, last, cx));
    read(&shell, id, cx);
    let before = groups(&shell, id, cx)[last].loaded.clone();
    assert_eq!(ids_named(&before, &["d"]).len(), 1);

    // In one statement the writer swaps its one D for another: the count
    // stays 1.
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (:Centre)-[r:D]->(:Leaf {name: 'd'}) DELETE r \
         WITH count(*) AS gone \
         MATCH (c:Centre) CREATE (c)-[:D]->(:Leaf {name: 'd2'})",
    );
    state_refreshed_until(&shell, id, cx, "the new neighbour", |state| {
        let group = &state.groups()[last];
        assert!(!group.stale, "the group is not marked out of date");
        assert_eq!(state.loading_group, None, "nothing shows as loading");
        ids_named(&group.loaded, &["d2"]).len() == 1
    });
    let group = groups(&shell, id, cx)[last].clone();
    assert_eq!(group.group.count, 1);
    assert!(group.open);
    assert_eq!(group.loaded.len(), 1);
    assert!(
        ids_named(&group.loaded, &["d"]).is_empty(),
        "the old one is gone"
    );
    redraw(&shell, cx);
    assert!(!drawn(format!("inspector-stale-{last}"), cx));

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn show_more_during_a_check_reads_the_next_page(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    follow_live(&shell, id, hub.id, cx);
    shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
    read(&shell, id, cx);
    assert_eq!(groups(&shell, id, cx)[0].loaded.len(), 2 * NEIGHBOUR_PAGE);

    // The test clock comes round to a live round and its check of the group.
    settle(&shell, cx, "a check", |s, _| {
        s.inspector.get(id).is_some_and(|state| state.is_checking())
    });
    // Show more stops the check and reads the next page.
    shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().loading_group),
        Some(0),
        "Loading… shows"
    );
    read(&shell, id, cx);
    let group = groups(&shell, id, cx)[0].clone();
    assert_eq!(group.loaded.len(), 3 * NEIGHBOUR_PAGE);
    assert!(!group.stale);
    let unique: std::collections::HashSet<i64> = ids(&group.loaded).into_iter().collect();
    assert_eq!(unique.len(), group.loaded.len());
    assert_eq!(
        shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().loading_group),
        None
    );

    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

// ---- bounded live checks (issue #369) --------------------------------------

#[gpui::test]
fn live_rounds_share_a_limit_and_mark_deep_rows_out_of_date(cx: &mut TestAppContext) {
    use super::state::LIVE_RELOAD_ROWS;

    let (_dir, path) = hub_store();
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        write(
            &db,
            "MATCH (h:Hub) UNWIND range(501, 2000) AS i \
             CREATE (h)-[:LINKS]->(:Leaf {name: 'leaf ' + toString(i)})",
        );
        write(
            &db,
            "MATCH (h:Hub) UNWIND range(1, 300) AS i \
             CREATE (h)-[:M]->(:Leaf), (h)-[:N]->(:Leaf)",
        );
        db.checkpoint().unwrap();
    }
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .unwrap();
    follow_live(&shell, id, hub.id, cx);

    // Load the same rows as 52 pages of Show more without advancing the
    // test clock through dozens of reads before the first live round.
    for (g, count) in [2000, 300, 300].into_iter().enumerate() {
        let rows = shell
            .read_with(cx, |s, _| {
                let group = &s.inspector.get(id).unwrap().groups()[g].group;
                let session = s.workspace().get(id).unwrap().session().unwrap();
                relatitor_core::inspect::reload_neighbours(
                    session,
                    hub.id,
                    group,
                    count,
                    RunOptions::default(),
                )
            })
            .wait()
            .unwrap();
        assert_eq!(rows.len(), count);
        shell.update(cx, |s, _| {
            s.inspector.get_mut(id).unwrap().groups[g].loaded = rows
        });
    }
    let before = groups(&shell, id, cx);
    assert_eq!(ids_named(&before[0].loaded, &["leaf 1900"]).len(), 1);
    let writer = relate::Database::open(path.to_str().unwrap()).unwrap();
    write(
        &writer,
        "MATCH (:Hub)-[r:LINKS]->(:Leaf {name: 'leaf 1900'}) DELETE r \
         WITH count(*) AS gone MATCH (h:Hub) CREATE (h)-[:LINKS]->(:Leaf {name: 'new'})",
    );
    // Wait for this reader to see the replacement. Its count and first page
    // are unchanged.
    let started = Instant::now();
    while query(
        &shell,
        id,
        "MATCH (l:Leaf {name: 'new'}) RETURN l LIMIT 1",
        cx,
    )
    .is_empty()
    {
        assert!(started.elapsed() < PATIENCE);
        std::thread::sleep(Duration::from_millis(20));
    }

    // Only one of the two smaller groups fits. The next round retries the
    // stale one first and still cannot reread all 2,000 rows.
    for (choice, skipped) in [(ThemeChoice::Dark, 2), (ThemeChoice::Light, 1)] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        cx.executor().advance_clock(LIVE_REFRESH);
        cx.run_until_parked();
        read(&shell, id, cx);
        shell.read_with(cx, |s, _| {
            let state = s.inspector.get(id).unwrap();
            let groups = state.groups();
            assert_eq!(LIVE_RELOAD_ROWS - state.reload_left, 300);
            assert_eq!(groups[0].group.count, 2000);
            assert_eq!(groups[0].loaded, before[0].loaded);
            assert!(groups[0].stale);
            assert!(groups[skipped].stale);
            assert!(!groups[3 - skipped].stale);
        });
        redraw(&shell, cx);
        assert!(drawn("inspector-stale-0".into(), cx));
    }

    // Even a fully loaded group with no Show more row can be refreshed.
    // Stop the test clock from starting a third live round as we wait for
    // this explicit read of all 2,000 rows to finish.
    shell.update(cx, |s, _| s.inspector.get_mut(id).unwrap().refresh = None);
    for _ in 0..2 {
        shell.update(cx, |s, cx| s.inspector_toggle_group(id, 0, cx));
    }
    read(&shell, id, cx);
    let after = groups(&shell, id, cx);
    assert!(after[0].open);
    assert!(!after[0].stale);
    assert_eq!(after[0].loaded.len(), 2000);
    assert!(ids_named(&after[0].loaded, &["leaf 1900"]).is_empty());
    assert_eq!(ids_named(&after[0].loaded, &["new"]).len(), 1);
    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

// ---- copy text made on the click (issue #242) ------------------------------

fn node_with(id: i64, properties: &[(&str, Value)]) -> Node {
    Node {
        id,
        labels: vec!["Thing".into()],
        properties: properties
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    }
}

fn cell_pairs(cells: &PropertyCells) -> Vec<(String, Value)> {
    cells
        .cells()
        .iter()
        .map(|cell| (cell.key.to_string(), (*cell.value).clone()))
        .collect()
}

fn map_pairs(node: &Node) -> Vec<(String, Value)> {
    node.properties
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

#[test]
fn property_cells_follow_the_node_read() {
    let mut cells = PropertyCells::default();
    assert!(cells.cells().is_empty());

    // Keys in the map's order, not the order written.
    let first = node_with(
        7,
        &[
            ("zeta", Value::Integer(1)),
            ("alpha", Value::String("a".into())),
            ("mid", Value::Boolean(true)),
        ],
    );
    cells.sync(&first);
    let keys: Vec<String> = cell_pairs(&cells).into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["alpha", "mid", "zeta"]);
    assert_eq!(cell_pairs(&cells), map_pairs(&first));

    // The same node read again keeps the cells it has.
    let before: Vec<Rc<Value>> = cells.cells().iter().map(|c| c.value.clone()).collect();
    cells.sync(&first.clone());
    for (old, cell) in before.iter().zip(cells.cells()) {
        assert!(Rc::ptr_eq(old, &cell.value), "{} is kept", cell.key);
    }

    // A read again with a changed property gives the new value.
    let changed = node_with(
        7,
        &[
            ("zeta", Value::Integer(2)),
            ("alpha", Value::String("a".into())),
            ("mid", Value::Boolean(true)),
        ],
    );
    cells.sync(&changed);
    assert_eq!(cell_pairs(&cells), map_pairs(&changed));

    // A property removed, then another node with the same values.
    let fewer = node_with(7, &[("alpha", Value::String("a".into()))]);
    cells.sync(&fewer);
    assert_eq!(cell_pairs(&cells), map_pairs(&fewer));
    let kept = cells.cells()[0].value.clone();
    let other = node_with(8, &[("alpha", Value::String("a".into()))]);
    cells.sync(&other);
    assert!(!Rc::ptr_eq(&kept, &cells.cells()[0].value));
    assert_eq!(cell_pairs(&cells), map_pairs(&other));

    // A relationship's rows are made from its map, in its order.
    assert_eq!(
        cell_pairs(&PropertyCells::from_map(&first.properties)),
        map_pairs(&first)
    );
}

/// A directory store with one node holding a string, an integer, a date, a
/// point and a list.
fn kinds_store() -> (TempFolder, PathBuf) {
    let dir = TempFolder::new();
    let path = dir.path().join("kinds");
    let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
    let mut conn = db.connect().expect("connect");
    let statement = "CREATE (:Thing {text: 'a line, \"quoted\"', count: 1234567, \
                     day: date('2024-02-29'), place: point({x: 1.5, y: -2.25}), \
                     items: ['one', 'two', 'three']})";
    conn.query(statement)
        .unwrap_or_else(|err| panic!("{statement}: {err}"));
    drop(conn);
    db.checkpoint().expect("checkpoint");
    drop(db);
    (dir, path)
}

fn clear_clipboard(cx: &mut VisualTestContext, text: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
}

#[gpui::test]
fn copying_a_value_copies_the_text_it_did_before(cx: &mut TestAppContext) {
    let (_dir, path) = kinds_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let thing = nodes(&shell, id, cx).first().expect("the node").clone();
    select(&shell, id, Some(Selected::Node(thing.id.to_string())), cx);
    read(&shell, id, cx);
    redraw(&shell, cx);

    for (key, kind) in [
        ("text", "STRING"),
        ("count", "INTEGER"),
        ("day", "DATE"),
        ("place", "POINT"),
        ("items", "LIST"),
    ] {
        let value = thing
            .properties
            .get(key)
            .unwrap_or_else(|| panic!("the node has `{key}`"));
        let tag = serde_json::to_value(value).expect("a value as JSON")["type"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(tag.starts_with(kind), "`{key}` is a {kind}, not {tag}");
        // The text the row built while drawing, before issue #242.
        let before = cell_text(value);

        // A click on the row's Copy.
        clear_clipboard(cx, "");
        click(format!("inspector-copy-value-{key}"), cx);
        assert_eq!(clipboard(cx), before, "Copy of `{key}`");

        // The handler, called on its own.
        clear_clipboard(cx, "");
        shell.update(cx, |s, cx| s.inspector_copy_property(id, key, cx));
        assert_eq!(clipboard(cx), before, "inspector_copy_property(`{key}`)");
    }
    // A key the node does not have copies nothing.
    clear_clipboard(cx, "kept");
    shell.update(cx, |s, cx| s.inspector_copy_property(id, "missing", cx));
    assert_eq!(clipboard(cx), "kept");

    // The rows draw the cells, which hold the node's values.
    let cells = shell.read_with(cx, |s, _| {
        cell_pairs(&s.inspector.get(id).expect("an inspector").cells)
    });
    assert_eq!(cells, map_pairs(&thing));

    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_live_store_updates_the_rows_and_what_copy_copies(cx: &mut TestAppContext) {
    let (_dir, path) = people_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let rows = query(&shell, id, "MATCH (a:Person {id: 1}) RETURN a LIMIT 1", cx);
    let Value::Node(ada) = &rows[0][0] else {
        panic!("a node");
    };
    follow_live(&shell, id, ada.id, cx);
    redraw(&shell, cx);
    click("inspector-copy-value-name".into(), cx);
    assert_eq!(clipboard(cx), "Ada");

    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(&writer, "MATCH (p:Person {id: 1}) SET p.name = 'Grace'");
    refreshed_until(&shell, id, cx, "the new name", |d| {
        property(d, "name") == Some(Value::String("Grace".into()))
    });
    // The rows hold the new value.
    let shown = shell.read_with(cx, |s, _| {
        cell_pairs(&s.inspector.get(id).expect("an inspector").cells)
    });
    assert!(
        shown.contains(&("name".to_owned(), Value::String("Grace".into()))),
        "{shown:?}"
    );
    // Copy copies the value as it is when clicked: before the panel is drawn
    // again, and after.
    clear_clipboard(cx, "");
    shell.update(cx, |s, cx| s.inspector_copy_property(id, "name", cx));
    assert_eq!(clipboard(cx), "Grace");
    redraw(&shell, cx);
    clear_clipboard(cx, "");
    click("inspector-copy-value-name".into(), cx);
    assert_eq!(clipboard(cx), "Grace");

    // A relationship's property rows copy on the click too.
    let rows = query(&shell, id, "MATCH ()-[k:KNOWS]->() RETURN k LIMIT 1", cx);
    let Value::Relationship(knows) = &rows[0][0] else {
        panic!("a relationship");
    };
    select(
        &shell,
        id,
        Some(Selected::Relationship(knows.id.to_string())),
        cx,
    );
    read(&shell, id, cx);
    let since = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            let cells = s.inspector.get(id).unwrap().cells.cells();
            assert_eq!(cells[0].key.as_ref(), "since");
            cells[0].value.clone()
        })
    };
    let before = since(cx);
    assert_eq!(*before, Value::Integer(2020));
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        redraw(&shell, cx);
        assert!(Rc::ptr_eq(&before, &since(cx)));
        clear_clipboard(cx, "");
        click("inspector-copy-value-since".into(), cx);
        assert_eq!(clipboard(cx), cell_text(&before));
    }

    // An unchanged live read keeps the cell. A changed read replaces it.
    cx.executor().advance_clock(LIVE_REFRESH);
    cx.run_until_parked();
    read(&shell, id, cx);
    assert!(Rc::ptr_eq(&before, &since(cx)));
    write(&writer, "MATCH ()-[k:KNOWS]->() SET k.since = 2021");
    refreshed_until(&shell, id, cx, "the new year", |d| {
        property(d, "since") == Some(Value::Integer(2021))
    });
    let after = since(cx);
    assert!(!Rc::ptr_eq(&before, &after));
    assert_eq!(*after, Value::Integer(2021));
    redraw(&shell, cx);
    clear_clipboard(cx, "");
    click("inspector-copy-value-since".into(), cx);
    assert_eq!(clipboard(cx), cell_text(&after));

    // The writer goes before the reader.
    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

/// What Open in Query left in database `id`'s Query tab: the tab showing,
/// the editor's text, the Params panel's rows as name, kind and text, and
/// whether the panel is open; and, once it is run as the Query tab runs it,
/// the result's rows.
struct OpenedInQuery {
    tab: DatabaseTab,
    text: String,
    params: Vec<(String, ParamKind, String)>,
    params_open: bool,
    found: Vec<Vec<Value>>,
}

/// Reads what Open in Query left, checks that nothing ran, then runs it.
fn opened_in_query_then_run(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> OpenedInQuery {
    let (tab, text, params, params_open, nothing_ran) = shell.read_with(cx, |s, cx| {
        let tab = s.query.get(id).expect("Open in Query makes the Query tab");
        (
            s.route().tab(),
            tab.editor.read(cx).text().to_owned(),
            tab.params
                .to_rows(cx)
                .into_iter()
                .map(|row| (row.name, row.kind, row.text))
                .collect::<Vec<_>>(),
            tab.params.is_open(),
            *tab.runner.read(cx).state() == RunState::Idle
                && *s.workspace().get(id).unwrap().result() == ResultSlot::Empty,
        )
    });
    assert!(nothing_ran, "Open in Query runs nothing");
    shell.update(cx, |s, cx| s.run_query(id, RunKind::Run, cx));
    settle(shell, cx, "the statement runs", move |s, _| {
        matches!(
            s.workspace().get(id).map(|db| db.result()),
            Some(ResultSlot::Ready(_) | ResultSlot::Failed(_))
        )
    });
    let slot = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone());
    let ResultSlot::Ready(result) = slot else {
        panic!("the statement runs: {slot:?}");
    };
    let found = result.output.rows().expect("rows").rows.clone();
    OpenedInQuery {
        tab,
        text,
        params,
        params_open,
        found,
    }
}

/// Open in Query (issue #243), from the button beside Copy Cypher: the
/// node's statement in the Query tab, its id the `$id` parameter in the
/// Params panel and not in the text; run, it gives that node.
#[gpui::test]
fn open_in_query_loads_a_node_with_its_id_as_a_parameter(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let node = nodes(&shell, id, cx)
        .into_iter()
        .max_by_key(|n| n.id)
        .expect("a node");
    select(&shell, id, Some(Selected::Node(node.id.to_string())), cx);
    read(&shell, id, cx);
    redraw(&shell, cx);
    assert!(drawn("inspector-copy-cypher".into(), cx));
    click("inspector-open-in-query".into(), cx);

    let opened = opened_in_query_then_run(&shell, id, cx);
    assert_eq!(opened.tab, DatabaseTab::Query);
    assert_eq!(opened.text, OPEN_NODE, "the id is not in the text");
    assert_eq!(
        opened.params,
        [("id".to_owned(), ParamKind::Integer, node.id.to_string())]
    );
    assert!(opened.params_open, "the Params panel shows the id");
    assert_eq!(opened.found.len(), 1);
    assert!(matches!(&opened.found[0][0], Value::Node(n) if n.id == node.id));
}

/// The same for a relationship selected on the Query graph, from the action.
/// A label has no statement to open, and leaves the Query tab as it was.
#[gpui::test]
fn open_in_query_loads_a_relationship_with_its_id_as_a_parameter(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let rows = query(&shell, id, "MATCH ()-[k:KNOWS]->() RETURN k LIMIT 1", cx);
    let Value::Relationship(knows) = &rows[0][0] else {
        panic!("a relationship");
    };
    shell.update(cx, |s, cx| {
        s.record_page_selection(
            id,
            DatabaseTab::Query,
            Selection {
                nodes: Vec::new(),
                relationships: vec![knows.id.to_string()],
            },
            cx,
        )
    });
    read(&shell, id, cx);
    redraw(&shell, cx);
    assert!(drawn("inspector-relationship".into(), cx));
    assert!(drawn("inspector-open-in-query".into(), cx));
    shell.update(cx, |s, cx| s.inspector_open_in_query(cx));
    cx.run_until_parked();

    let opened = opened_in_query_then_run(&shell, id, cx);
    assert_eq!(opened.tab, DatabaseTab::Query);
    assert_eq!(opened.text, OPEN_RELATIONSHIP, "the id is not in the text");
    assert_eq!(
        opened.params,
        [("id".to_owned(), ParamKind::Integer, knows.id.to_string())]
    );
    assert!(opened.params_open, "the Params panel shows the id");
    assert_eq!(opened.found.len(), 1);
    assert!(matches!(&opened.found[0][0], Value::Relationship(r) if r.id == knows.id));

    select(&shell, id, Some(Selected::Label("Person".into())), cx);
    shell.update(cx, |s, cx| s.inspector_open_in_query(cx));
    cx.run_until_parked();
    let text = shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().editor.read(cx).text().to_owned()
    });
    assert_eq!(text, OPEN_RELATIONSHIP);
}

// ---- several selected on the Explore graph (issue #409) --------------------

/// A box selection of three City nodes on the Explore Graph lens lists three
/// rows, each with the City chip and the caption from the Explore graph.
#[gpui::test]
fn many_rows_reads_the_explore_graph(cx: &mut TestAppContext) {
    use relatitor_core::settings::Lens;

    use super::many::many_rows;

    let Some((_dir, path)) = fixture_copy("lens") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Explore, cx));
    settle(&shell, cx, "the type profile", |s, _| {
        s.explore_profile_settled(id)
    });
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Graph, cx)));
    shell.update(cx, |s, cx| s.set_explore_label(id, "City", cx));
    settle(&shell, cx, "the City sample", |s, cx| {
        s.explore_lens_settled(id, cx)
    });
    let three: Vec<(String, String)> = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Explore))
            .map(|m| {
                m.nodes()
                    .iter()
                    .take(3)
                    .map(|n| (n.id.clone(), n.caption.clone()))
                    .collect()
            })
            .unwrap_or_default()
    });
    assert_eq!(three.len(), 3, "the Explore graph holds City nodes");
    // None of them is in the Query graph: only the Explore graph names them.
    assert!(shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        let query = db.graph(DatabaseTab::Query).unwrap();
        three.iter().all(|(n, _)| query.node(n).is_none())
    }));
    let ids: Vec<String> = three.iter().map(|(n, _)| n.clone()).collect();
    shell.update(cx, |s, cx| {
        s.handle_page_event(
            id,
            DatabaseTab::Explore,
            &FromPage::SelectionChanged {
                selection: Selection::of_nodes(ids),
                source: SelectionSource::Box,
            },
            cx,
        )
    });
    cx.run_until_parked();
    assert!(drawn("inspector-many-count".into(), cx));
    let (rows, slot) = shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        (
            many_rows(db, db.selected_elements()),
            chip_slot(db, &["City".to_owned()]),
        )
    });
    assert_eq!(rows.len(), 3);
    assert!(
        slot < LABEL_SLOTS,
        "City has a colour slot, not the neutral"
    );
    for (row, (node, caption)) in rows.iter().zip(&three) {
        assert_eq!(row.selected, Selected::Node(node.clone()));
        assert_eq!(row.label, Some(("City".to_owned(), slot)));
        assert_eq!(&row.text, caption);
        assert_ne!(row.text, format!("#{node}"));
    }
}

/// An element the tab's graph does not hold is looked up in the Query graph;
/// the tab's graph comes first; an element in neither shows its id. Before
/// the preferences load, the chip takes the slot from the graph that has the
/// label.
#[test]
fn many_rows_fall_back_to_the_query_graph() {
    use relatitor_core::graph::{DEFAULT_NODE_SIZE, GraphNode, GraphRelationship};
    use relatitor_core::shell::Workspace;

    use super::many::many_rows;

    fn node(id: &str, label: &str, caption: &str, slot: u32) -> GraphNode {
        GraphNode {
            id: id.into(),
            labels: vec![label.into()],
            caption: caption.into(),
            slot,
            size: DEFAULT_NODE_SIZE,
            pinned: None,
            amount: None,
        }
    }

    let mut workspace = Workspace::new();
    let id = workspace.begin_open(DatabaseRef::from_path(Path::new("nowhere.rl")));
    let db = workspace.get_mut(id).unwrap();
    db.set_tab(DatabaseTab::Explore);
    db.graph_mut(DatabaseTab::Query)
        .unwrap()
        .add(
            vec![
                node("1", "Person", "Ada", 3),
                node("2", "Person", "Grace", 3),
                node("5", "City", "Query caption", 6),
            ],
            vec![GraphRelationship {
                id: "9".into(),
                from: "1".into(),
                to: "2".into(),
                rel_type: "KNOWS".into(),
                caption: "KNOWS".into(),
                width: 1.,
            }],
        )
        .unwrap();
    db.graph_mut(DatabaseTab::Explore)
        .unwrap()
        .add(vec![node("5", "City", "Lisbon", 0)], vec![])
        .unwrap();
    let elements = SelectedElements::from_graph(&Selection {
        nodes: vec!["5".into(), "1".into(), "77".into()],
        relationships: vec!["9".into()],
    });
    let db = workspace.get(id).unwrap();
    let rows = many_rows(db, &elements);
    let shown: Vec<(Option<(String, u32)>, &str)> = rows
        .iter()
        .map(|r| (r.label.clone(), r.text.as_str()))
        .collect();
    assert_eq!(
        shown,
        vec![
            (Some(("City".into(), 0)), "Lisbon"),
            (Some(("Person".into(), 3)), "Ada"),
            (None, "#77"),
            (None, "KNOWS #9"),
        ]
    );
}

/// Opens a copy of `basic` and shows the Query tab, so neither the Overview
/// nor the Schema tab shows, with `selected` selected.
fn basic_on_query(
    shell: &Entity<Shell>,
    path: &Path,
    selected: Selected,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = open(shell, path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    select(shell, id, Some(selected), cx);
    id
}

/// The node and relationship ids selected on the Overview's schema graph of
/// `id`, once it is built.
fn schema_graph_selection(s: &Shell, id: DatabaseId) -> Option<(Vec<String>, Vec<String>)> {
    let graph = s.workspace().get(id)?.graph(DatabaseTab::Overview)?;
    let selection = graph.selection();
    Some((selection.nodes.clone(), selection.relationships.clone()))
}

/// The owners of the rows the Schema tab of `id` shows, and how many rows it
/// has in all, once it has listed them.
fn schema_owners(s: &Shell, id: DatabaseId) -> Option<(Vec<String>, usize)> {
    let tab = s.schema.get(id)?;
    let rows = tab.rows();
    let owners = tab
        .visible()
        .iter()
        .map(|&at| rows[at].owner.name().to_owned())
        .collect();
    Some((owners, rows.len()))
}

/// Issue #252: Show on schema graph shows the Overview, the label still
/// selected, and the schema graph selects the label's node once built.
#[gpui::test]
fn a_selected_label_shows_on_the_schema_graph(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = basic_on_query(&shell, &path, Selected::Label("Person".into()), cx);
    click("inspector-show-schema-graph".into(), cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Overview
    );
    settle(&shell, cx, "the schema graph selects Person", |s, _| {
        schema_graph_selection(s, id).is_some_and(|(nodes, _)| nodes == ["label:Person"])
    });
    let selected = shell.read_with(cx, |s, _| {
        s.workspace().get(id).unwrap().selected_elements().clone()
    });
    assert_eq!(
        selected.first(),
        Some(&Selected::Label("Person".into())),
        "the selection is still the label"
    );
    assert!(!selected.is_many());
}

/// A relationship type shows too: the schema graph selects its arrows.
#[gpui::test]
fn a_selected_type_shows_on_the_schema_graph(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = basic_on_query(
        &shell,
        &path,
        Selected::RelationshipType("WORKS_AT".into()),
        cx,
    );
    click("inspector-show-schema-graph".into(), cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Overview
    );
    settle(&shell, cx, "the schema graph selects WORKS_AT", |s, _| {
        schema_graph_selection(s, id).is_some_and(|(nodes, rels)| {
            nodes.is_empty()
                && !rels.is_empty()
                && rels.iter().all(|r| r.starts_with("type:WORKS_AT:"))
        })
    });
}

/// Open in Schema shows the Schema tab, which had never been opened, with
/// only `name`'s properties once the catalog has loaded: the filter set
/// before the catalog is in survives its first load.
fn opens_in_the_schema_tab(selected: Selected, name: &str, cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = basic_on_query(&shell, &path, selected, cx);
    assert!(
        shell.read_with(cx, |s, _| s.schema.get(id).is_none()),
        "the Schema tab has not been opened"
    );
    click("inspector-open-schema".into(), cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Schema
    );
    settle(&shell, cx, "the Schema tab lists its rows", |s, _| {
        s.schema_rows_listed(id)
    });
    let (owners, total) = shell
        .read_with(cx, |s, _| schema_owners(s, id))
        .expect("a Schema tab");
    assert!(!owners.is_empty(), "{name} has properties");
    assert!(owners.iter().all(|o| o == name), "{owners:?}");
    assert!(owners.len() < total, "the other owners are filtered out");
}

#[gpui::test]
fn a_selected_label_opens_in_the_schema_tab(cx: &mut TestAppContext) {
    opens_in_the_schema_tab(Selected::Label("Person".into()), "Person", cx);
}

#[gpui::test]
fn a_selected_type_opens_in_the_schema_tab(cx: &mut TestAppContext) {
    opens_in_the_schema_tab(
        Selected::RelationshipType("WORKS_AT".into()),
        "WORKS_AT",
        cx,
    );
}

/// The two actions from the shell's root, as the palette sends them, and
/// nothing when a node is selected.
#[gpui::test]
fn the_schema_link_actions_work_from_the_shell_root(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("basic") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = basic_on_query(&shell, &path, Selected::Label("Person".into()), cx);
    let focus_root = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let handle = shell.read(cx).focus_handle.clone();
            window.focus(&handle, cx);
        });
    };
    let tab = |cx: &mut VisualTestContext| shell.read_with(cx, |s, _| s.route().tab());

    focus_root(cx);
    cx.dispatch_action(super::ShowOnSchemaGraph);
    cx.run_until_parked();
    assert_eq!(tab(cx), DatabaseTab::Overview);
    settle(&shell, cx, "the schema graph selects Person", |s, _| {
        schema_graph_selection(s, id).is_some_and(|(nodes, _)| nodes == ["label:Person"])
    });

    focus_root(cx);
    cx.dispatch_action(super::OpenInSchema);
    cx.run_until_parked();
    assert_eq!(tab(cx), DatabaseTab::Schema);
    settle(&shell, cx, "the Schema tab lists its rows", |s, _| {
        s.schema_rows_listed(id)
    });
    let (owners, _) = shell
        .read_with(cx, |s, _| schema_owners(s, id))
        .expect("a Schema tab");
    assert!(!owners.is_empty() && owners.iter().all(|o| o == "Person"));

    // A node selected: neither action does anything.
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    let person = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels.iter().any(|l| l == "Person"))
        .expect("a Person");
    select(&shell, id, Some(Selected::Node(person.id.to_string())), cx);
    focus_root(cx);
    cx.dispatch_action(super::ShowOnSchemaGraph);
    cx.run_until_parked();
    assert_eq!(tab(cx), DatabaseTab::Query);
    cx.dispatch_action(super::OpenInSchema);
    cx.run_until_parked();
    assert_eq!(tab(cx), DatabaseTab::Query);
}

#[test]
fn the_inspector_registers_its_schema_link_actions() {
    let registry = registry();
    for id in ["inspector.show_on_schema_graph", "inspector.open_in_schema"] {
        let entry = registry
            .get(id)
            .unwrap_or_else(|| panic!("{id} is registered"));
        assert!(entry.shortcuts.is_empty());
    }
}
