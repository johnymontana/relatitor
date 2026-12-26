//! Fleet comparison (#79) through the real read-only session path.

use std::path::Path;
use std::time::{Duration, Instant};

use relate::Database;
use relatitor_core::fleet::compare::{Comparison, Difference, Filter, Metric, Section, State};
use relatitor_core::fleet::{Registry, Row, Sources, Status};

fn make(path: &Path, statements: &[&str]) {
    let db = Database::open(path.to_str().unwrap()).unwrap();
    for query in statements {
        db.connect().unwrap().query(query).unwrap();
    }
    db.checkpoint().unwrap();
}

fn rows(path: &Path) -> Vec<Row> {
    let snapshot = Registry::default().scan(&Sources {
        watched_folders: vec![path.to_owned()],
        ..Sources::default()
    });
    assert!(snapshot.issues.is_empty(), "{:?}", snapshot.issues);
    snapshot.rows
}

fn compare(rows: &[Row], settings: Option<&Path>) -> Comparison {
    let mut result = Comparison::start(rows, settings).unwrap();
    finish(&mut result);
    result
}

fn finish(result: &mut Comparison) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while result.busy() {
        assert!(Instant::now() < deadline, "comparison did not finish");
        if !result.poll() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn one_label_and_one_index_are_two_differences() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    make(&root.join("a"), &["CREATE (:Person {name:'Ada'})"]);
    make(
        &root.join("b"),
        &[
            "CREATE (:Person:Author {name:'Ada'})",
            "CREATE INDEX author_name FOR (n:Author) ON (n.name)",
        ],
    );
    let mut targets = rows(root);
    let find = |comparison: &Comparison| {
        comparison
            .rows()
            .iter()
            .filter(|r| r.differs())
            .map(|r| (r.metric.clone(), r.cells[1].difference))
            .collect::<Vec<_>>()
    };
    let forward = compare(&targets, None);
    assert!(forward.columns().iter().all(|c| c.state.ready()));
    let author = Metric::Label("Author".into(), None);
    let index = Metric::Index("author_name".into());
    assert_eq!(
        find(&forward),
        [
            (author.clone(), Some(Difference::Extra)),
            (index.clone(), Some(Difference::Extra))
        ]
    );
    // Feed the same observations to the browser matrix. Verify the actual
    // desktop snapshot, including the index whose definition is on B only.
    let portable = |id, labels, indexes| {
        Some(
            serde_json::from_value(serde_json::json!({
                "source":{"id":id,"generation":1},
                "labels":{"observedAt":1,"coverage":"exact","value":labels},
                "indexes":{"observedAt":1,"coverage":"exact","value":indexes}
            }))
            .unwrap(),
        )
    };
    let browser=relatitor_core::viewer::catalog::schema::align(&[
        portable(1,serde_json::json!([{"name":"Person","count":1}]),serde_json::json!([])),
        portable(2,serde_json::json!([{"name":"Person","count":1},{"name":"Author","count":1}]),serde_json::json!([{
            "name":"author_name","kind":"Range","entity":"node","owners":["Author"],"properties":["name"]
        }]))
    ],None).unwrap();
    let report = serde_json::to_value(browser).unwrap();
    for (metric, difference) in find(&forward) {
        let row = report["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["title"] == metric.title())
            .unwrap();
        assert_eq!(row["cells"][1]["difference"], difference.unwrap().word());
    }
    for section in [Section::Labels, Section::Catalog] {
        let filter = Filter {
            section,
            differences: true,
        };
        assert_eq!(
            forward.rows().iter().filter(|r| filter.includes(r)).count(),
            1
        );
    }
    targets.reverse();
    let reverse = compare(&targets, None);
    assert_eq!(
        find(&reverse),
        [
            (author, Some(Difference::Missing)),
            (index, Some(Difference::Missing))
        ]
    );
    let same = compare(&[targets[0].clone(), targets[0].clone()], None);
    assert!(same.columns().iter().all(|c| c.state.ready()));
    assert!(find(&same).is_empty());
    assert!(Comparison::start(&targets[..1], None).is_err());
    assert!(Comparison::start(&vec![targets[0].clone(); 9], None).is_err());
}

#[test]
fn counts_types_and_catalog_definitions_are_distinct() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    make(
        &root.join("a"),
        &[
            "CREATE (p:Person {id:1, age:38, name:'Ada'})-[:KNOWS]->(p)",
            "CREATE INDEX profile FOR (n:Person) ON (n.name)",
            "CREATE CONSTRAINT person_id FOR (p:Person) REQUIRE p.id IS UNIQUE",
        ],
    );
    make(
        &root.join("b"),
        &[
            "CREATE (p:Person {id:1, age:'38'})-[:KNOWS]->(q:Person {id:2, age:'42'})-[:KNOWS]->(p)",
            "CREATE INDEX profile FOR (n:Person) ON (n.age)",
            "CREATE CONSTRAINT person_id FOR (p:Person) REQUIRE p.id IS UNIQUE",
        ],
    );
    let result = compare(&rows(root), None);
    let diff = |metric| {
        result
            .rows()
            .iter()
            .find(|r| r.metric == metric)
            .unwrap()
            .cells[1]
            .difference
    };
    for metric in [
        Metric::Nodes,
        Metric::Relationships,
        Metric::Label("Person".into(), None),
        Metric::RelationshipType("KNOWS".into()),
    ] {
        assert_eq!(diff(metric), Some(Difference::Count));
    }
    assert_eq!(
        diff(Metric::Label("Person".into(), Some("age".into()))),
        Some(Difference::Type)
    );
    assert_eq!(
        diff(Metric::Index("profile".into())),
        Some(Difference::Type)
    );
    assert_eq!(diff(Metric::Constraint("person_id".into())), None);
}

#[test]
fn locked_gone_and_excluded_columns_do_not_create_false_differences() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for path in ["a", "b", "c", "d", "e"] {
        make(&root.join(path), &["CREATE (:Person)"]);
    }
    let mut targets = rows(root);
    targets[0].status = Status::WriterActive;
    std::fs::rename(root.join("b"), root.join("moved")).unwrap();
    let settings = targets[2].path.clone();
    let result = compare(&targets, Some(&settings));
    let columns = result.columns();
    assert!(columns[0].state.locked());
    assert!(matches!(columns[1].state, State::Failed(_)));
    assert!(matches!(columns[2].state, State::Failed(_)));
    assert_eq!(result.reference(), Some(3));
    assert!(columns[4].state.ready());
    assert_eq!(result.rows()[0].cells[0].value, "1");
    assert!(result.rows().iter().all(|row| !row.differs()));
}

#[test]
fn writer_that_started_after_discovery_and_settings_alias_are_excluded() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let settings = root.join("settings.rl");
    let other = root.join("other.rl");
    let writer = root.join("writer");
    for path in [&settings, &other, &writer] {
        make(path, &["CREATE (:Person)"]);
    }
    let sources = Sources {
        settings_path: Some(settings.clone()),
        watched_folders: vec![root.into()],
        ..Sources::default()
    };
    let targets = Registry::default().scan(&sources).rows;
    assert_eq!(targets.len(), 2);
    std::fs::rename(&other, root.join("moved")).unwrap();
    std::fs::hard_link(&settings, &other).unwrap();
    let _writer = Database::open(writer.to_str().unwrap()).unwrap();
    assert_eq!(Registry::default().scan(&sources).rows.len(), 1);
    let result = compare(&targets, Some(&settings));
    assert!(matches!(result.columns()[0].state, State::Failed(_)));
    assert!(result.columns()[1].state.locked());
    assert!(result.reference().is_none());
}

#[test]
fn declared_property_constraint_types_on_empty_labels() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    make(
        &root.join("a"),
        &["CREATE CONSTRAINT expected_year FOR (b:Book) REQUIRE b.year IS :: INTEGER"],
    );
    make(
        &root.join("b"),
        &["CREATE CONSTRAINT expected_year FOR (b:Book) REQUIRE b.year IS :: STRING"],
    );
    let compared = compare(&rows(root), None);
    let field = compared
        .rows()
        .iter()
        .find(|r| r.metric == Metric::Constraint("expected_year".into()))
        .unwrap();
    assert_eq!(field.cells[1].difference, Some(Difference::Type));
    assert!(field.cells[0].value.to_uppercase().contains("INTEGER"));
    assert!(field.cells[1].value.to_uppercase().contains("STRING"));
}

#[test]
fn replacement_cannot_inherit_a_reviewed_schema_or_content_mapping() {
    use relatitor_core::fleet::content::{self, Mapping, Mode};
    use relatitor_core::session::{CancelToken, SessionError};
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.rl", "b.rl", "c.rl"] {
        make(&dir.path().join(name), &["CREATE (:Person {name:'Ada'})"]);
    }
    let targets = rows(dir.path());
    let mut original = compare(&targets, None);
    let mappings = vec![
        Ok(Mapping {
            label: "Person".into(),
            name: "name".into(),
            ..Default::default()
        });
        3
    ];
    let reviewed = original.reviewed(&targets, mappings).unwrap();
    let path = &targets[1].path;
    let moved = dir.path().join("original");
    std::fs::rename(path, &moved).unwrap();
    // Neither a matching path nor identical contents establish identity.
    std::fs::copy(&moved, path).unwrap();
    let current = compare(&targets, None);
    assert!(matches!(
        current.columns()[1].readable_catalog(),
        Some(Err(SessionError::Unsupported { .. }))
    ));
    assert!(current.columns()[0].state.ready());
    assert!(current.columns()[2].state.ready());

    original.retry(1, &targets[1], None).unwrap();
    finish(&mut original);
    assert!(matches!(
        original.columns()[1].state,
        State::Failed(SessionError::Unsupported { .. })
    ));
    let report =
        content::compare_reviewed(reviewed, Mode::Names, None, &CancelToken::new()).unwrap();
    assert!(report.columns[1].facts.is_err());
    assert!(report.matrix[0][1].is_none());
    assert_eq!(report.matrix[0][2].unwrap().shared, 1);
}

#[test]
fn retry_rechecks_the_lease_and_keeps_completed_peers() {
    use relatitor_core::fleet::content::{self, Mapping, Mode};
    use relatitor_core::session::{CancelToken, SessionError};
    let dir = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c"] {
        make(&dir.path().join(name), &["CREATE (:Person {name:'Ada'})"]);
    }
    let mut targets = rows(dir.path());
    let writer = Database::open(targets[0].path.to_str().unwrap()).unwrap();
    targets[0].status = Status::WriterActive;
    let mut comparison = compare(&targets, None);
    assert!(comparison.columns()[0].state.locked());
    comparison.retry(0, &targets[0], None).unwrap();
    finish(&mut comparison);
    assert!(comparison.columns()[0].state.locked());
    drop(writer);
    comparison.retry(0, &targets[0], None).unwrap();
    finish(&mut comparison);
    assert_eq!(comparison.reference(), Some(0));
    let mappings = vec![
        Ok(Mapping {
            label: "Person".into(),
            name: "name".into(),
            ..Default::default()
        });
        3
    ];
    let reviewed = comparison.reviewed(&targets, mappings.clone()).unwrap();
    let report =
        content::compare_reviewed(reviewed, Mode::Names, None, &CancelToken::new()).unwrap();
    assert_eq!(report.matrix[0][1].unwrap().shared, 1);
    assert_eq!(targets[0].status, Status::WriterActive);

    let reviewed = comparison.reviewed(&targets, mappings).unwrap();
    let writer = Database::open(targets[0].path.to_str().unwrap()).unwrap();
    let report =
        content::compare_reviewed(reviewed, Mode::Names, None, &CancelToken::new()).unwrap();
    assert!(matches!(
        report.columns[0].facts,
        Err(SessionError::Locked { .. })
    ));
    assert_eq!(report.matrix[1][2].unwrap().shared, 1);
    drop(writer);

    comparison.retry(0, &targets[0], None).unwrap();
    assert!(comparison.columns()[0].readable_catalog().is_none());
    comparison.stop();
    assert_eq!(
        comparison.columns()[0].readable_catalog(),
        Some(Err(SessionError::Cancelled))
    );
    assert_eq!(comparison.reference(), Some(1));
    assert!(comparison.columns()[2].state.ready());

    comparison
        .retry(0, &targets[0], Some(&targets[0].path))
        .unwrap();
    finish(&mut comparison);
    assert!(matches!(
        comparison.columns()[0].state,
        State::Failed(SessionError::Unsupported { .. })
    ));
    assert!(comparison.columns()[0].catalog().is_some());
    assert_eq!(comparison.reference(), Some(1));
}
