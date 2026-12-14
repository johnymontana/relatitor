use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::load::{self, load_with};
use super::*;
use crate::engine::RelateEngine;
use crate::result::{Column, ColumnType, QueryKind, ResultSet, Timings, Value};
use crate::session::{CancelToken, Namespace, Params};

fn s(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn list(items: &[&str]) -> Value {
    Value::List(items.iter().map(|item| s(item)).collect())
}

fn result(columns: &[&str], rows: Vec<Vec<Value>>) -> ResultSet {
    ResultSet {
        columns: columns
            .iter()
            .map(|name| Column {
                name: (*name).to_owned(),
                column_type: ColumnType::Any,
            })
            .collect(),
        kept_rows: rows.len() as u64,
        total_rows: rows.len() as u64,
        rows,
        truncated: false,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

/// A writer store in memory with a small graph, safe mode on as the app's
/// sessions have it.
fn small_graph() -> Session {
    let session = Session::open_writer(&RelateEngine, &Location::Memory, true).unwrap();
    let statements = [
        "CREATE (:Person {name: 'a', age: 1}), (:Person {name: 'b'}), (:`My Label` {`a b`: 1})",
        "CREATE (:Person:Admin {name: 'c', age: 3})",
        "MATCH (a:Person {name: 'a'}), (b:Person {name: 'b'}) CREATE (a)-[:KNOWS {since: 2020}]->(b)",
        "MATCH (a:Person {name: 'a'}), (c:Admin) CREATE (a)-[:`Tick``R`]->(c)",
        "CREATE INDEX person_name FOR (n:Person) ON (n.name)",
    ];
    for statement in statements {
        session
            .run(statement, Params::new(), RunOptions::default())
            .wait()
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    session
}

#[test]
fn a_catalog_loads_from_a_session() {
    let session = small_graph();
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap();
    assert_eq!(catalog.source, CatalogSource::Open);
    assert_eq!(catalog.nodes, Count::Known(4));
    assert_eq!(catalog.relationships, Count::Known(2));
    let names: Vec<&str> = catalog.labels.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Admin", "My Label", "Person"]);
    assert_eq!(catalog.label("Person").unwrap().count, Count::Known(3));
    assert_eq!(catalog.label("Admin").unwrap().count, Count::Known(1));
    assert_eq!(catalog.label("My Label").unwrap().count, Count::Known(1));
    assert_eq!(
        catalog.relationship_type("Tick`R").unwrap().count,
        Count::Known(1)
    );
    assert_eq!(
        catalog.relationship_type("KNOWS").unwrap().properties,
        [PropertyEntry {
            name: "since".into(),
            types: vec!["INTEGER NOT NULL".into()],
            mandatory: Some(true),
        }]
    );
    let person = catalog.label("Person").unwrap();
    let age = person.properties.iter().find(|p| p.name == "age").unwrap();
    assert_eq!(age.mandatory, Some(false), "b has no age");
    let name = person.properties.iter().find(|p| p.name == "name").unwrap();
    assert_eq!(name.mandatory, Some(true));
    assert_eq!(
        catalog.indexes,
        [IndexEntry {
            name: "person_name".into(),
            kind: IndexKind::Range,
            entity: EntityKind::Node,
            labels_or_types: vec!["Person".into()],
            properties: vec!["name".into()],
        }],
        "the built-in lookup indexes are left out"
    );
    assert!(catalog.label("Nobody").is_none());
}

#[test]
fn cancelling_mid_load_leaves_no_catalog() {
    let session = small_graph();
    let (send, receive) = mpsc::channel::<CancelToken>();
    let receive = Mutex::new(receive);
    let steps = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&steps);
    let pending = load_with(&session, RunOptions::default(), move |step| {
        seen.lock().unwrap().push(step);
        if step == 0 {
            // The token arrives once `load_with` has returned.
            let token = receive
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            token.cancel();
        }
    });
    send.send(pending.cancel_token()).unwrap();
    assert_eq!(pending.wait(), Err(SessionError::Cancelled));
    assert_eq!(
        *steps.lock().unwrap(),
        [0],
        "no statement ran after the cancel"
    );

    // The session is still usable, and a later load is whole.
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap();
    assert_eq!(catalog.nodes, Count::Known(4));
}

#[test]
fn a_failed_statement_leaves_no_catalog() {
    // A writer cannot change safe mode, so every statement fails.
    let session = small_graph();
    let options = RunOptions {
        safe_mode: Some(false),
        ..RunOptions::default()
    };
    let err = Catalog::load(&session, options).wait().unwrap_err();
    assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
}

#[test]
fn catalog_statements_have_a_timeout_and_no_row_limit() {
    let options = RunOptions::unguarded().as_background();
    assert_eq!(options.timeout, Some(CATALOG_TIMEOUT));
    assert_eq!(options.row_limit, None);
    assert_eq!(
        options.safe_mode,
        Some(false),
        "the caller's safe mode is kept"
    );
    assert_eq!(options.namespace, Namespace::Data);

    let options = RunOptions {
        timeout: Some(Duration::from_secs(5)),
        namespace: Namespace::System,
        ..RunOptions::default()
    }
    .as_background();
    assert_eq!(options.timeout, Some(Duration::from_secs(5)));
    assert_eq!(options.row_limit, None);
    assert_eq!(options.safe_mode, Some(true));
    assert_eq!(options.namespace, Namespace::Data);
}

#[test]
fn count_statements_quote_their_names() {
    assert_eq!(
        load::label_count("My Label"),
        "MATCH (n:`My Label`) RETURN count(n) AS count"
    );
    assert_eq!(
        load::type_count("Tick`R"),
        "MATCH ()-[r:`Tick``R`]->() RETURN count(r) AS count"
    );
}

#[test]
fn index_kinds_parse_from_both_vocabularies() {
    for (word, kind) in [
        ("RANGE", IndexKind::Range),
        ("Range", IndexKind::Range),
        ("POINT", IndexKind::Point),
        ("VECTOR", IndexKind::Vector),
        ("Fulltext", IndexKind::Fulltext),
        ("FULLTEXT", IndexKind::Fulltext),
        ("LOOKUP", IndexKind::Lookup),
        ("TEXT", IndexKind::Text),
        ("HNSW", IndexKind::Other("HNSW".into())),
    ] {
        assert_eq!(IndexKind::parse(word), kind, "{word}");
    }
}

#[test]
fn constraint_kinds_parse_from_both_vocabularies() {
    for (word, kind) in [
        ("NODE_PROPERTY_UNIQUENESS", ConstraintKind::Unique),
        ("RELATIONSHIP_PROPERTY_UNIQUENESS", ConstraintKind::Unique),
        ("unique", ConstraintKind::Unique),
        ("NODE_PROPERTY_EXISTENCE", ConstraintKind::Existence),
        ("exists", ConstraintKind::Existence),
        ("NODE_KEY", ConstraintKind::NodeKey),
        ("RELATIONSHIP_KEY", ConstraintKind::NodeKey),
        ("key", ConstraintKind::NodeKey),
        ("NODE_PROPERTY_TYPE", ConstraintKind::PropertyType),
        ("propertyType", ConstraintKind::PropertyType),
        (
            "NODE_LABEL_EXISTENCE",
            ConstraintKind::Other("NODE_LABEL_EXISTENCE".into()),
        ),
    ] {
        assert_eq!(ConstraintKind::parse(word), kind, "{word}");
    }
}

#[test]
fn manifest_properties_carry_their_index_kind() {
    assert_eq!(split_manifest_property("name"), ("name", None));
    assert_eq!(
        split_manifest_property("id#RANGE#person_id_unique"),
        ("id", Some(IndexKind::Range))
    );
    assert_eq!(
        split_manifest_property("embedding#VECTOR#item_embedding"),
        ("embedding", Some(IndexKind::Vector))
    );
    assert_eq!(
        split_manifest_property("location#POINT#place_location"),
        ("location", Some(IndexKind::Point))
    );
}

/// Rows as Relate 1.6.0 returns them (tests/catalog.rs pins the columns).
#[test]
fn indexes_and_constraints_read_from_show_rows() {
    let shown = result(
        &[
            "id",
            "name",
            "state",
            "type",
            "entityType",
            "labelsOrTypes",
            "properties",
        ],
        vec![
            vec![
                Value::Integer(0),
                s("index_1b9dcc97"),
                s("ONLINE"),
                s("LOOKUP"),
                s("RELATIONSHIP"),
                Value::Null,
                Value::Null,
            ],
            vec![
                Value::Integer(0),
                s("relidx"),
                s("ONLINE"),
                s("RANGE"),
                s("RELATIONSHIP"),
                list(&["REL TYPE"]),
                list(&["w"]),
            ],
        ],
    );
    let indexes = load::indexes(&shown).unwrap();
    assert_eq!(indexes[0].kind, IndexKind::Lookup);
    assert!(indexes[0].labels_or_types.is_empty());
    assert_eq!(
        indexes[1],
        IndexEntry {
            name: "relidx".into(),
            kind: IndexKind::Range,
            entity: EntityKind::Relationship,
            labels_or_types: vec!["REL TYPE".into()],
            properties: vec!["w".into()],
        }
    );

    let shown = result(
        &["name", "type", "entityType", "labelsOrTypes", "properties"],
        vec![vec![
            s("person_id_unique"),
            s("NODE_PROPERTY_UNIQUENESS"),
            s("NODE"),
            list(&["Person"]),
            list(&["id"]),
        ]],
    );
    assert_eq!(
        load::constraints(&shown).unwrap(),
        [ConstraintEntry {
            name: "person_id_unique".into(),
            kind: ConstraintKind::Unique,
            entity: EntityKind::Node,
            label_or_type: "Person".into(),
            properties: vec!["id".into()],
        }]
    );
}

#[test]
fn a_missing_column_is_an_engine_error() {
    let shown = result(&["name"], vec![vec![s("x")]]);
    let err = load::indexes(&shown).unwrap_err();
    assert!(
        matches!(&err, SessionError::Engine { message } if message.contains("`type`")),
        "{err:?}"
    );
}

#[test]
fn node_properties_merge_across_label_combinations() {
    let rows = result(
        &[
            "nodeType",
            "nodeLabels",
            "propertyName",
            "propertyTypes",
            "mandatory",
        ],
        vec![
            vec![
                s(":A"),
                list(&["A"]),
                s("p"),
                list(&["STRING NOT NULL"]),
                Value::Boolean(true),
            ],
            vec![
                s(":A"),
                list(&["A"]),
                s("q"),
                list(&["BOOLEAN NOT NULL"]),
                Value::Boolean(true),
            ],
            vec![
                s(":A:B"),
                list(&["A", "B"]),
                s("p"),
                list(&["INTEGER NOT NULL"]),
                Value::Boolean(true),
            ],
            vec![
                s(":Empty"),
                list(&["Empty"]),
                Value::Null,
                list(&[]),
                Value::Boolean(false),
            ],
        ],
    );
    let properties = load::node_properties(&rows).unwrap();
    assert_eq!(
        properties["A"],
        [
            PropertyEntry {
                name: "p".into(),
                types: vec!["INTEGER NOT NULL".into(), "STRING NOT NULL".into()],
                mandatory: Some(true),
            },
            PropertyEntry {
                name: "q".into(),
                types: vec!["BOOLEAN NOT NULL".into()],
                // `:A:B` nodes have no `q`.
                mandatory: Some(false),
            },
        ]
    );
    assert_eq!(
        properties["B"],
        [PropertyEntry {
            name: "p".into(),
            types: vec!["INTEGER NOT NULL".into()],
            mandatory: Some(true),
        }]
    );
    assert!(properties["Empty"].is_empty(), "a label with no properties");
}

#[test]
fn relationship_type_names_come_out_of_their_brackets() {
    assert_eq!(load::relationship_type_name("[:KNOWS]"), "KNOWS");
    assert_eq!(load::relationship_type_name("[:REL TYPE]"), "REL TYPE");
    assert_eq!(load::relationship_type_name("[:Tick`R]"), "Tick`R");
    assert_eq!(load::relationship_type_name("ODD"), "ODD");
}

#[test]
fn a_cold_catalog_without_counts_is_unknown() {
    let catalog = Catalog::cold(&RelateEngine, &Location::Memory).unwrap();
    assert_eq!(catalog.source, CatalogSource::Cold);
    assert_eq!(catalog.nodes, Count::Unknown);
    assert_eq!(catalog.relationships, Count::Unknown);
    assert!(catalog.labels.is_empty() && catalog.indexes.is_empty());
    assert_eq!(Count::Unknown.to_string(), "unknown");
    assert_eq!(Count::Known(7).to_string(), "7");
    assert_eq!(Count::Known(7).known(), Some(7));
}

#[test]
fn a_missing_store_has_no_cold_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nothing");
    assert!(matches!(
        Catalog::cold(&RelateEngine, &Location::path(&missing)),
        Err(SessionError::NotFound { .. })
    ));
}
