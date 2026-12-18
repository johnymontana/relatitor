//! Content comparison (#80) reads independent real snapshots. No fixture
//! here relies on the same label or property spelling in both databases.

use relate::Database;
use relatitor_core::fleet::{
    Registry, Row, Sources, Status,
    content::{self, Coverage, Group, Mapping, Mode, Report},
};
use relatitor_core::session::{CancelToken, SessionError};
use std::path::Path;

fn store(path: &Path, query: &str) {
    let db = Database::open(path.to_str().unwrap()).unwrap();
    db.connect().unwrap().query(query).unwrap();
    db.checkpoint().unwrap();
}

fn fixtures() -> (tempfile::TempDir, Vec<Row>) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    store(
        &root.join("a"),
        "CREATE (a:Person {name:' Alice  Ann ',age:40,vec:[1.0,0.0]}),(b:Person {name:'Bob',age:30,vec:[0.0,1.0]}),(c:Person {name:' bob ',age:30,vec:[0.0,1.0]}),(d:Person {name:'Chris',vec:[1.0,1.0]}),(a)-[:KNOWS]->(b),(d)-[:KNOWS]->(a)",
    );
    store(
        &root.join("b"),
        "CREATE (a:Customer {fullName:'alice ANN',years:40,embedding:[0.0,1.0]}),(b:Customer {fullName:'BOB',years:'30',embedding:[0.0,1.0]}),(d:Customer {fullName:'Dana',years:30,embedding:[0.0,0.0,1.0]}),(a)-[:KNOWS]->(b),(b)-[:KNOWS]->(a)",
    );
    store(
        &root.join("c"),
        "CREATE (:Person {name:'Alice Ann',age:40,vec:[1.0,0.0,0.0]})",
    );
    let snapshot = Registry::default().scan(&Sources {
        watched_folders: vec![root.into()],
        ..Sources::default()
    });
    assert_eq!(snapshot.rows.len(), 3);
    (tmp, snapshot.rows)
}

fn run(rows: &[Row], mode: Mode) -> Report {
    let mappings = rows
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let (label, name, age, vector) = if i == 1 {
                ("Customer", "fullName", "years", "embedding")
            } else {
                ("Person", "name", "age", "vec")
            };
            Ok(Mapping {
                label: label.into(),
                name: name.into(),
                property: if mode == Mode::Vectors {
                    vector.into()
                } else {
                    age.into()
                },
                unobserved: vec![],
            })
        })
        .collect();
    let report = content::compare(rows, mappings, mode, None, &CancelToken::new()).unwrap();
    for col in &report.columns {
        if let Err(error) = &col.facts {
            panic!("{}: {error:?} · {:?}", col.name, col.queries);
        }
        assert_eq!(
            col.queries.len(),
            if mode == Mode::Relationships { 3 } else { 2 }
        );
        assert_eq!(
            col.queries[0].statement,
            "CALL db.schema.nodeTypeProperties()"
        );
        for query in &col.queries[1..] {
            assert!(query.statement.contains("[$name]"));
            assert!(query.params.contains_key("name"));
            assert!(query.params.contains_key("limit"));
        }
    }
    report
}

#[test]
fn normalized_shared_and_unique_names_duplicates_and_matrix() {
    let (_tmp, rows) = fixtures();
    let report = run(&rows, Mode::Names);
    let score = report.matrix[0][1].unwrap();
    assert_eq!((score.shared, score.union, score.percent), (2, 4, 50.));
    for (i, row) in report.matrix.iter().enumerate() {
        for (j, value) in row.iter().enumerate() {
            assert_eq!(value, &report.matrix[j][i]);
        }
        assert_eq!(row[i].unwrap().percent, 100.);
    }
    let details = report.details(0, 1);
    let groups = details
        .iter()
        .map(|r| (r.key.as_str(), r.group))
        .collect::<Vec<_>>();
    assert_eq!(
        groups,
        [
            ("alice ann", Group::Shared),
            ("bob", Group::Shared),
            ("chris", Group::LeftOnly),
            ("dana", Group::RightOnly)
        ]
    );
    assert_eq!(
        report.columns[0].facts.as_ref().unwrap().profile.duplicates["bob"],
        2
    );
}

#[test]
fn directed_triples_and_typed_distributions_are_distinct() {
    let (_tmp, rows) = fixtures();
    let report = run(&rows, Mode::Relationships);
    let score = report.matrix[0][1].unwrap();
    assert_eq!((score.shared, score.union), (1, 3));
    let details = report.details(0, 1);
    assert!(
        details
            .iter()
            .any(|r| r.key.contains("KNOWS") && r.group == Group::Shared)
    );
    let values = run(&rows, Mode::Values).details(0, 1);
    assert_eq!(values.len(), 4);
    let thirty = values.iter().find(|r| r.key == "INTEGER · 30").unwrap();
    assert_eq!(thirty.left, "2 · 50.0%");
    assert_eq!(thirty.right, "1 · 33.3%");
    assert!(
        values
            .iter()
            .any(|r| r.key == "STRING · 30" && r.group == Group::RightOnly)
    );
}

#[test]
fn vectors_compare_unambiguous_names_and_report_dimension_and_sparsity() {
    let (_tmp, rows) = fixtures();
    let report = run(&rows, Mode::Vectors);
    let profile = &report.columns[0].facts.as_ref().unwrap().profile;
    assert_eq!(profile.dimensions[&2], 4);
    assert_eq!(profile.sparsity(), Some(3. / 8.));
    assert_eq!(report.matrix[0][1].unwrap().percent, 50.);
    assert_eq!(report.matrix[0][1].unwrap().shared, 1);
    assert_eq!(report.coverage(0, 1).label(), "1 · 50.0%");
    assert!(report.matrix[0][2].is_none());
    assert_eq!(report.coverage(0, 2), Coverage::NoComparablePairs);
    let details = report.details(0, 1);
    assert_eq!(details[0].similarity, Some(0.5));
    assert_eq!(details[1].note, "Duplicate name");
    assert_eq!(report.details(0, 2)[0].note, "Different dimensions");
}

#[test]
fn zero_direction_has_identity_and_no_cross_store_vector_score() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["a", "b"] {
        store(
            &tmp.path().join(name),
            "CREATE (:Person {name:'Alice',vec:[0.0,0.0]})",
        );
    }
    let rows = Registry::default()
        .scan(&Sources {
            watched_folders: vec![tmp.path().into()],
            ..Sources::default()
        })
        .rows;
    let mapping = Mapping {
        label: "Person".into(),
        name: "name".into(),
        property: "vec".into(),
        unobserved: vec![],
    };
    let report = content::compare(
        &rows,
        vec![Ok(mapping); 2],
        Mode::Vectors,
        None,
        &CancelToken::new(),
    )
    .unwrap();
    let identity = report.matrix[0][0].unwrap();
    assert_eq!(
        (identity.percent, identity.shared, identity.union),
        (100., 0, 1)
    );
    assert!(report.matrix[0][1].is_none());
    assert_eq!(report.coverage(0, 0), Coverage::NoEligibleVectors);
    assert_eq!(report.coverage(0, 1), Coverage::NoComparablePairs);
    let details = report.details(0, 1);
    assert_eq!(details[0].left, "Zero vector");
    assert_eq!(details[0].note, "No direction");
}

#[test]
fn readable_stores_keep_positions_and_only_recheck_reviewed_mappings() {
    let (_temp, rows) = fixtures();
    let mapping = Ok(Mapping {
        label: "Person".into(),
        name: "name".into(),
        property: String::new(),
        unobserved: vec![],
    });
    // The schema review saw a writer at B. It has gone by the time
    // the workers start. A stale table must not promote B to a reader.
    let unavailable = Err(SessionError::Locked {
        path: rows[1].path.clone(),
    });
    let run = |mappings| content::compare(&rows, mappings, Mode::Names, None, &CancelToken::new());
    let reviewed = vec![mapping.clone(), unavailable.clone(), mapping.clone()];
    let report = run(reviewed.clone()).unwrap();
    assert_eq!(report.matrix[0][2].unwrap().shared, 1);
    assert!(report.matrix[1].iter().all(Option::is_none));
    assert_eq!(
        report.columns[1].facts.as_ref().err(),
        unavailable.as_ref().err()
    );
    for (i, column) in report.columns.iter().enumerate() {
        assert_eq!(column.path, rows[i].path);
        assert_eq!(column.queries.len(), if i == 1 { 0 } else { 2 });
    }
    // C acquires a writer after review. Its lease must be checked even
    // though the snapshot supplied to compare still lists it as idle.
    let _writer = Database::open(rows[2].path.to_str().unwrap()).unwrap();
    let report = run(reviewed).unwrap();
    assert_eq!(report.columns[0].queries.len(), 2);
    for column in &report.columns[1..] {
        assert!(matches!(column.facts, Err(SessionError::Locked { .. })));
        assert!(column.queries.is_empty());
    }
    let error = run(vec![mapping, unavailable, Err(SessionError::Cancelled)])
        .err()
        .unwrap();
    assert_eq!(error, content::RECOVERY);
}

#[test]
fn paging_and_unavailable_columns() {
    let tmp = tempfile::tempdir().unwrap();
    store(
        &tmp.path().join("a"),
        "UNWIND range(1, 620) AS x CREATE (:Person {name:toString(x)})",
    );
    store(&tmp.path().join("b"), "CREATE (:Person {name:'a'})");
    let mut rows = Registry::default()
        .scan(&Sources {
            watched_folders: vec![tmp.path().into()],
            ..Sources::default()
        })
        .rows;
    rows[1].status = Status::WriterActive;
    let mapping = Mapping {
        label: "Person".into(),
        name: "name".into(),
        property: String::new(),
        unobserved: vec![],
    };
    let report = content::compare(
        &rows,
        vec![Ok(mapping); 2],
        Mode::Names,
        None,
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(report.columns[0].queries.len(), 3);
    assert_eq!(report.matrix[0][0].unwrap().shared, 620);
    assert!(report.columns[1].queries.is_empty());
    assert!(report.matrix[1][0].is_none());
    assert_eq!(report.coverage(1, 0), Coverage::Unavailable);
    assert_eq!(report.coverage(1, 1), Coverage::Unavailable);
    assert_eq!(report.coverage(1, usize::MAX), Coverage::InvalidPair);
    assert!(
        matches!(report.pair_facts(1,0),Err(content::PairError::Unavailable(SessionError::Locked{path})) if path==&rows[1].path)
    );
}

#[test]
fn vector_pairs_distinguish_unmatched_names_from_unusable_matches() {
    let tmp = tempfile::tempdir().unwrap();
    store(
        &tmp.path().join("a"),
        "CREATE (:Person {name:'Ada',vec:[1.0]})",
    );
    store(
        &tmp.path().join("b"),
        "CREATE (:Customer {fullName:'Ben',embedding:[1.0]})",
    );
    let rows = Registry::default()
        .scan(&Sources {
            watched_folders: vec![tmp.path().into()],
            ..Default::default()
        })
        .rows;
    let report = run(&rows, Mode::Vectors);
    for (i, j) in [(0, 1), (1, 0)] {
        assert_eq!(report.coverage(i, j), Coverage::NoMatchedNames);
        assert!(report.matrix[i][j].is_none());
    }
}
