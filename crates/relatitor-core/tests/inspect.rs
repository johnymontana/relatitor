//! The inspector's reads through an open session (issue #31): a node with 500
//! relationships is read in bounded pages, a self-loop counts once, a
//! relationship comes with its ends, and every statement runs under safe mode.
//! The store is built in a temporary folder with the embedded engine, so this
//! runs on every platform in CI. The type details read the `basic` fixture.

mod support;

use std::path::Path;

use relate::Database;
use relatitor_core::catalog::{Catalog, ConstraintKind, Count, IndexKind};
use relatitor_core::engine::RelateEngine;
use relatitor_core::inspect::{
    self, MAX_NEIGHBOUR_GROUPS, NEIGHBOUR_GROUPS, NEIGHBOUR_PAGE, NEIGHBOURS, NODE_BY_ID,
    NeighbourGroup, OPEN_GROUPS, RELATIONSHIP_BY_ID,
};
use relatitor_core::result::Value;
use relatitor_core::session::{Location, OpenConfig, Params, RunOptions, Session, SessionKind};
use relatitor_core::shell::Selected;

const LINKS: usize = 500;

fn utf8(path: &Path) -> &str {
    path.to_str().expect("temporary path is UTF-8")
}

/// A hub node with `LINKS` outgoing `:LINKS` relationships to leaves, one
/// incoming `:OWNS`, and one `:SELF` loop.
fn build_hub(path: &Path) {
    let db = Database::open(utf8(path)).expect("create the store");
    let mut conn = db.connect().expect("connect");
    for statement in [
        "CREATE (:Hub {name: 'hub'})".to_owned(),
        format!(
            "MATCH (h:Hub) UNWIND range(1, {LINKS}) AS i \
             CREATE (h)-[:LINKS {{i: i}}]->(:Leaf {{name: 'leaf ' + toString(i), i: i}})"
        ),
        "MATCH (h:Hub) CREATE (:Owner {name: 'owner'})-[:OWNS]->(h)".to_owned(),
        "MATCH (h:Hub) CREATE (h)-[:SELF]->(h)".to_owned(),
    ] {
        conn.query(&statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
}

/// A read-only session on a fresh hub store, with safe mode on as the app's
/// default guardrails have it.
fn hub_session() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("hub");
    build_hub(&path);
    let session = Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Snapshot).with_safe_mode(true),
    )
    .expect("open the hub store");
    assert!(session.safe_mode());
    (dir, session)
}

fn safe() -> RunOptions {
    RunOptions {
        safe_mode: Some(true),
        ..RunOptions::default()
    }
}

fn hub_id(session: &Session) -> i64 {
    let rows = session
        .run(
            "MATCH (h:Hub) RETURN id(h) AS id LIMIT 1",
            Params::new(),
            safe(),
        )
        .wait()
        .expect("find the hub");
    match rows.rows[0][0] {
        Value::Integer(id) => id,
        ref other => panic!("not an id: {other:?}"),
    }
}

#[test]
fn a_node_with_500_relationships_reads_in_bounded_pages() {
    let (_dir, session) = hub_session();
    let id = hub_id(&session);
    let details = inspect::load_node(&session, id, safe())
        .wait()
        .expect("load the hub")
        .expect("the hub exists");
    assert_eq!(details.node.labels, ["Hub"]);
    let groups: Vec<(&str, bool, u64)> = details
        .groups
        .iter()
        .map(|g| (g.rel_type.as_str(), g.outgoing, g.count))
        .collect();
    // By type; the self-loop once, as outgoing.
    assert_eq!(
        groups,
        [
            ("LINKS", true, LINKS as u64),
            ("OWNS", false, 1),
            ("SELF", true, 1)
        ]
    );
    assert_eq!(details.first_pages.len(), groups.len().min(OPEN_GROUPS));
    // The first page holds exactly one page, read with a LIMIT.
    let first = &details.first_pages[0];
    assert_eq!(first.len(), NEIGHBOUR_PAGE);
    assert!(first.iter().all(|n| n.relationship.rel_type == "LINKS"));
    assert!(first.iter().all(|n| n.relationship.start == id));
    assert!(first.iter().all(|n| n.node.labels == ["Leaf"]));
    // The incoming group's neighbour is the owner.
    assert_eq!(details.first_pages[1][0].node.labels, ["Owner"]);
    assert_eq!(details.first_pages[1][0].relationship.end, id);
    // The self-loop appears once, with the hub at its other end.
    let loops = &details.first_pages[2];
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].node.id, id);

    // Paging through: each page is at most a page, in id order, no repeats.
    let links = &details.groups[0];
    let mut seen = std::collections::BTreeSet::new();
    let mut skip = 0;
    let mut pages = 0;
    loop {
        let page = inspect::load_neighbours(&session, id, links, skip, safe())
            .wait()
            .expect("a page");
        assert!(page.len() <= NEIGHBOUR_PAGE);
        if page.is_empty() {
            break;
        }
        let ids: Vec<i64> = page.iter().map(|n| n.relationship.id).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "in id order");
        for rel in ids {
            assert!(seen.insert(rel), "relationship {rel} read twice");
        }
        skip += page.len();
        pages += 1;
    }
    assert_eq!(seen.len(), LINKS);
    assert_eq!(pages, LINKS.div_ceil(NEIGHBOUR_PAGE));
    assert_eq!(
        first.iter().map(|n| n.relationship.id).collect::<Vec<_>>(),
        seen.iter()
            .take(NEIGHBOUR_PAGE)
            .copied()
            .collect::<Vec<_>>()
    );

    // A group of a direction the node does not have is empty.
    let none = NeighbourGroup {
        rel_type: "LINKS".into(),
        outgoing: false,
        count: 0,
    };
    assert!(
        inspect::load_neighbours(&session, id, &none, 0, safe())
            .wait()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn reading_loaded_rows_again_gives_the_same_rows_in_one_read() {
    // Issue #271: a list that has read a page and a half reads the same rows
    // again, in one read, in the order paging gives.
    let (_dir, session) = hub_session();
    let id = hub_id(&session);
    let details = inspect::load_node(&session, id, safe())
        .wait()
        .unwrap()
        .unwrap();
    let links = &details.groups[0];
    let ids = |rows: &[inspect::Neighbour]| -> Vec<i64> {
        rows.iter().map(|n| n.relationship.id).collect()
    };
    let mut paged = inspect::load_neighbours(&session, id, links, 0, safe())
        .wait()
        .unwrap();
    let second = inspect::load_neighbours(&session, id, links, NEIGHBOUR_PAGE, safe())
        .wait()
        .unwrap();
    paged.extend(second.into_iter().take(25));
    assert_eq!(paged.len(), 75);
    let again = inspect::reload_neighbours(&session, id, links, 75, safe())
        .wait()
        .expect("read the rows again");
    assert_eq!(ids(&again), ids(&paged));
    // More than the group has gives what it has; none still reads one.
    let all = inspect::reload_neighbours(&session, id, links, LINKS + 10, safe())
        .wait()
        .unwrap();
    assert_eq!(all.len(), LINKS);
    let one = inspect::reload_neighbours(&session, id, links, 0, safe())
        .wait()
        .unwrap();
    assert_eq!(ids(&one), ids(&paged[..1]));
}

#[test]
fn a_relationship_comes_with_its_ends() {
    let (_dir, session) = hub_session();
    let id = hub_id(&session);
    let details = inspect::load_node(&session, id, safe())
        .wait()
        .unwrap()
        .unwrap();
    let owns = &details.first_pages[1][0];
    let rel = inspect::load_relationship(&session, owns.relationship.id, safe())
        .wait()
        .expect("load the relationship")
        .expect("it exists");
    assert_eq!(rel.relationship.rel_type, "OWNS");
    assert_eq!(rel.start.labels, ["Owner"]);
    assert_eq!(rel.end.id, id);

    // Ids the store does not have are not found, without an error.
    assert_eq!(
        inspect::load_relationship(&session, i64::MAX, safe())
            .wait()
            .unwrap(),
        None
    );
    assert_eq!(
        inspect::load_node(&session, i64::MAX, safe())
            .wait()
            .unwrap(),
        None
    );
}

#[test]
fn every_statement_runs_under_safe_mode() {
    let (_dir, session) = hub_session();
    let id = hub_id(&session);
    let with = |pairs: &[(&str, Value)]| -> Params {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    };
    for (statement, params) in [
        (NODE_BY_ID, with(&[("id", Value::Integer(id))])),
        (RELATIONSHIP_BY_ID, with(&[("id", Value::Integer(0))])),
        (
            NEIGHBOUR_GROUPS,
            with(&[
                ("id", Value::Integer(id)),
                ("groups", Value::Integer(MAX_NEIGHBOUR_GROUPS as i64)),
            ]),
        ),
        (
            NEIGHBOURS,
            with(&[
                ("id", Value::Integer(id)),
                ("type", Value::String("LINKS".into())),
                ("outgoing", Value::Boolean(true)),
                ("skip", Value::Integer(0)),
                ("limit", Value::Integer(NEIGHBOUR_PAGE as i64)),
            ]),
        ),
    ] {
        session
            .run(statement, params, safe())
            .wait()
            .unwrap_or_else(|err| panic!("safe mode refused `{statement}`: {err}"));
    }
}

/// Copy Cypher's text runs as pasted (issue #277): with no parameters, under
/// safe mode, and finds the element it was copied from. The app never runs
/// this text; the test stands in for a person pasting it.
#[test]
fn copied_cypher_runs_as_pasted_under_safe_mode() {
    let (_dir, session) = hub_session();
    let id = hub_id(&session);
    let details = inspect::load_node(&session, id, safe())
        .wait()
        .unwrap()
        .unwrap();
    let owns = details.first_pages[1][0].relationship.id;

    let node = inspect::cypher_to_copy(&Selected::Node(id.to_string().into())).unwrap();
    let rows = session
        .run(&node, Params::new(), safe())
        .wait()
        .unwrap_or_else(|err| panic!("safe mode refused `{node}`: {err}"));
    assert_eq!(rows.rows.len(), 1, "{node}");
    match &rows.rows[0][0] {
        Value::Node(found) => assert_eq!(found.id, id),
        other => panic!("not a node: {other:?}"),
    }

    let rel = inspect::cypher_to_copy(&Selected::Relationship(owns.to_string().into())).unwrap();
    let rows = session
        .run(&rel, Params::new(), safe())
        .wait()
        .unwrap_or_else(|err| panic!("safe mode refused `{rel}`: {err}"));
    assert_eq!(rows.rows.len(), 1, "{rel}");
    match &rows.rows[0][0] {
        Value::Relationship(found) => assert_eq!(found.id, owns),
        other => panic!("not a relationship: {other:?}"),
    }
}

#[test]
fn type_details_read_the_basic_catalog() {
    let Some(store) = support::fixture("basic") else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(store)).unwrap();
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap();

    let person = inspect::type_details(&catalog, &Selected::Label("Person".into())).unwrap();
    assert_eq!(person.count, Count::Known(30));
    assert!(!person.properties.is_empty());
    assert!(person.properties.iter().all(|p| !p.types.is_empty()));
    let id = person.properties.iter().find(|p| p.name == "id").unwrap();
    assert!(id.types.iter().any(|t| t.starts_with("INTEGER")));
    assert!(
        person
            .constraints
            .iter()
            .any(|c| c.name == "person_id_unique" && c.kind == ConstraintKind::Unique)
    );

    let company = inspect::type_details(&catalog, &Selected::Label("Company".into())).unwrap();
    assert_eq!(company.count, Count::Known(10));
    assert!(
        company
            .indexes
            .iter()
            .any(|i| i.name == "company_name" && i.kind == IndexKind::Range)
    );

    let knows =
        inspect::type_details(&catalog, &Selected::RelationshipType("KNOWS".into())).unwrap();
    assert_eq!(knows.count, Count::Known(60));
    assert!(knows.properties.iter().any(|p| p.name == "weight"));
}
