//! The Overview's headline, catalog groups and findings (issue #18), from
//! hand-built catalogs and a small store in memory.

use super::findings::{declared_dimensions, sizes};
use super::*;
use crate::engine::RelateEngine;
use crate::result::{Column, ColumnType, QueryKind, ResultSet, Timings, Value};
use crate::session::{Location, Params, RunOptions, SnapshotFormat, Store, StoreForm};

fn store(form: StoreForm, format: Option<SnapshotFormat>) -> Store {
    Store {
        location: Location::Memory,
        form,
        snapshot_format: format,
        format_version: None,
        bundle_version: None,
        engine_version: "1.6.0".into(),
    }
}

fn index(name: &str, kind: IndexKind, label: &str, property: &str) -> IndexEntry {
    IndexEntry {
        name: name.into(),
        kind,
        entity: EntityKind::Node,
        labels_or_types: vec![label.into()],
        properties: vec![property.into()],
    }
}

fn label(name: &str, count: u64) -> LabelEntry {
    LabelEntry {
        name: name.into(),
        count: Count::Known(count),
        properties: Vec::new(),
    }
}

fn constraint(name: &str, label: &str) -> ConstraintEntry {
    ConstraintEntry {
        name: name.into(),
        kind: ConstraintKind::Existence,
        entity: EntityKind::Node,
        label_or_type: label.into(),
        properties: vec!["id".into()],
    }
}

fn bare(source: CatalogSource) -> Catalog {
    Catalog {
        source,
        nodes: Count::Known(10),
        relationships: Count::Known(4),
        labels: Vec::new(),
        relationship_types: Vec::new(),
        indexes: Vec::new(),
        constraints: Vec::new(),
    }
}

/// An open catalog: `Big` (50 nodes, no index), `Small` (3, indexed),
/// `Odd Label` (60, no index), an index on the empty `Ghost`, a constraint on
/// the empty `Phantom`, and a relationship index on the empty type `GONE`.
fn findings_catalog() -> Catalog {
    let mut gone = index("gone_since", IndexKind::Range, "GONE", "since");
    gone.entity = EntityKind::Relationship;
    Catalog {
        labels: vec![label("Big", 50), label("Odd Label", 60), label("Small", 3)],
        relationship_types: vec![RelationshipTypeEntry {
            name: "LINKS".into(),
            count: Count::Known(4),
            properties: Vec::new(),
        }],
        indexes: vec![
            gone,
            index("ghost_name", IndexKind::Range, "Ghost", "name"),
            index("small_name", IndexKind::Range, "Small", "name"),
        ],
        constraints: vec![constraint("phantom_id", "Phantom")],
        ..bare(CatalogSource::Open)
    }
}

#[test]
fn an_open_headline_counts_everything() {
    let catalog = findings_catalog();
    let headline = headline(
        &store(StoreForm::Directory, Some(SnapshotFormat::Parquet)),
        &catalog,
        Some(2048),
    );
    assert_eq!(
        headline,
        Headline {
            nodes: Count::Known(10),
            relationships: Count::Known(4),
            labels: Count::Known(3),
            relationship_types: Count::Known(1),
            indexes: Count::Known(3),
            constraints: Count::Known(1),
            size_on_disk: Some(2048),
            form: StoreForm::Directory,
            snapshot_format: Some(SnapshotFormat::Parquet),
        }
    );
}

#[test]
fn a_cold_parquet_headline_knows_counts_but_not_labels() {
    let catalog = Catalog {
        indexes: vec![index("a", IndexKind::Range, "A", "x")],
        ..bare(CatalogSource::Cold)
    };
    let headline = headline(
        &store(StoreForm::Bundle, Some(SnapshotFormat::Parquet)),
        &catalog,
        None,
    );
    assert_eq!(headline.nodes, Count::Known(10));
    assert_eq!(headline.labels, Count::Unknown);
    assert_eq!(headline.relationship_types, Count::Unknown);
    assert_eq!(headline.indexes, Count::Known(1));
    assert_eq!(headline.constraints, Count::Known(0));
    assert_eq!(headline.form, StoreForm::Bundle);
}

#[test]
fn a_cold_codec_headline_knows_nothing_until_opened() {
    // A JSON or Markdown codec store: the cold read has no counts (ADR-0037).
    let catalog = Catalog {
        nodes: Count::Unknown,
        relationships: Count::Unknown,
        ..bare(CatalogSource::Cold)
    };
    let headline = headline(
        &store(StoreForm::Directory, Some(SnapshotFormat::Json)),
        &catalog,
        Some(1),
    );
    for count in [
        headline.nodes,
        headline.relationships,
        headline.labels,
        headline.relationship_types,
        headline.indexes,
        headline.constraints,
    ] {
        assert_eq!(count, Count::Unknown);
    }
    assert_eq!(headline.snapshot_format, Some(SnapshotFormat::Json));
}

#[test]
fn indexes_group_by_kind_in_the_overview_order() {
    let catalog = Catalog {
        indexes: vec![
            index("a_text", IndexKind::Fulltext, "A", "t"),
            index("b_other", IndexKind::Other("HNSW".into()), "A", "v"),
            index("c_point", IndexKind::Point, "A", "p"),
            index("d_range", IndexKind::Range, "A", "x"),
            index("e_text", IndexKind::Text, "A", "s"),
            index("f_vector", IndexKind::Vector, "A", "v"),
            index("g_range", IndexKind::Range, "B", "x"),
        ],
        ..bare(CatalogSource::Open)
    };
    let groups: Vec<(IndexKind, Vec<&str>)> = indexes_by_kind(&catalog)
        .into_iter()
        .map(|(kind, entries)| (kind, entries.iter().map(|e| e.name.as_str()).collect()))
        .collect();
    assert_eq!(
        groups,
        [
            (IndexKind::Range, vec!["d_range", "g_range"]),
            (IndexKind::Point, vec!["c_point"]),
            (IndexKind::Vector, vec!["f_vector"]),
            (IndexKind::Fulltext, vec!["a_text"]),
            (IndexKind::Other("HNSW".into()), vec!["b_other"]),
            (IndexKind::Text, vec!["e_text"]),
        ]
    );
    assert!(indexes_by_kind(&bare(CatalogSource::Open)).is_empty());
}

#[test]
fn sizes_read_as_people_write_them() {
    assert_eq!(format_size(0), "0 B");
    assert_eq!(format_size(999), "999 B");
    assert_eq!(format_size(1000), "1.0 KB");
    assert_eq!(format_size(48_200), "48.2 KB");
    assert_eq!(format_size(999_960), "1.0 MB");
    assert_eq!(format_size(3_100_000_000), "3.1 GB");
}

#[test]
fn size_on_disk_reads_a_file_and_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("one.rl");
    std::fs::write(&file, [0u8; 300]).unwrap();
    assert_eq!(size_on_disk(&Location::path(&file)), Some(300));

    let store = dir.path().join("store");
    std::fs::create_dir_all(store.join("snapshot").join("part")).unwrap();
    std::fs::write(store.join("wal"), [0u8; 10]).unwrap();
    std::fs::write(store.join("snapshot").join("manifest"), [0u8; 20]).unwrap();
    std::fs::write(store.join("snapshot").join("part").join("p0"), [0u8; 5]).unwrap();
    assert_eq!(size_on_disk(&Location::path(&store)), Some(35));

    assert_eq!(size_on_disk(&Location::Memory), None);
    assert_eq!(
        size_on_disk(&Location::path(dir.path().join("nothing"))),
        None
    );
}

fn kinds(findings: &[Finding]) -> Vec<(FindingKind, &str, &str, Option<u64>)> {
    findings
        .iter()
        .map(|f| (f.kind, f.subject.as_str(), f.label.as_str(), f.count))
        .collect()
}

#[test]
fn findings_come_from_the_catalog_sorted_by_kind() {
    let limits = FindingLimits {
        unindexed_label_nodes: 50,
    };
    let findings = catalog_findings(&findings_catalog(), &limits);
    assert_eq!(
        kinds(&findings),
        [
            (
                FindingKind::IndexOnEmptyLabel,
                "ghost_name",
                "Ghost",
                Some(0)
            ),
            (
                FindingKind::IndexOnEmptyLabel,
                "gone_since",
                "GONE",
                Some(0)
            ),
            (
                FindingKind::ConstraintOnEmptyLabel,
                "phantom_id",
                "Phantom",
                Some(0)
            ),
            (FindingKind::UnindexedLargeLabel, "Big", "Big", Some(50)),
            (
                FindingKind::UnindexedLargeLabel,
                "Odd Label",
                "Odd Label",
                Some(60)
            ),
        ]
    );
    let gone = &findings[1];
    assert_eq!(gone.entity, EntityKind::Relationship);
    assert_eq!(
        gone.evidence.statement,
        "MATCH ()-[r:`GONE`]->() RETURN count(r) AS relationships"
    );
}

#[test]
fn the_unindexed_threshold_is_inclusive_and_defaults_high() {
    let at = |n: u64| {
        let findings = catalog_findings(
            &findings_catalog(),
            &FindingLimits {
                unindexed_label_nodes: n,
            },
        );
        findings
            .iter()
            .filter(|f| f.kind == FindingKind::UnindexedLargeLabel)
            .map(|f| f.subject.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(at(60), ["Odd Label"]);
    assert_eq!(at(61), Vec::<String>::new());
    assert_eq!(at(3), ["Big", "Odd Label"], "Small has an index");
    assert_eq!(
        FindingLimits::default().unindexed_label_nodes,
        UNINDEXED_LABEL_NODES
    );
    let none = catalog_findings(&findings_catalog(), &FindingLimits::default());
    assert!(
        none.iter()
            .all(|f| f.kind != FindingKind::UnindexedLargeLabel)
    );
}

#[test]
fn a_label_of_unknown_size_gives_no_finding() {
    let mut catalog = findings_catalog();
    catalog.labels.push(LabelEntry {
        name: "Ghost".into(),
        count: Count::Unknown,
        properties: Vec::new(),
    });
    catalog.labels.sort_by(|a, b| a.name.cmp(&b.name));
    let findings = catalog_findings(&catalog, &FindingLimits::default());
    assert!(findings.iter().all(|f| f.label != "Ghost"), "{findings:?}");
}

#[test]
fn a_cold_catalog_gives_no_findings() {
    let catalog = Catalog {
        source: CatalogSource::Cold,
        ..findings_catalog()
    };
    assert!(catalog_findings(&catalog, &FindingLimits::default()).is_empty());
}

#[test]
fn evidence_quotes_odd_names_and_writes_no_values() {
    let catalog = Catalog {
        labels: vec![label("Tick`s and spaces", 100)],
        indexes: vec![index("odd", IndexKind::Range, "Has Space", "a b")],
        ..bare(CatalogSource::Open)
    };
    let findings = catalog_findings(
        &catalog,
        &FindingLimits {
            unindexed_label_nodes: 1,
        },
    );
    let statements: Vec<&str> = findings
        .iter()
        .map(|f| f.evidence.statement.as_str())
        .collect();
    assert_eq!(
        statements,
        [
            "MATCH (n:`Has Space`) RETURN count(n) AS nodes",
            "MATCH (n:`Tick``s and spaces`) RETURN count(n) AS nodes",
        ]
    );
    assert!(findings.iter().all(|f| f.evidence.params.is_empty()));

    let vectors = [VectorDimensions {
        index: "emb".into(),
        entity: EntityKind::Node,
        label: "My Item".into(),
        property: "the `vec`".into(),
        declared: 8,
        found: vec![(3, 2), (8, 5)],
    }];
    let findings = catalog_findings_with_vectors(
        &bare(CatalogSource::Open),
        &FindingLimits::default(),
        &vectors,
    );
    assert_eq!(findings.len(), 1);
    let finding = &findings[0];
    assert_eq!(finding.kind, FindingKind::VectorDimensionMismatch);
    assert_eq!(finding.count, Some(2));
    assert_eq!(
        finding.evidence.statement,
        "MATCH (x:`My Item`) WHERE (x.`the ``vec``` IS :: VECTOR OR x.`the ``vec``` IS :: \
         LIST<FLOAT>) AND size(x.`the ``vec```) <> $dimensions RETURN x LIMIT 25"
    );
    assert_eq!(
        finding.evidence.params,
        Params::from([("dimensions".to_owned(), Value::Integer(8))])
    );
    assert!(
        !finding.evidence.statement.contains('8'),
        "no value in text"
    );
}

#[test]
fn matching_vectors_give_no_finding() {
    let vectors = [VectorDimensions {
        index: "emb".into(),
        entity: EntityKind::Node,
        label: "Item".into(),
        property: "v".into(),
        declared: 8,
        found: vec![(8, 20)],
    }];
    assert_eq!(vectors[0].mismatched(), 0);
    let findings = catalog_findings_with_vectors(
        &bare(CatalogSource::Open),
        &FindingLimits::default(),
        &vectors,
    );
    assert!(findings.is_empty());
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

#[test]
fn declared_dimensions_come_from_the_index_options() {
    let config = |dims: Value| {
        Value::Map(
            [(
                "indexConfig".to_owned(),
                Value::Map(
                    [
                        ("vector.dimensions".to_owned(), dims),
                        (
                            "vector.similarity_function".to_owned(),
                            Value::String("COSINE".into()),
                        ),
                    ]
                    .into(),
                ),
            )]
            .into(),
        )
    };
    let rows = result(
        &["name", "options"],
        vec![
            vec![Value::String("a".into()), config(Value::Integer(8))],
            vec![Value::String("b".into()), config(Value::Null)],
            vec![Value::String("c".into()), Value::Null],
        ],
    );
    assert_eq!(declared_dimensions(&rows).unwrap(), [("a".to_owned(), 8)]);
    assert!(declared_dimensions(&result(&["name"], vec![])).is_err());

    let sample = result(
        &["dimensions", "count"],
        vec![
            vec![Value::Integer(3), Value::Integer(2)],
            vec![Value::Integer(4), Value::Integer(4)],
        ],
    );
    assert_eq!(sizes(&sample, "s").unwrap(), [(3, 2), (4, 4)]);
}

/// A writer store in memory with a vector index of 4 dimensions and vectors
/// of 4 and 3, safe mode on as the app's sessions have it.
fn vector_store() -> Session {
    let session = Session::open_writer(&RelateEngine, &Location::Memory, true).unwrap();
    for statement in [
        "CREATE VECTOR INDEX emb FOR (i:`My Item`) ON (i.vec) \
         OPTIONS {indexConfig: {`vector.dimensions`: 4, `vector.similarity_function`: 'cosine'}}",
        "UNWIND range(1, 3) AS i CREATE (:`My Item` {vec: vector([1.0, 2.0, 3.0, 4.0], 4, FLOAT32)})",
        "CREATE (:`My Item` {vec: vector([1.0, 2.0, 3.0], 3, FLOAT32)})",
        "CREATE INDEX ghost FOR (g:Ghost) ON (g.name)",
    ] {
        session
            .run(statement, Params::new(), RunOptions::default())
            .wait()
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    session
}

#[test]
fn vector_dimensions_are_read_from_the_store() {
    let session = vector_store();
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap();
    let vectors = vector_dimensions(&session, &catalog, RunOptions::default())
        .wait()
        .unwrap();
    assert_eq!(
        vectors,
        [VectorDimensions {
            index: "emb".into(),
            entity: EntityKind::Node,
            label: "My Item".into(),
            property: "vec".into(),
            declared: 4,
            found: vec![(3, 1), (4, 3)],
        }]
    );
    let findings = catalog_findings_with_vectors(&catalog, &FindingLimits::default(), &vectors);
    assert_eq!(
        kinds(&findings),
        [
            (FindingKind::IndexOnEmptyLabel, "ghost", "Ghost", Some(0)),
            (
                FindingKind::VectorDimensionMismatch,
                "emb",
                "My Item",
                Some(1)
            ),
        ]
    );
    // Every evidence statement runs under safe mode, as the Query tab runs it.
    for finding in &findings {
        let shown = session
            .run(
                finding.evidence.statement.clone(),
                finding.evidence.params.clone(),
                RunOptions::default(),
            )
            .wait()
            .unwrap_or_else(|err| panic!("{}: {err}", finding.evidence.statement));
        // The count of Ghost (0) is one row; so is the one 3-dimensional item.
        assert_eq!(shown.rows.len(), 1, "{}", finding.evidence.statement);
    }
}

#[test]
fn no_vector_index_reads_nothing() {
    let session = Session::open_writer(&RelateEngine, &Location::Memory, true).unwrap();
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap();
    let vectors = vector_dimensions(&session, &catalog, RunOptions::default())
        .wait()
        .unwrap();
    assert!(vectors.is_empty());
}

#[test]
fn catalog_state_gives_the_best_catalog() {
    let cold = bare(CatalogSource::Cold);
    let open = bare(CatalogSource::Open);
    assert_eq!(CatalogState::default(), CatalogState::NotRead);
    assert_eq!(CatalogState::NotRead.catalog(), None);
    assert_eq!(
        CatalogState::Cold(Box::new(cold.clone())).catalog(),
        Some(&cold)
    );
    let loaded = CatalogState::Loaded(Box::new(open.clone()));
    assert_eq!(loaded.catalog(), Some(&open));
    assert!(loaded.is_loaded());
    let failed = CatalogState::Failed {
        cold: Some(Box::new(cold.clone())),
        error: crate::session::SessionError::Cancelled,
    };
    assert_eq!(failed.catalog(), Some(&cold));
    assert_eq!(
        failed.error(),
        Some(&crate::session::SessionError::Cancelled)
    );
    let bare = CatalogState::Failed {
        cold: None,
        error: crate::session::SessionError::Closed,
    };
    assert_eq!(bare.catalog(), None);
}
