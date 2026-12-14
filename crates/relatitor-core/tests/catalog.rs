//! The schema catalog (issue #133): what Relate offers to build it, the
//! fixture counts, the cold read, and loading under a default session.
//!
//! `the_schema_procedures_relate_offers` pins the procedures, `SHOW` commands
//! and columns the catalog reads, as Relate 1.6.0 returns them. An engine
//! upgrade that changes one fails here (ADR-0045).

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use relate::{CloneOptions, Database, SnapshotCodecKind};
use relatitor_core::catalog::{
    Catalog, CatalogSource, ConstraintEntry, ConstraintKind, Count, EntityKind, IndexEntry,
    IndexKind,
};
use relatitor_core::engine::RelateEngine;
use relatitor_core::result::Value;
use relatitor_core::session::{
    Location, Params, Rejection, RunOptions, Session, SessionError, SnapshotFormat,
};
use support::{fixture, fixture_rl, fixtures_dir, readme_counts};

fn utf8(path: &Path) -> &str {
    path.to_str().expect("temporary path is UTF-8")
}

/// Builds a small Parquet directory store at `path`: three people who know
/// each other in a line, one company they work at, a range index and a
/// uniqueness constraint.
fn build_store(path: &Path) {
    let db = Database::open(utf8(path)).expect("create the store");
    let mut conn = db.connect().expect("connect");
    for statement in [
        "CREATE (:Person {id: 1, name: 'Ada'}), (:Person {id: 2, name: 'Grace'}), \
         (:Person {id: 3, name: 'Linus'}), (:Company {name: 'Acme'})",
        "MATCH (a:Person), (b:Person) WHERE b.id = a.id + 1 CREATE (a)-[:KNOWS {since: 2020}]->(b)",
        "MATCH (p:Person), (c:Company) CREATE (p)-[:WORKS_AT]->(c)",
        "CREATE INDEX company_name FOR (c:Company) ON (c.name)",
        "CREATE CONSTRAINT person_id FOR (p:Person) REQUIRE p.id IS UNIQUE",
    ] {
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
}

fn column_names(session: &Session, statement: &str) -> Vec<String> {
    let result = session
        .run(statement, Params::new(), RunOptions::default())
        .wait()
        .unwrap_or_else(|err| panic!("{statement} under a default session: {err}"));
    result.columns.into_iter().map(|c| c.name).collect()
}

/// What Relate 1.6.0 offers for a catalog, under the app's default options:
/// safe mode on, a timeout, the data namespace.
#[test]
fn the_schema_procedures_relate_offers() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    build_store(&path);
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();

    let expected: [(&str, &[&str]); 9] = [
        ("CALL db.labels()", &["label"]),
        ("CALL db.relationshipTypes()", &["relationshipType"]),
        (
            "CALL db.schema.nodeTypeProperties()",
            &[
                "nodeType",
                "nodeLabels",
                "propertyName",
                "propertyTypes",
                "mandatory",
            ],
        ),
        (
            "CALL db.schema.relTypeProperties()",
            &["relType", "propertyName", "propertyTypes", "mandatory"],
        ),
        (
            "CALL db.schema.visualization()",
            &["nodes", "relationships"],
        ),
        (
            "SHOW INDEXES",
            &[
                "id",
                "name",
                "state",
                "populationPercent",
                "type",
                "entityType",
                "labelsOrTypes",
                "properties",
                "indexProvider",
                "owningConstraint",
                "lastRead",
                "readCount",
            ],
        ),
        (
            "SHOW CONSTRAINTS",
            &[
                "id",
                "name",
                "type",
                "entityType",
                "labelsOrTypes",
                "properties",
                "ownedIndex",
                "propertyType",
                "enforcedLabel",
            ],
        ),
        (
            "CALL db.stats.retrieve('GRAPH COUNTS')",
            &["section", "data"],
        ),
        ("MATCH (n:`Person`) RETURN count(n) AS count", &["count"]),
    ];
    for (statement, columns) in expected {
        assert_eq!(column_names(&session, statement), columns, "{statement}");
    }

    // A relationship type's name comes in brackets, unquoted.
    let rel_types = session
        .run(
            "CALL db.schema.relTypeProperties()",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .unwrap();
    let names: Vec<&Value> = rel_types.rows.iter().map(|row| &row[0]).collect();
    assert_eq!(
        names,
        [
            &Value::String("[:KNOWS]".into()),
            &Value::String("[:WORKS_AT]".into())
        ]
    );

    // `SHOW INDEXES` lists the two built-in lookup indexes as well.
    let indexes = session
        .run("SHOW INDEXES", Params::new(), RunOptions::default())
        .wait()
        .unwrap();
    let lookups = indexes
        .rows
        .iter()
        .filter(|row| row[4] == Value::String("LOOKUP".into()))
        .count();
    assert_eq!(lookups, 2);

    // `db.stats.retrieve('GRAPH COUNTS')` carries no node or relationship
    // counts, so the catalog counts with one statement per label and type.
    let stats = session
        .run(
            "CALL db.stats.retrieve('GRAPH COUNTS')",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .unwrap();
    let Value::Map(data) = &stats.rows[0][1] else {
        panic!("GRAPH COUNTS data is not a map: {:?}", stats.rows[0][1]);
    };
    let keys: Vec<&str> = data.keys().map(String::as_str).collect();
    assert_eq!(keys, ["constraints", "indexes", "keyStatistics"]);

    // Safe mode is on: an unbounded MATCH that returns rows is refused, and
    // the counts above were not.
    let refused = session
        .run("MATCH (n) RETURN n", Params::new(), RunOptions::default())
        .wait()
        .unwrap_err();
    assert!(
        matches!(
            refused,
            SessionError::Rejected {
                reason: Rejection::SafeMode,
                ..
            }
        ),
        "{refused:?}"
    );
    for statement in [
        "MATCH (n) RETURN count(n) AS count",
        "MATCH ()-[r]->() RETURN count(r) AS count",
        "MATCH ()-[r:`KNOWS`]->() RETURN count(r) AS count",
    ] {
        assert_eq!(column_names(&session, statement), ["count"], "{statement}");
    }
}

fn readme() -> String {
    std::fs::read_to_string(fixtures_dir().join("README.md")).expect("read fixtures/README.md")
}

fn load(store: &Path) -> Catalog {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {}: {err}", store.display()));
    Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap_or_else(|err| panic!("catalog of {}: {err}", store.display()))
}

fn counts(catalog: &Catalog, names: &[(&str, u64)], types: &[(&str, u64)]) {
    for (label, n) in names {
        let entry = catalog
            .label(label)
            .unwrap_or_else(|| panic!("no label {label}"));
        assert_eq!(entry.count, Count::Known(*n), "{label}");
    }
    for (name, n) in types {
        let entry = catalog
            .relationship_type(name)
            .unwrap_or_else(|| panic!("no type {name}"));
        assert_eq!(entry.count, Count::Known(*n), "{name}");
    }
}

/// Every fixture, as a directory and as a `.rl` file, against the table in
/// `fixtures/README.md`. `indexes` there counts the index behind a uniqueness
/// constraint and leaves out the built-in lookup indexes, as the catalog does.
#[test]
fn catalog_counts_match_the_fixture_table() {
    for row in readme_counts(&readme()) {
        for store in [fixture(&row.name), fixture_rl(&row.name)]
            .into_iter()
            .flatten()
        {
            let catalog = load(&store);
            let at = store.display();
            assert_eq!(catalog.source, CatalogSource::Open);
            assert_eq!(catalog.nodes, Count::Known(row.nodes), "{at}");
            assert_eq!(
                catalog.relationships,
                Count::Known(row.relationships),
                "{at}"
            );
            assert_eq!(catalog.indexes.len() as u64, row.indexes, "{at}");
            assert_eq!(catalog.constraints.len() as u64, row.constraints, "{at}");
            let label_total: u64 = catalog.labels.iter().filter_map(|l| l.count.known()).sum();
            assert!(label_total >= row.nodes, "{at}: every node has a label");
            let type_total: u64 = catalog
                .relationship_types
                .iter()
                .filter_map(|t| t.count.known())
                .sum();
            assert_eq!(type_total, row.relationships, "{at}");

            // The cold read of the same Parquet store lists the same indexes
            // and constraints, and the same totals.
            let cold = Catalog::cold(&RelateEngine, &Location::path(&store)).unwrap();
            assert_eq!(cold.source, CatalogSource::Cold);
            assert_eq!(cold.nodes, catalog.nodes, "{at}");
            assert_eq!(cold.relationships, catalog.relationships, "{at}");
            assert_eq!(cold.indexes, catalog.indexes, "{at}");
            assert_eq!(cold.constraints, catalog.constraints, "{at}");

            match row.name.as_str() {
                "basic" | "ontology" => check_basic(&catalog),
                "vectors" => {
                    counts(&catalog, &[("Item", 20)], &[]);
                    let kinds: Vec<&IndexKind> = catalog.indexes.iter().map(|i| &i.kind).collect();
                    assert_eq!(kinds, [&IndexKind::Vector, &IndexKind::Fulltext], "{at}");
                }
                "typed" => {
                    counts(&catalog, &[("Event", 20), ("Place", 8)], &[("HELD_IN", 20)]);
                    assert_eq!(catalog.indexes[0].name, "place_location");
                    assert_eq!(catalog.indexes[0].kind, IndexKind::Point, "{at}");
                    // A property with values of two types lists both.
                    let code = catalog.label("Event").unwrap().properties.iter();
                    let code = code.filter(|p| p.name == "code").collect::<Vec<_>>();
                    assert_eq!(
                        code[0].types,
                        ["INTEGER NOT NULL", "STRING NOT NULL"],
                        "{at}"
                    );
                }
                "document" => counts(
                    &catalog,
                    &[("Document", 1), ("Chunk", 10), ("Entity", 6)],
                    &[("FROM_DOCUMENT", 10), ("NEXT_CHUNK", 9), ("FROM_CHUNK", 14)],
                ),
                "findings" => {
                    counts(
                        &catalog,
                        &[("Station", 4), ("Sensor", 6), ("Reading", 30)],
                        &[("AT", 6), ("FROM", 30), ("NEXT", 24)],
                    );
                    assert!(catalog.label("Ghost").is_none(), "{at}: no node is a Ghost");
                    let names: Vec<&str> =
                        catalog.indexes.iter().map(|i| i.name.as_str()).collect();
                    assert_eq!(
                        names,
                        ["ghost_name", "sensor_embedding", "station_name"],
                        "{at}"
                    );
                    assert_eq!(
                        catalog.constraints[0].kind,
                        ConstraintKind::Existence,
                        "{at}"
                    );
                }
                "lens" => {
                    counts(
                        &catalog,
                        &[("City", 12), ("Record", 24), ("Member", 2000), ("Hub", 1)],
                        &[
                            ("ROAD", 14),
                            ("ABOUT", 24),
                            ("LINKS", 4000),
                            ("IN_HUB", 125),
                        ],
                    );
                    assert!(catalog.indexes.is_empty(), "{at}");
                    assert!(catalog.constraints.is_empty(), "{at}");
                }
                other => panic!("fixtures/README.md lists {other}, which this test does not know"),
            }
        }
    }
}

fn check_basic(catalog: &Catalog) {
    counts(
        catalog,
        &[("Person", 30), ("Company", 10), ("City", 10)],
        &[("WORKS_AT", 30), ("LIVES_IN", 30), ("KNOWS", 60)],
    );
    let since = &catalog.relationship_type("WORKS_AT").unwrap().properties;
    assert_eq!(since[0].name, "since");
    let weight = &catalog.relationship_type("KNOWS").unwrap().properties;
    assert_eq!(weight[0].name, "weight");
    assert_eq!(
        catalog.indexes,
        [
            IndexEntry {
                name: "company_name".into(),
                kind: IndexKind::Range,
                entity: EntityKind::Node,
                labels_or_types: vec!["Company".into()],
                properties: vec!["name".into()],
            },
            IndexEntry {
                name: "person_id_unique".into(),
                kind: IndexKind::Range,
                entity: EntityKind::Node,
                labels_or_types: vec!["Person".into()],
                properties: vec!["id".into()],
            },
        ]
    );
    assert_eq!(
        catalog.constraints,
        [ConstraintEntry {
            name: "person_id_unique".into(),
            kind: ConstraintKind::Unique,
            entity: EntityKind::Node,
            label_or_type: "Person".into(),
            properties: vec!["id".into()],
        }]
    );
}

/// The app's default options (safe mode on) load the catalog, and the
/// snapshot is not opened again on the way: a node a writer adds afterwards
/// is not in it.
#[test]
fn the_catalog_loads_under_a_default_session() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    build_store(&path);
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();

    let writer = Database::open(utf8(&path)).expect("open the writer");
    writer
        .connect()
        .expect("connect the writer")
        .query("CREATE (:Person {id: 4, name: 'Barbara'})")
        .expect("write");
    writer.checkpoint().expect("checkpoint");
    drop(writer);

    let options = RunOptions::default();
    assert_eq!(options.safe_mode, Some(true));
    let catalog = Catalog::load(&session, options).wait().unwrap();
    assert_eq!(
        catalog.nodes,
        Count::Known(4),
        "the snapshot as it was opened"
    );
    assert_eq!(catalog.label("Person").unwrap().count, Count::Known(3));
    assert_eq!(catalog.relationships, Count::Known(5));
    assert_eq!(
        catalog.relationship_type("KNOWS").unwrap().count,
        Count::Known(2)
    );

    // Opening the store again would have seen the new node.
    assert_eq!(load(&path).nodes, Count::Known(5));
}

/// The names of every file under `path` with its length and time of change.
fn listing(path: &Path) -> BTreeMap<PathBuf, (u64, SystemTime)> {
    let mut files = BTreeMap::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(at) = stack.pop() {
        let meta = std::fs::metadata(&at).expect("metadata");
        if meta.is_dir() {
            for entry in std::fs::read_dir(&at).expect("read_dir") {
                stack.push(entry.expect("entry").path());
            }
        } else {
            files.insert(at, (meta.len(), meta.modified().expect("mtime")));
        }
    }
    files
}

/// A JSON codec store has no counts in its cold read until it is opened
/// (ADR-0037); a Parquet store has them, and reading them changes nothing.
#[test]
fn cold_counts_are_unknown_for_json_stores_until_opened() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let parquet = dir.path().join("parquet");
    build_store(&parquet);
    let json = dir.path().join("json");
    Database::clone(
        utf8(&parquet),
        utf8(&json),
        CloneOptions {
            to_snapshot_format: Some(SnapshotCodecKind::Json),
            ..CloneOptions::default()
        },
    )
    .expect("clone into a JSON store");
    let described = RelateEngine;
    let store = relatitor_core::engine::Engine::describe(&described, &Location::path(&json))
        .expect("describe the JSON store");
    assert_eq!(store.snapshot_format, Some(SnapshotFormat::Json));

    let before = listing(&json);
    let cold = Catalog::cold(&RelateEngine, &Location::path(&json)).unwrap();
    assert_eq!(cold.source, CatalogSource::Cold);
    assert_eq!(cold.nodes, Count::Unknown);
    assert_eq!(cold.relationships, Count::Unknown);
    assert!(cold.indexes.is_empty() && cold.constraints.is_empty());
    assert_eq!(listing(&json), before, "the cold read changed the store");

    let opened = load(&json);
    assert_eq!(opened.nodes, Count::Known(4));
    assert_eq!(opened.relationships, Count::Known(5));
    assert_eq!(opened.label("Person").unwrap().count, Count::Known(3));
    assert_eq!(opened.indexes.len(), 2);
    assert_eq!(opened.constraints.len(), 1);

    let cold = Catalog::cold(&RelateEngine, &Location::path(&parquet)).unwrap();
    assert_eq!(cold.nodes, Count::Known(4));
    assert_eq!(cold.relationships, Count::Known(5));
    assert!(cold.labels.is_empty(), "the manifest names no labels");
    assert_eq!(cold.indexes, load(&parquet).indexes);

    // The fixtures, read cold, give the README's totals and are not touched.
    for row in readme_counts(&readme()) {
        for store in [fixture(&row.name), fixture_rl(&row.name)]
            .into_iter()
            .flatten()
        {
            let before = listing(&store);
            let cold = Catalog::cold(&RelateEngine, &Location::path(&store)).unwrap();
            assert_eq!(cold.nodes, Count::Known(row.nodes), "{}", store.display());
            assert_eq!(cold.relationships, Count::Known(row.relationships));
            assert_eq!(cold.indexes.len() as u64, row.indexes);
            assert_eq!(cold.constraints.len() as u64, row.constraints);
            assert_eq!(listing(&store), before, "{} changed", store.display());
        }
    }
}
