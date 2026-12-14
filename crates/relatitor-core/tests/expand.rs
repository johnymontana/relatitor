//! Expanding a node through an open session (issue #33): the read stops at
//! its cap, follows a type, a direction or both, counts a self-loop once,
//! runs under safe mode and writes nothing. The store is built in a
//! temporary folder with the embedded engine, so this runs on every platform
//! in CI.

use std::path::Path;

use relate::Database;
use relatitor_core::engine::RelateEngine;
use relatitor_core::graph::explore::{Direction, EXPAND_LIMIT};
use relatitor_core::inspect::expand::{ExpandRequest, load_expansion};
use relatitor_core::result::Value;
use relatitor_core::session::{Location, OpenConfig, Params, RunOptions, Session, SessionKind};

/// Outgoing `:LINKS` and incoming `:OWNS` relationships of the hub.
const OUT: usize = 90;
const IN: usize = 60;

fn utf8(path: &Path) -> &str {
    path.to_str().expect("temporary path is UTF-8")
}

/// A hub with `OUT` outgoing `:LINKS` to leaves, `IN` incoming `:OWNS` from
/// owners, and one `:SELF` loop: 151 relationships, of three types.
fn build_hub(path: &Path) {
    let db = Database::open(utf8(path)).expect("create the store");
    let mut conn = db.connect().expect("connect");
    for statement in [
        "CREATE (:Hub {name: 'hub'})".to_owned(),
        format!(
            "MATCH (h:Hub) UNWIND range(1, {OUT}) AS i \
             CREATE (h)-[:LINKS]->(:Leaf {{name: 'leaf ' + toString(i)}})"
        ),
        format!(
            "MATCH (h:Hub) UNWIND range(1, {IN}) AS i \
             CREATE (:Owner {{name: 'owner ' + toString(i)}})-[:OWNS]->(h)"
        ),
        "MATCH (h:Hub) CREATE (h)-[:SELF]->(h)".to_owned(),
    ] {
        conn.query(&statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
}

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

fn count(session: &Session, statement: &str) -> i64 {
    let rows = session
        .run(statement, Params::new(), safe())
        .wait()
        .unwrap_or_else(|err| panic!("{statement}: {err}"));
    match rows.rows[0][0] {
        Value::Integer(n) => n,
        ref other => panic!("not a number: {other:?}"),
    }
}

fn hub_id(session: &Session) -> i64 {
    count(session, "MATCH (h:Hub) RETURN id(h) AS id LIMIT 1")
}

fn expand(session: &Session, request: ExpandRequest) -> relatitor_core::inspect::expand::Expansion {
    load_expansion(session, request, safe())
        .wait()
        .expect("the expansion reads")
}

#[test]
fn an_expansion_stops_at_its_cap_in_id_order() {
    let (_dir, session) = hub_session();
    let id = hub_id(&session);
    let all = expand(&session, ExpandRequest::all(id));
    assert_eq!(all.node.as_ref().map(|n| n.id), Some(id));
    assert_eq!(
        all.neighbours.len(),
        EXPAND_LIMIT,
        "151 relationships, cap 100"
    );
    assert!(all.capped);
    let ids: Vec<i64> = all.neighbours.iter().map(|n| n.relationship.id).collect();
    assert!(
        ids.windows(2).all(|w| w[0] < w[1]),
        "in id order, no repeats"
    );
    // The node expanded comes first among the nodes to add.
    assert_eq!(all.nodes()[0].id, id);
    assert_eq!(all.relationships().len(), EXPAND_LIMIT);

    // A larger cap reads every relationship once, the self-loop too.
    let every = expand(
        &session,
        ExpandRequest {
            limit: 1_000,
            ..ExpandRequest::all(id)
        },
    );
    assert_eq!(every.neighbours.len(), OUT + IN + 1);
    assert!(!every.capped);
    let loops: Vec<_> = every
        .neighbours
        .iter()
        .filter(|n| n.relationship.rel_type == "SELF")
        .collect();
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].node.id, id);

    // Never more than the cap, whatever it is.
    for limit in [1, 7, 50] {
        let some = expand(
            &session,
            ExpandRequest {
                limit,
                ..ExpandRequest::all(id)
            },
        );
        assert_eq!(some.neighbours.len(), limit);
        assert!(some.capped);
    }
}

#[test]
fn an_expansion_follows_a_type_and_a_direction() {
    let (_dir, session) = hub_session();
    let id = hub_id(&session);
    let large = |request: ExpandRequest| ExpandRequest {
        limit: 1_000,
        ..request
    };

    let out = expand(
        &session,
        large(ExpandRequest {
            direction: Direction::Outgoing,
            ..ExpandRequest::all(id)
        }),
    );
    assert_eq!(out.neighbours.len(), OUT + 1, "LINKS and the self-loop");
    assert!(out.neighbours.iter().all(|n| n.relationship.start == id));

    let incoming = expand(
        &session,
        large(ExpandRequest {
            direction: Direction::Incoming,
            ..ExpandRequest::all(id)
        }),
    );
    assert_eq!(incoming.neighbours.len(), IN);
    assert!(
        incoming
            .neighbours
            .iter()
            .all(|n| n.relationship.end == id && n.relationship.start != id)
    );

    let owns = expand(
        &session,
        large(ExpandRequest {
            rel_type: Some("OWNS".into()),
            ..ExpandRequest::all(id)
        }),
    );
    assert_eq!(owns.neighbours.len(), IN);
    assert!(owns.neighbours.iter().all(|n| n.node.labels == ["Owner"]));

    // One group of the inspector, capped at the default limit.
    let links = expand(&session, ExpandRequest::group(id, "LINKS", true));
    assert_eq!(links.neighbours.len(), OUT);
    assert!(!links.capped);
    let none = expand(&session, ExpandRequest::group(id, "LINKS", false));
    assert!(none.neighbours.is_empty());
}

#[test]
fn an_expansion_of_a_missing_node_reads_nothing_and_nothing_is_written() {
    let (_dir, session) = hub_session();
    let before = count(&session, "MATCH (n) RETURN count(n) AS n LIMIT 1");
    let missing = expand(&session, ExpandRequest::all(987_654_321));
    assert!(missing.node.is_none());
    assert!(missing.neighbours.is_empty());
    assert!(!missing.capped);
    let id = hub_id(&session);
    expand(&session, ExpandRequest::all(id));
    assert_eq!(
        count(&session, "MATCH (n) RETURN count(n) AS n LIMIT 1"),
        before
    );
}
