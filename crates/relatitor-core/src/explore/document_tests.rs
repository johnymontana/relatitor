//! Document shape candidates, the chain check and the confidence (issue
//! #40). No store: the patterns and catalogs are written by hand, as the
//! fixtures' schemas give them. `tests/type_profile.rs` runs the detection on
//! the fixtures.

use super::document::*;
use crate::catalog::{
    Catalog, CatalogSource, Count, LabelEntry, PropertyEntry, RelationshipTypeEntry, SchemaPattern,
};
use crate::result::Value;

fn p(from: &str, rel_type: &str, to: &str) -> SchemaPattern {
    SchemaPattern::new(from, rel_type, to)
}

/// The `document` fixture's schema.
fn document_patterns() -> Vec<SchemaPattern> {
    vec![
        p("Chunk", "FROM_DOCUMENT", "Document"),
        p("Chunk", "NEXT_CHUNK", "Chunk"),
        p("Entity", "FROM_CHUNK", "Chunk"),
    ]
}

#[test]
fn the_document_fixture_gives_one_candidate_with_mentions() {
    assert_eq!(
        candidates(&document_patterns()),
        [Candidate {
            chunk: "Chunk".into(),
            next: "NEXT_CHUNK".into(),
            document: "Document".into(),
            part_of: "FROM_DOCUMENT".into(),
            mentions: Some(("Entity".into(), "FROM_CHUNK".into())),
        }]
    );
}

#[test]
fn a_self_type_with_nothing_beside_it_gives_none() {
    // The `basic` fixture: KNOWS joins people, and people work at companies
    // and live in cities, so the patterns allow candidates; the chain check
    // (KNOWS branches) turns them down.
    let basic = [
        p("Person", "KNOWS", "Person"),
        p("Person", "LIVES_IN", "City"),
        p("Person", "WORKS_AT", "Company"),
    ];
    let found = candidates(&basic);
    assert_eq!(found.len(), 2);
    assert!(
        found
            .iter()
            .all(|c| c.next == "KNOWS" && c.mentions.is_none())
    );
    // No self type: no candidate.
    assert!(candidates(&[p("Event", "HELD_IN", "Place")]).is_empty());
    assert!(candidates(&[]).is_empty());
    // A self type alone: no document to point at.
    assert!(candidates(&[p("City", "ROAD", "City")]).is_empty());
}

#[test]
fn the_mentions_come_from_a_third_label() {
    let patterns = [
        p("Chunk", "NEXT", "Chunk"),
        p("Chunk", "PART_OF", "Doc"),
        // The document pointing back is not a mention.
        p("Doc", "FIRST", "Chunk"),
        p("Topic", "IN", "Chunk"),
        p("Author", "WROTE", "Chunk"),
    ];
    let found = candidates(&patterns);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].mentions, Some(("Author".into(), "WROTE".into())));
}

#[test]
fn a_chain_has_one_out_and_one_in_at_most() {
    let one = Value::Integer(1);
    assert!(is_chain(&one, &one));
    assert!(!is_chain(&Value::Integer(2), &one));
    assert!(!is_chain(&one, &Value::Integer(2)));
    assert!(!is_chain(&Value::Null, &Value::Null));
}

#[test]
fn chain_statements_quote_names_and_bound_the_sample() {
    let [out, into] = chain_statements("My Chunk", "NEXT`ONE");
    assert_eq!(
        out.0,
        "MATCH (a:`My Chunk`)-[:`NEXT``ONE`]->() WITH a LIMIT $sample \
         WITH a, count(*) AS c RETURN max(c) AS most"
    );
    assert_eq!(
        into.0,
        "MATCH ()-[:`NEXT``ONE`]->(b:`My Chunk`) WITH b LIMIT $sample \
         WITH b, count(*) AS c RETURN max(c) AS most"
    );
    for (_, params) in [out, into] {
        assert_eq!(params.len(), 1);
        assert!(matches!(params.get("sample"), Some(Value::Integer(n)) if *n > 0));
    }
}

fn label(name: &str, count: u64, properties: &[(&str, &str)]) -> LabelEntry {
    LabelEntry {
        name: name.into(),
        count: Count::Known(count),
        properties: properties
            .iter()
            .map(|(name, t)| PropertyEntry {
                name: (*name).into(),
                types: vec![(*t).into()],
                mandatory: Some(true),
            })
            .collect(),
    }
}

fn rel(name: &str, count: u64) -> RelationshipTypeEntry {
    RelationshipTypeEntry {
        name: name.into(),
        count: Count::Known(count),
        properties: Vec::new(),
    }
}

fn catalog(labels: Vec<LabelEntry>, types: Vec<RelationshipTypeEntry>) -> Catalog {
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Unknown,
        relationships: Count::Unknown,
        labels,
        relationship_types: types,
        indexes: Vec::new(),
        constraints: Vec::new(),
    }
}

#[test]
fn the_document_fixture_scores_full_and_the_readings_lower() {
    let document = catalog(
        vec![
            label(
                "Chunk",
                10,
                &[("index", "INTEGER NOT NULL"), ("text", "STRING NOT NULL")],
            ),
            label("Document", 1, &[]),
            label("Entity", 6, &[]),
        ],
        vec![
            rel("FROM_CHUNK", 14),
            rel("FROM_DOCUMENT", 10),
            rel("NEXT_CHUNK", 9),
        ],
    );
    let candidate = candidates(&document_patterns()).remove(0);
    assert!((confidence(&candidate, &document) - 1.).abs() < 1e-9);

    // The `findings` fixture: readings chained by NEXT, each FROM a sensor;
    // no mentions, no text.
    let findings = catalog(
        vec![
            label(
                "Reading",
                30,
                &[("seq", "INTEGER NOT NULL"), ("value", "FLOAT NOT NULL")],
            ),
            label("Sensor", 6, &[]),
        ],
        vec![rel("FROM", 30), rel("NEXT", 24)],
    );
    let readings = candidates(&[
        p("Reading", "FROM", "Sensor"),
        p("Reading", "NEXT", "Reading"),
    ])
    .remove(0);
    let score = confidence(&readings, &findings);
    assert!(
        (score - (STRUCTURE_WEIGHT + PART_OF_WEIGHT)).abs() < 1e-9,
        "{score}"
    );

    // Fewer R relationships than chunks lowers the score in proportion.
    let half = catalog(vec![label("Reading", 30, &[])], vec![rel("FROM", 15)]);
    let score = confidence(&readings, &half);
    assert!(
        (score - (STRUCTURE_WEIGHT + PART_OF_WEIGHT / 2.)).abs() < 1e-9,
        "{score}"
    );
    // Unknown counts add nothing.
    let unknown = catalog(Vec::new(), Vec::new());
    assert!((confidence(&readings, &unknown) - STRUCTURE_WEIGHT).abs() < 1e-9);
}
