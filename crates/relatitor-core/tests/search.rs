//! Node search on the fixtures (issue #53): the `vectors` fixture's fulltext
//! index finds a known word; `basic`, with no fulltext index, falls back to a
//! `CONTAINS` scan and finds a known name; the `lens` fixture's large label is
//! bounded; typed punctuation never fails the index call; a cancelled search
//! stops. Every statement runs under the session's safe mode, as the app's
//! sessions open in it.

mod support;

use std::collections::HashMap;
use std::path::Path;

use relatitor_core::catalog::Catalog;
use relatitor_core::engine::RelateEngine;
use relatitor_core::search::{
    FALLBACK_HITS, HITS_PER_INDEX, SearchOutcome, SearchPlan, group_by_label, plan, search_nodes,
};
use relatitor_core::session::{Location, RunOptions, Session, SessionError};
use support::fixture;

fn open(store: &Path) -> Session {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {}: {err}", store.display()));
    assert!(session.safe_mode(), "the app's sessions open in safe mode");
    session
}

fn search(session: &Session, text: &str) -> Result<SearchOutcome, SessionError> {
    let catalog = Catalog::load(session, RunOptions::default())
        .wait()
        .expect("the catalog loads");
    let plan = plan(&catalog, None);
    search_nodes(
        session,
        plan,
        text.to_owned(),
        HashMap::new(),
        RunOptions::background(session.safe_mode()),
    )
    .wait()
}

#[test]
fn the_vectors_fulltext_index_finds_a_known_word() {
    let Some(store) = fixture("vectors") else {
        return;
    };
    let session = open(&store);
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .expect("the catalog loads");
    let SearchPlan::Fulltext(indexes) = plan(&catalog, None) else {
        panic!("the vectors fixture has a fulltext index");
    };
    assert_eq!(indexes.len(), 1);
    assert_eq!(indexes[0].index, "item_text");

    // Items 2, 5, 8, 11, 14 and 17 are "described by oceans".
    let outcome = search(&session, "oceans").expect("the search runs");
    assert!(!outcome.fallback);
    assert_eq!(outcome.hits.len(), 6, "{:?}", outcome.hits);
    for hit in &outcome.hits {
        assert_eq!(hit.label, "Item");
        assert_eq!(hit.property, "text");
        assert_eq!(hit.index.as_deref(), Some("item_text"));
        assert!(
            hit.snippet.to_lowercase().contains("oceans"),
            "{}",
            hit.snippet
        );
        assert!(hit.score.is_some_and(|s| s > 0.0));
        assert!(hit.caption.starts_with("Item "), "{}", hit.caption);
    }
    // Best score first.
    let scores: Vec<f64> = outcome.hits.iter().filter_map(|h| h.score).collect();
    assert!(scores.windows(2).all(|w| w[0] >= w[1]), "{scores:?}");
    assert_eq!(group_by_label(&outcome.hits).len(), 1);

    // A word half typed finds by prefix.
    let outcome = search(&session, "ocea").expect("the search runs");
    assert_eq!(outcome.hits.len(), 6);

    // Every item has "item" in its text: the index gives at most its cap.
    let outcome = search(&session, "item").expect("the search runs");
    assert_eq!(outcome.hits.len(), HITS_PER_INDEX);
    assert!(outcome.capped);
}

#[test]
fn typed_punctuation_never_fails_the_index_call() {
    let Some(store) = fixture("vectors") else {
        return;
    };
    let session = open(&store);
    for text in [
        "(", "oceans)", "AND", "a OR", "NOT", "x:y", "\"", "\\", "*", "?", "~2", "+-", "[a TO b]",
        "{", "/re/", "a && b", "!", "^3",
    ] {
        let outcome = search(&session, text).unwrap_or_else(|err| panic!("{text:?}: {err}"));
        assert!(
            outcome.hits.len() < 20,
            "{text:?} matched like a wildcard: {} hits",
            outcome.hits.len()
        );
    }
}

#[test]
fn basic_has_no_fulltext_index_and_falls_back() {
    let Some(store) = fixture("basic") else {
        return;
    };
    let session = open(&store);
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .expect("the catalog loads");
    assert!(plan(&catalog, None).is_fallback());

    let outcome = search(&session, "lisb").expect("the search runs");
    assert!(outcome.fallback);
    assert!(!outcome.capped);
    assert_eq!(outcome.hits.len(), 1, "{:?}", outcome.hits);
    let hit = &outcome.hits[0];
    assert_eq!(hit.label, "City");
    assert_eq!(hit.caption, "Lisbon");
    assert_eq!(hit.property, "name");
    assert_eq!(hit.snippet, "Lisbon");
    assert_eq!(hit.score, None);

    // Case is ignored, and a name across labels groups by label.
    let outcome = search(&session, "WORKS").expect("the search runs");
    assert_eq!(outcome.hits.len(), 10);
    assert!(outcome.hits.iter().all(|h| h.label == "Company"));
}

#[test]
fn the_fallback_is_bounded_on_a_large_label() {
    let Some(store) = fixture("lens") else {
        return;
    };
    let session = open(&store);
    let outcome = search(&session, "member").expect("the search runs");
    assert!(outcome.fallback);
    assert!(outcome.capped, "more members than the cap");
    let members = outcome.hits.iter().filter(|h| h.label == "Member").count();
    assert_eq!(members, FALLBACK_HITS);
}

#[test]
fn a_cancelled_search_stops() {
    let Some(store) = fixture("lens") else {
        return;
    };
    let session = open(&store);
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .expect("the catalog loads");
    // The session takes jobs in order. Keep the search queued until we
    // cancel it, or it can finish before the test thread calls cancel (#431).
    let blocker = session.run(
        "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n",
        Default::default(),
        RunOptions {
            timeout: None,
            ..RunOptions::background(session.safe_mode())
        },
    );
    let pending = search_nodes(
        &session,
        plan(&catalog, None),
        "member".into(),
        HashMap::new(),
        RunOptions::background(true),
    );
    pending.cancel();
    blocker.cancel();
    assert_eq!(blocker.wait().unwrap_err(), SessionError::Cancelled);
    assert_eq!(pending.wait(), Err(SessionError::Cancelled));
}
