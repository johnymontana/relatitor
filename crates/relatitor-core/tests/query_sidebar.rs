//! The Query sidebar's samples run through a read-only session with safe mode
//! on, as the app's default guardrails have it (issue #34). Each brings back
//! at most `SAMPLE_LIMIT` rows, all of the label or type asked for, also when
//! the name has a space, a backtick or is a keyword. The store is built in a
//! temporary folder with the embedded engine, so this runs on every platform
//! in CI with no fixture.

use std::path::Path;

use relate::Database;
use relatitor_core::engine::RelateEngine;
use relatitor_core::query::sample::{SAMPLE_LIMIT, label_sample, relationship_type_sample};
use relatitor_core::query::{QueryOutput, QueryRequest, RunKind, check, start};
use relatitor_core::result::Value;
use relatitor_core::session::{Location, OpenConfig, Params, RunOptions, Session, SessionKind};

/// More nodes of `Person` than a sample asks for.
const PEOPLE: usize = 40;

fn build(path: &Path) {
    let db = Database::open(path.to_str().expect("UTF-8 path")).expect("create the store");
    let mut conn = db.connect().expect("connect");
    for statement in [
        format!("UNWIND range(1, {PEOPLE}) AS i CREATE (:Person {{i: i}})"),
        "CREATE (:`My Label` {name: 'spaced'}), (:`My Label` {name: 'again'})".to_owned(),
        "CREATE (:`Match` {name: 'keyword'})".to_owned(),
        "MATCH (a:Person), (b:Person) WHERE a.i < b.i AND b.i <= a.i + 1 \
         CREATE (a)-[:KNOWS]->(b)"
            .to_owned(),
        "MATCH (a:`My Label`), (b:Person {i: 1}) CREATE (a)-[:`Tick``s`]->(b)".to_owned(),
    ] {
        conn.query(&statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
}

fn safe_session() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("sidebar");
    build(&path);
    let session = Session::open(
        &RelateEngine,
        &Location::path(&path),
        OpenConfig::new(SessionKind::Snapshot).with_safe_mode(true),
    )
    .expect("open the store");
    assert!(session.safe_mode());
    (dir, session)
}

/// Runs `statement` as the Query tab does, with safe mode on.
fn rows(session: &Session, statement: String) -> Vec<Vec<Value>> {
    let request = QueryRequest {
        statement,
        params: Params::new(),
        kind: RunKind::Run,
        ranked_origin: None,
        options: RunOptions {
            safe_mode: Some(true),
            ..RunOptions::default()
        },
    };
    check(&request).expect("a sample needs no parameter");
    match start(session, &request).wait() {
        Ok(QueryOutput::Rows(set)) => set.rows,
        Ok(other) => panic!("rows, not {other:?}"),
        Err(err) => panic!("{}: {err}", request.statement),
    }
}

fn labels_of(rows: &[Vec<Value>]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|row| match row.first() {
            Some(Value::Node(node)) => node.labels.clone(),
            other => panic!("a node, not {other:?}"),
        })
        .collect()
}

#[test]
fn a_label_sample_is_bounded_and_of_that_label() {
    let (_dir, session) = safe_session();
    let people = rows(&session, label_sample("Person"));
    assert_eq!(people.len(), SAMPLE_LIMIT, "{PEOPLE} people, bounded");
    assert!(labels_of(&people).iter().all(|l| l == &["Person"]));

    let spaced = rows(&session, label_sample("My Label"));
    assert_eq!(spaced.len(), 2);
    assert!(labels_of(&spaced).iter().all(|l| l == &["My Label"]));

    let keyword = rows(&session, label_sample("Match"));
    assert_eq!(keyword.len(), 1);
    assert_eq!(labels_of(&keyword), [["Match"]]);

    assert!(rows(&session, label_sample("Nobody")).is_empty());
}

#[test]
fn a_type_sample_is_bounded_and_of_that_type_with_its_ends() {
    let (_dir, session) = safe_session();
    for (rel_type, want) in [("KNOWS", SAMPLE_LIMIT), ("Tick`s", 2)] {
        let found = rows(&session, relationship_type_sample(rel_type));
        assert_eq!(found.len(), want, "{rel_type}");
        for row in &found {
            assert_eq!(row.len(), 3, "a, r and b");
            let (Value::Node(a), Value::Relationship(r), Value::Node(b)) =
                (&row[0], &row[1], &row[2])
            else {
                panic!("node, relationship, node: {row:?}");
            };
            assert_eq!(r.rel_type, rel_type);
            assert_eq!((r.start, r.end), (a.id, b.id));
        }
    }
}
