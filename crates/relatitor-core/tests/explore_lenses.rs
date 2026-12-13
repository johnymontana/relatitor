//! Issue #337: the Graph and Table lenses' reads on the `lens` fixture, as a
//! snapshot with safe mode on. Skips with a message when the fixture has not
//! been built (`scripts/build-fixtures.sh`), unless
//! `RELATITOR_REQUIRE_FIXTURES=1`.
//!
//! From `fixtures/src/lens.cypher`: 2,000 `Member` nodes joined by 4,000
//! `LINKS`, and 12 `City` nodes joined by 14 `ROAD`.

mod support;

use std::collections::BTreeSet;

use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::filter::Filter;
use relatitor_core::explore::graph::{
    GRAPH_REL_LIMIT, GRAPH_SAMPLE, TABLE_PAGE, cap_words, graph_query, page_words, sample_graph,
    table_page, table_query,
};
use relatitor_core::result::{ResultSet, Value};
use relatitor_core::session::{Location, RunOptions, Session};

fn open() -> Option<Session> {
    let path = support::fixture("lens")?;
    let session =
        Session::open_snapshot(&RelateEngine, &Location::path(&path)).expect("open the fixture");
    assert!(session.safe_mode(), "the snapshot opens with safe mode on");
    Some(session)
}

fn ids(rows: &ResultSet) -> Vec<i64> {
    rows.rows
        .iter()
        .flatten()
        .filter_map(|v| match v {
            Value::Node(n) => Some(n.id),
            _ => None,
        })
        .collect()
}

#[test]
fn the_member_sample_is_capped_and_says_so() {
    let Some(session) = open() else { return };
    let options = RunOptions::background(session.safe_mode());
    let sample = sample_graph(
        &session,
        graph_query(&Filter::label("Member")).unwrap(),
        options,
    )
    .wait()
    .expect("the sample reads in safe mode");
    assert_eq!(sample.shown(), GRAPH_SAMPLE);
    assert_eq!(sample.total, Some(2_000));
    assert_eq!(
        cap_words(sample.shown(), sample.total).as_deref(),
        Some("1,000 of 2,000")
    );
    let held: BTreeSet<i64> = ids(&sample.nodes).into_iter().collect();
    let graph = sample.relationships.graph();
    assert!(!graph.relationships.is_empty());
    assert!(graph.relationships.len() <= GRAPH_REL_LIMIT);
    for rel in &graph.relationships {
        assert!(held.contains(&rel.start) && held.contains(&rel.end));
    }
}

#[test]
fn the_cities_fit_in_one_sample_with_their_roads() {
    let Some(session) = open() else { return };
    let sample = sample_graph(
        &session,
        graph_query(&Filter::label("City")).unwrap(),
        RunOptions::background(session.safe_mode()),
    )
    .wait()
    .unwrap();
    assert_eq!(sample.shown(), 12);
    assert_eq!(sample.total, Some(12));
    assert_eq!(cap_words(sample.shown(), sample.total), None);
    assert_eq!(sample.relationships.rows.len(), 14);
}

#[test]
fn member_pages_cover_every_member_once() {
    let Some(session) = open() else { return };
    let options = RunOptions::background(session.safe_mode());
    let filter = Filter::label("Member");
    let first = table_page(&session, table_query(&filter, 0).unwrap(), options)
        .wait()
        .unwrap();
    let second = table_page(&session, table_query(&filter, TABLE_PAGE).unwrap(), options)
        .wait()
        .unwrap();
    assert_eq!(first.total, Some(2_000));
    assert_eq!(
        page_words(0, first.rows.rows.len(), first.total),
        "1–1,000 of 2,000"
    );
    assert_eq!(
        page_words(TABLE_PAGE, second.rows.rows.len(), second.total),
        "1,001–2,000 of 2,000"
    );
    let all: BTreeSet<i64> = ids(&first.rows)
        .into_iter()
        .chain(ids(&second.rows))
        .collect();
    assert_eq!(all.len(), 2_000);
}
