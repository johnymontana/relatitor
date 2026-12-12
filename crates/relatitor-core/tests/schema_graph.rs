//! The schema graph (issue #19): the patterns Relate 1.6.0 gives for the
//! `basic` fixture under a default session (safe mode on), and the graph
//! model built from them with the loaded catalog.
//!
//! A store built here covers the same ground where the fixtures are not built,
//! so CI and a fresh checkout both run something.

mod support;

use std::path::Path;

use relate::Database;
use relatitor_core::catalog::{Catalog, SchemaPattern, load_schema_patterns};
use relatitor_core::engine::RelateEngine;
use relatitor_core::graph::schema_view::{schema_model, schema_node_id};
use relatitor_core::session::{Location, RunOptions, Session};

fn basic_patterns() -> Vec<SchemaPattern> {
    vec![
        SchemaPattern::new("Person", "KNOWS", "Person"),
        SchemaPattern::new("Person", "LIVES_IN", "City"),
        SchemaPattern::new("Person", "WORKS_AT", "Company"),
    ]
}

fn check_store(path: &Path) {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    assert!(session.safe_mode(), "the app's sessions run in safe mode");
    let patterns = load_schema_patterns(&session, RunOptions::default())
        .wait()
        .expect("db.schema.visualization() runs under safe mode");
    assert_eq!(patterns, basic_patterns());

    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap();
    let model = schema_model(&catalog, &patterns, None);
    assert_eq!(model.nodes().len(), 3);
    assert_eq!(model.relationships().len(), 3);
    let person = schema_node_id("Person");
    assert!(
        model
            .relationships()
            .iter()
            .any(|r| r.rel_type == "KNOWS" && r.from == person && r.to == person),
        "KNOWS is a loop on Person"
    );
    let size = |label: &str| model.node(&schema_node_id(label)).unwrap().size;
    assert!(size("Person") > size("Company"));
}

#[test]
fn the_basic_fixture_has_three_patterns() {
    for path in [support::fixture("basic"), support::fixture_rl("basic")]
        .into_iter()
        .flatten()
    {
        check_store(&path);
    }
}

#[test]
fn a_store_built_here_has_the_same_patterns() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    let db = Database::open(path.to_str().expect("UTF-8 path")).expect("create the store");
    let mut conn = db.connect().expect("connect");
    for statement in [
        "CREATE (a:Person {name: 'Ada'}), (b:Person {name: 'Grace'}), (b2:Person {name: 'Linus'}), \
         (:Company {name: 'Acme'}), (:Company {name: 'Initech'}), (:City {name: 'Paris'})",
        "MATCH (a:Person {name: 'Ada'}), (b:Person {name: 'Grace'}) CREATE (a)-[:KNOWS]->(b)",
        "MATCH (p:Person), (c:Company {name: 'Acme'}) CREATE (p)-[:WORKS_AT]->(c)",
        "MATCH (p:Person {name: 'Ada'}), (c:City) CREATE (p)-[:LIVES_IN]->(c)",
    ] {
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
    drop(db);
    check_store(&path);
}
