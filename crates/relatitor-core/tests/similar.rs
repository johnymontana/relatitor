//! Find similar on the fixtures (issue #52): the `vectors` fixture's nearest
//! neighbours against a brute-force cosine, the all-zero and sparse items,
//! the statement under safe mode, the indexes offered, and a search that is
//! stopped.

mod support;

use std::path::Path;

use relatitor_core::catalog::Catalog;
use relatitor_core::engine::RelateEngine;
use relatitor_core::inspect::similar::{
    DEFAULT_NEIGHBOURS, FIND_SIMILAR, SimilarHit, VectorIndexChoice, VectorWarning, find_similar,
    similar_request, vector_indexes_for, vector_warning,
};
use relatitor_core::result::{QueryKind, Value};
use relatitor_core::session::{
    Location, Namespace, Params, RunOptions, Session, SessionError, SessionKind,
};
use support::{fixture, fixture_rl};

fn open(store: &Path) -> Session {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {}: {err}", store.display()));
    assert_eq!(session.kind(), SessionKind::Snapshot);
    assert!(session.safe_mode(), "the app's sessions open in safe mode");
    session
}

fn catalog(session: &Session) -> Catalog {
    Catalog::load(session, RunOptions::default())
        .wait()
        .expect("the catalog loads")
}

fn item_index(session: &Session) -> VectorIndexChoice {
    let found = vector_indexes_for(&catalog(session), &["Item".to_owned()]);
    assert_eq!(found.len(), 1, "one vector index on Item: {found:?}");
    found.into_iter().next().unwrap()
}

/// Every item's id (the element id) and its stored vector.
fn embeddings(session: &Session) -> Vec<(i64, Vec<f64>)> {
    let rows = session
        .run(
            "MATCH (i:Item) RETURN id(i) AS id, i.embedding AS v ORDER BY id LIMIT 100",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .expect("the embeddings read")
        .rows;
    rows.into_iter()
        .map(|row| match (&row[0], &row[1]) {
            (Value::Integer(id), Value::Vector(v)) => (*id, v.to_f64()),
            other => panic!("not an id and a vector: {other:?}"),
        })
        .collect()
}

/// The element id of the item whose `id` property is `n`.
fn item(session: &Session, n: i64) -> i64 {
    let rows = session
        .run(
            "MATCH (i:Item) WHERE i.id = $n RETURN id(i) LIMIT 1",
            Params::from([("n".to_owned(), Value::Integer(n))]),
            RunOptions::default(),
        )
        .wait()
        .expect("the item reads")
        .rows;
    match rows.first().and_then(|row| row.first()) {
        Some(Value::Integer(id)) => *id,
        other => panic!("no item {n}: {other:?}"),
    }
}

/// Cosine similarity on Relate's rebounded scale, or None when a vector has
/// no direction.
fn rebounded(a: &[f64], b: &[f64]) -> Option<f64> {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f64>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f64>().sqrt();
    (na > 0. && nb > 0.).then(|| ((dot / (na * nb)).clamp(-1., 1.) + 1.) / 2.)
}

fn search(
    session: &Session,
    node: i64,
    choice: &VectorIndexChoice,
    count: usize,
) -> Vec<SimilarHit> {
    find_similar(
        session,
        &similar_request(node, choice, count),
        RunOptions::default(),
    )
    .wait()
    .expect("the search runs")
}

#[test]
fn item_0s_neighbours_come_in_brute_force_cosine_order() {
    for store in [fixture("vectors"), fixture_rl("vectors")] {
        let Some(store) = store else {
            return;
        };
        let session = open(&store);
        let choice = item_index(&session);
        assert_eq!(choice.index, "item_embedding");
        assert_eq!(choice.property, "embedding");
        let all = embeddings(&session);
        let source = item(&session, 0);
        let mine = &all.iter().find(|(id, _)| *id == source).unwrap().1;
        let mut expected: Vec<(i64, f64)> = all
            .iter()
            .filter(|(id, _)| *id != source)
            .filter_map(|(id, v)| rebounded(mine, v).map(|s| (*id, s)))
            .collect();
        expected.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));

        let hits = search(&session, source, &choice, DEFAULT_NEIGHBOURS);
        assert_eq!(hits.len(), DEFAULT_NEIGHBOURS);
        assert!(hits.iter().all(|hit| hit.node.id != source), "not itself");
        for (at, (hit, (id, score))) in hits.iter().zip(&expected).enumerate() {
            assert!(
                (hit.score - score).abs() < 1e-6,
                "hit {at}: score {} against {score}",
                hit.score
            );
            // Two items with the same score may come in either order.
            let tied = expected
                .iter()
                .filter(|(_, s)| (s - score).abs() < 1e-6)
                .count()
                > 1;
            if !tied {
                assert_eq!(hit.node.id, *id, "hit {at}");
            }
        }
        // Every item but itself and the all-zero one, at most.
        let every = search(&session, source, &choice, 100);
        assert_eq!(every.len(), expected.len());
    }
}

#[test]
fn the_all_zero_item_warns_and_finds_nothing_and_the_sparse_one_warns() {
    let Some(store) = fixture("vectors") else {
        return;
    };
    let session = open(&store);
    let choice = item_index(&session);
    let all = embeddings(&session);
    let zero = item(&session, 19);
    let sparse = item(&session, 18);
    let value = |id: i64| {
        let v = &all.iter().find(|(n, _)| *n == id).unwrap().1;
        Value::List(v.iter().map(|x| Value::Float(*x)).collect())
    };
    assert_eq!(
        vector_warning(Some(&value(zero))),
        Some(VectorWarning::AllZero)
    );
    assert_eq!(
        vector_warning(Some(&value(sparse))),
        Some(VectorWarning::Sparse)
    );
    // Relate 1.6.0 returns no hits for a vector with no direction, and no
    // error: the warning is what tells the person.
    let hits = search(&session, zero, &choice, DEFAULT_NEIGHBOURS);
    assert!(hits.is_empty(), "no hits for the zero vector: {hits:?}");
    // The sparse item still has neighbours.
    assert_eq!(
        search(&session, sparse, &choice, DEFAULT_NEIGHBOURS).len(),
        DEFAULT_NEIGHBOURS
    );
}

#[test]
fn the_statement_is_a_read_that_passes_safe_mode_with_no_value_written_in() {
    let Some(store) = fixture("vectors") else {
        return;
    };
    let session = open(&store);
    let choice = item_index(&session);
    let request = similar_request(item(&session, 0), &choice, 5);
    for value in request.params.values() {
        if let Value::String(text) = value {
            assert!(!FIND_SIMILAR.contains(text.as_str()), "{text} written in");
        }
    }
    let explained = session
        .explain(request.statement, request.params.clone())
        .wait()
        .expect("the search explains");
    assert_eq!(explained.query_kind, QueryKind::Read);
    // Safe mode on, as the app's session has it.
    let options = RunOptions::background();
    let rows = session
        .run(request.statement, request.params.clone(), options)
        .wait()
        .expect("the search runs under safe mode")
        .rows;
    assert_eq!(rows.len(), 5);
}

#[test]
fn the_findings_fixture_offers_its_sensor_index() {
    let Some(store) = fixture("findings") else {
        return;
    };
    let session = open(&store);
    let catalog = catalog(&session);
    let found = vector_indexes_for(&catalog, &["Sensor".to_owned()]);
    let names: Vec<&str> = found.iter().map(|c| c.index.as_str()).collect();
    assert_eq!(names, ["sensor_embedding"]);
    assert_eq!(found[0].property, "embedding");
    assert!(vector_indexes_for(&catalog, &["Reading".to_owned()]).is_empty());
}

#[test]
fn a_stopped_search_ends_cancelled() {
    let Some(store) = fixture("vectors") else {
        return;
    };
    let session = open(&store);
    let choice = item_index(&session);
    let source = item(&session, 0);
    // A statement that runs until it is stopped, queued first, so the search
    // waits behind it. No timeout: a local literal, not `unguarded()`.
    let endless = session.run(
        "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n",
        Params::new(),
        RunOptions {
            timeout: None,
            row_limit: None,
            safe_mode: Some(true),
            namespace: Namespace::Data,
        },
    );
    let pending = find_similar(
        &session,
        &similar_request(source, &choice, DEFAULT_NEIGHBOURS),
        RunOptions::default(),
    );
    pending.cancel();
    endless.cancel_token().cancel();
    assert_eq!(pending.wait(), Err(SessionError::Cancelled));
    let _ = endless.wait();
}
