//! Ask context (issue #59). Inspect the exact text the model will receive.

mod support;

use std::sync::Arc;

use relatitor_core::ask::{AskContext, ContextSource, DEFAULT_CONTEXT_BYTES, context};
use relatitor_core::engine::RelateEngine;
use relatitor_core::result::{ResultSet, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session};
use relatitor_core::settings::AiDataSwitches;

fn open(fixture: &str) -> Option<Session> {
    let path = support::fixture(fixture)?;
    Some(Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap())
}

fn build(session: &Session) -> AskContext {
    context(
        session,
        RunOptions::background(),
        AiDataSwitches::default(),
        None,
        DEFAULT_CONTEXT_BYTES,
    )
    .wait()
    .unwrap()
}

fn records(context: &AskContext) -> Vec<serde_json::Value> {
    context
        .as_str()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn typed_shares_schema_and_endpoints_without_property_values() {
    let Some(session) = open("typed") else { return };
    let got = build(&session);
    assert_eq!(got.source(), ContextSource::Schema);
    let parts = got.sections();
    assert!(!parts.graph.is_empty());
    assert_eq!(
        [parts.indexes, parts.graph].concat().join("\n"),
        got.as_str()
    );
    assert_eq!((got.samples(), got.rows()), (0, 0));
    let lines = records(&got);
    assert!(
        lines
            .iter()
            .any(|r| r["from"] == "Event" && r["via"] == "HELD_IN" && r["to"] == "Place")
    );
    let event = lines.iter().find(|r| r["label"] == "Event").unwrap();
    assert_eq!(event["properties"]["code"].as_array().unwrap().len(), 2);
    assert!(
        event["properties"]["on"][0]
            .as_str()
            .unwrap()
            .contains("DATE")
    );
    assert!(
        lines
            .iter()
            .any(|r| r["index"] == "place_location" && r["kind"] == "point")
    );
    for value in [
        "Lisbon",
        "Portugal",
        "Asia/Tokyo",
        "Mumbai",
        "Kenya",
        "2024",
        "2025",
        "EV-",
        "example.org",
        "deliberately long",
        "38.7223",
        "-9.1393",
    ] {
        assert!(!got.as_str().contains(value), "{value}");
    }
}

#[test]
fn stored_ontology_replaces_inference_and_keeps_indexes() {
    let Some(session) = open("ontology") else {
        return;
    };
    let got = build(&session);
    let lines = records(&got);
    assert_eq!(got.source(), ContextSource::Ontology);
    assert!(
        lines[0]["ontology"]
            .as_str()
            .unwrap()
            .contains("relatitor-basic")
    );
    assert!(lines[1..].iter().all(|r| r["index"].is_string()));
    assert!(lines.iter().any(|r| r["index"] == "company_name"));
    let with_samples = context(
        &session,
        RunOptions::background(),
        AiDataSwitches {
            sample_values: true,
            result_rows: false,
        },
        None,
        DEFAULT_CONTEXT_BYTES,
    )
    .wait()
    .unwrap();
    assert!(with_samples.samples() > 0);
    let parts = with_samples.sections();
    assert_eq!(parts.graph.len(), 1);
    assert_eq!(parts.indexes.len(), lines.len() - 1);
    assert_eq!(parts.samples.len(), with_samples.samples());
    assert_eq!(
        [parts.graph, parts.indexes, parts.samples]
            .concat()
            .join("\n"),
        with_samples.as_str()
    );
    assert!(with_samples.as_str().starts_with(got.as_str()));
    assert!(
        records(&with_samples)
            .iter()
            .any(|r| r["relationship"] == "KNOWS" && r["property"] == "weight")
    );
}

#[test]
fn vector_and_fulltext_indexes_name_their_targets() {
    let Some(session) = open("vectors") else {
        return;
    };
    let got = build(&session);
    let lines = records(&got);
    for (name, kind, property) in [
        ("item_text", "fulltext", "text"),
        ("item_embedding", "vector", "embedding"),
    ] {
        let index = lines.iter().find(|r| r["index"] == name).unwrap();
        assert_eq!(index["kind"], kind);
        assert_eq!(index["entity"], "node");
        assert_eq!(index["labelsOrTypes"][0], "Item");
        assert_eq!(index["properties"][0], property);
    }
}

fn previous_answer(session: &Session) -> Arc<ResultSet> {
    Arc::new(
        session
            .run(
                "RETURN $private AS answer",
                Params::from([("private".into(), Value::String("row-only".into()))]),
                RunOptions::default(),
            )
            .wait()
            .unwrap(),
    )
}

#[test]
fn follow_ups_check_both_switches_afresh_and_drop_rows_first() {
    let Some(session) = open("typed") else { return };
    let previous = previous_answer(&session);
    let follow_up = |sample_values, result_rows, bytes| {
        context(
            &session,
            RunOptions::background(),
            AiDataSwitches {
                sample_values,
                result_rows,
            },
            Some(Arc::clone(&previous)),
            bytes,
        )
        .wait()
        .unwrap()
    };
    let both = follow_up(true, true, DEFAULT_CONTEXT_BYTES);
    assert!(both.samples() > 0);
    assert_eq!(both.rows(), 1);
    assert!(both.as_str().contains("example.org"));
    assert!(both.as_str().contains("row-only"));
    assert!(!format!("{both:?}").contains("row-only"));
    let rows = follow_up(false, true, DEFAULT_CONTEXT_BYTES);
    assert!(!rows.as_str().contains("example.org"));
    assert!(rows.as_str().contains("row-only"));
    let samples = follow_up(true, false, DEFAULT_CONTEXT_BYTES);
    assert!(!samples.as_str().contains("row-only"));
    assert!(samples.as_str().contains("example.org"));
    let neither = follow_up(false, false, DEFAULT_CONTEXT_BYTES);
    assert_eq!(neither, build(&session));
    for permitted in [samples, neither] {
        let limited = follow_up(true, true, permitted.as_str().len());
        assert_eq!(limited.as_str(), permitted.as_str());
        assert!(limited.truncated());
    }
}
