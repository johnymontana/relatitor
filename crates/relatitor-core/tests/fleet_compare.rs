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
    let deadline = Instant::now() + Duration::from_secs(30);
    while result.busy() {
        assert!(Instant::now() < deadline, "comparison did not finish");
        if !result.poll() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    result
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
    assert!(forward.columns().iter().all(|c| c.state == State::Ready));
    let author = Metric::Label("Author".into(), None);
    let index = Metric::Index("author_name".into());
    assert_eq!(
        find(&forward),
        [
            (author.clone(), Some(Difference::Extra)),
            (index.clone(), Some(Difference::Extra))
        ]
    );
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
    assert!(same.columns().iter().all(|c| c.state == State::Ready));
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
    assert_eq!(columns[0].state, State::Locked);
    assert!(matches!(columns[1].state, State::Failed(_)));
    assert!(matches!(columns[2].state, State::Failed(_)));
    assert_eq!(result.reference(), Some(3));
    assert_eq!(columns[4].state, State::Ready);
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
    assert_eq!(result.columns()[1].state, State::Locked);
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
