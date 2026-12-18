use super::super::{ElementId, Target, canvas::node_keys};
use super::*;
use crate::engine::RelateEngine;
use crate::query::ParamKind;
use crate::result::{Map, Value};
use crate::session::Location;

fn editor() -> (tempfile::TempDir, Session) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("checks");
    {
        let db = relate::Database::open_with(
            path.to_str().unwrap(),
            relate::OpenOptions::with_mode(relate::OpenMode::Writable),
        )
        .unwrap();
        let mut conn = db.connect().unwrap();
        for statement in [
            "CREATE CONSTRAINT code_unique FOR (b:Book) REQUIRE b.code IS UNIQUE",
            "CREATE CONSTRAINT title_required FOR (b:Book) REQUIRE b.title IS NOT NULL",
            "CREATE CONSTRAINT year_type FOR (b:Book) REQUIRE b.year IS :: INTEGER",
            "CREATE CONSTRAINT edition_key FOR (e:Edition) REQUIRE e.isbn IS NODE KEY",
            "CREATE (:Book {code: 7, title:'First', year:2026})",
        ] {
            conn.query(statement).unwrap();
        }
        drop(conn);
        db.checkpoint().unwrap();
    }
    let reader = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    (temp, reader.enter_edit().unwrap())
}

fn book(stage: &mut Stage, code: i64) -> ElementId {
    stage.create_node(
        vec!["Book".into()],
        Map::from([
            ("title".into(), Value::String("A book".into())),
            ("code".into(), Value::Integer(code)),
        ]),
    )
}

#[test]
fn matches_stored_and_pending_keys_and_never_commits_a_blocker() {
    let (_dir, session) = editor();
    let mut stage = Stage::new();
    book(&mut stage, 7);
    book(&mut stage, 9);
    book(&mut stage, 9);
    let options = RunOptions::default();
    let report = stage.validate(&session, options).wait().unwrap();
    assert!(report.blocked());
    assert_eq!(
        report
            .problems()
            .iter()
            .map(|p| p.index)
            .collect::<Vec<_>>(),
        [0, 2]
    );
    assert!(
        report
            .problems()
            .iter()
            .all(|p| p.rule == "code_unique" && !p.fix.is_empty())
    );
    let err = stage
        .commit(&session, false, options, Some(report), None)
        .wait()
        .unwrap_err();
    assert_eq!(err.index, Some(0));
    let rows = session
        .run("MATCH (b:Book) RETURN count(b)", Params::new(), options)
        .wait()
        .unwrap();
    assert_eq!(rows.rows, [[Value::Integer(1)]]);
}

#[test]
fn typed_create_and_validation_agree_on_required_catalog_keys() {
    let (_dir, session) = editor();
    let options = RunOptions::default();
    let catalog = catalog::Catalog::load(&session, options).wait().unwrap();
    let hints = node_keys("Book, Edition", Some(&catalog), None);
    assert!(hints["title"].required && hints["isbn"].required);
    assert!(!hints["code"].required && !hints["year"].required);
    assert_eq!(hints["code"].kind, Ok(ParamKind::Integer));

    let mut stage = Stage::new();
    let id = stage.create_node(vec!["Book".into(), "Edition".into()], Map::new());
    let report = stage.validate(&session, options).wait().unwrap();
    assert_eq!(report.revision(), stage.revision());
    let mut missing = report
        .problems()
        .iter()
        .map(|p| {
            assert!(p.blocking);
            (p.index, p.missing_property())
        })
        .collect::<Vec<_>>();
    missing.sort();
    assert_eq!(missing, [(0, Some("isbn")), (0, Some("title"))]);

    for key in ["isbn", "title"] {
        stage.push(Change::SetProperty {
            target: Target::Node(id),
            key: key.into(),
            value: Value::String("Test".into()),
        });
    }
    let corrected = stage.validate(&session, options).wait().unwrap();
    assert_eq!(corrected.revision(), stage.revision());
    assert!(corrected.problems().is_empty());
}

#[test]
fn required_fields_and_declared_types_use_the_proposed_properties() {
    let (_dir, session) = editor();
    let mut stage = Stage::new();
    let id = book(&mut stage, 8);
    let target = Target::Node(id);
    stage.push(Change::RemoveProperty {
        target,
        key: "title".into(),
    });
    stage.push(Change::SetProperty {
        target,
        key: "year".into(),
        value: Value::String("2026".into()),
    });
    let report = stage
        .validate(&session, RunOptions::default())
        .wait()
        .unwrap();
    assert!(report.blocked());
    assert!(report.problems().iter().all(|p| p.blocking));
    assert_eq!(
        report
            .problems()
            .iter()
            .map(|p| (p.index, p.rule.as_str()))
            .collect::<Vec<_>>(),
        [(1, "title_required"), (2, "year_type")]
    );
    assert!(stage.undo() && stage.undo());
    assert_eq!(stage.revision(), report.revision() + 2);
    assert!(
        stage
            .validate(&session, RunOptions::default())
            .wait()
            .unwrap()
            .problems()
            .is_empty()
    );
}

#[test]
fn reveal_problem_identifies_each_field_on_one_creation_and_rechecks_after_undo() {
    let (_dir, session) = editor();
    let mut stage = Stage::new();
    stage.create_node(
        vec!["Book".into()],
        Map::from([
            ("code".into(), Value::Integer(7)),
            ("year".into(), Value::Float(2026.0)),
        ]),
    );
    let check = |stage: &Stage| {
        let report = stage
            .validate(&session, RunOptions::default())
            .wait()
            .unwrap();
        assert_eq!(stage.revision(), report.revision());
        let mut markers = report
            .problems()
            .iter()
            .map(|problem| {
                assert_eq!(problem.index, 0);
                problem.review_marker()
            })
            .collect::<Vec<_>>();
        markers.sort();
        markers
    };
    let markers = check(&stage);
    assert_eq!(
        markers,
        [
            "Check code · INTEGER 7",
            "Check year · FLOAT 2026.0",
            "Missing required property · title"
        ]
    );
    stage.remove(0);
    assert!(check(&stage).is_empty());
    assert!(stage.undo());
    assert_eq!(check(&stage), markers);
}

#[test]
fn a_stored_value_released_before_the_next_create_is_available() {
    let (_dir, session) = editor();
    let mut stage = Stage::new();
    let opts = RunOptions::default();
    let rows = session
        .run("MATCH (b:Book) RETURN id(b) LIMIT 1", Params::new(), opts)
        .wait()
        .unwrap();
    let Value::Integer(id) = rows.rows[0][0] else {
        panic!("expected id")
    };
    stage.push(Change::SetProperty {
        target: Target::Node(ElementId::Stored(id)),
        key: "code".into(),
        value: Value::Integer(8),
    });
    book(&mut stage, 7);
    assert!(!stage.validate(&session, opts).wait().unwrap().blocked());
    assert_eq!(
        stage
            .commit(&session, false, opts, None, None)
            .wait()
            .unwrap()
            .len(),
        2
    );
}

fn ontology_problems(stage: &Stage, doc: &Document) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut graph = data::Overlay::new();
    data::replay(
        &mut graph,
        &stage.changes().cloned().collect::<Vec<_>>(),
        &mut problems,
    );
    rules::ontology(&graph, doc.model(), &mut problems);
    problems
}

#[test]
fn ontology_types_check_stored_keys_and_alternative_declarations() {
    use crate::result::Vector;

    let doc = Document::parse(
        r#"
schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.0.0
id: types
name: Property types
nodes:
  book:
    label: Book
    properties:
      display: {name: title, type: STRING, must_exist: true}
      code: {type: STRING}
      embedding: {type: VECTOR<FLOAT32>, dimension: 2}
      ratings: {type: LIST<INTEGER8>}
      extra: {type: ANY}
  edition:
    label: Edition
    properties:
      code: {type: INTEGER}
"#,
    )
    .unwrap();
    let mut stage = Stage::new();
    let id = stage.create_node(
        vec!["Book".into(), "Edition".into()],
        Map::from([
            ("title".into(), Value::String("Test".into())),
            ("code".into(), Value::Integer(42)),
            (
                "embedding".into(),
                Value::Vector(Vector::float32(&[1., 2.])),
            ),
            ("ratings".into(), Value::List(vec![Value::Integer(127)])),
            ("extra".into(), Value::Boolean(true)),
        ]),
    );
    assert!(ontology_problems(&stage, &doc).is_empty());
    for (key, value, expected) in [
        ("title", Value::Integer(5), "STRING"),
        ("code", Value::Boolean(false), "STRING or INTEGER"),
        (
            "embedding",
            Value::Vector(Vector::float32(&[1.])),
            "VECTOR<FLOAT32>",
        ),
        (
            "ratings",
            Value::List(vec![Value::Integer(128)]),
            "LIST<INTEGER8>",
        ),
    ] {
        let message = format!("{key} is {}.", value.type_name());
        stage.push(Change::SetProperty {
            target: Target::Node(id),
            key: key.into(),
            value,
        });
        let problems = ontology_problems(&stage, &doc);
        let [warning] = problems.as_slice() else {
            panic!("{problems:?}");
        };
        assert_eq!(warning.index, 1);
        assert!(!warning.blocking);
        assert_eq!(warning.rule, "Ontology");
        assert_eq!(warning.message, message);
        assert_eq!(
            warning.fix,
            format!("Use {expected} as declared in the ontology.")
        );
        assert!(stage.undo());
    }

    stage.push(Change::RemoveProperty {
        target: Target::Node(id),
        key: "title".into(),
    });
    let problems = ontology_problems(&stage, &doc);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].index, 1);
    assert_eq!(problems[0].missing_property(), Some("title"));
    assert!(!problems[0].blocking);
}

#[test]
fn required_properties_follow_the_matching_labels_and_endpoints() {
    let doc = Document::parse(
        r#"
schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.0.0
id: required
name: Required properties
nodes:
  person:
    label: Person
    properties:
      display: {name: name, type: STRING, must_exist: true}
      age: {type: INTEGER}
  member:
    label: Member
    properties:
      name: {type: STRING, must_exist: true}
      number: {type: INTEGER}
      email: {type: STRING, unique: true}
    constraints:
      required: {type: EXISTS, properties: [number]}
  other: {label: Other}
relationships:
  knows:
    type: KNOWS
    from: {node: person}
    to: {node: person}
    properties:
      date: {name: since, type: INTEGER}
    constraints:
      required: {type: EXISTS, properties: [date]}
"#,
    )
    .unwrap();
    assert!(node_keys("Person", None, Some(&doc))["name"].required);
    let hints = node_keys("Person, Member", None, Some(&doc));
    assert!(!hints.contains_key("display"));
    assert!(hints["name"].required && hints["number"].required);
    assert!(!hints["age"].required && !hints["email"].required);
    assert_eq!(hints["number"].kind, Ok(ParamKind::Integer));

    let check = |stage: &Stage| ontology_problems(stage, &doc);
    let mut stage = Stage::new();
    let a = stage.create_node(vec!["Person".into(), "Member".into()], Map::new());
    let b = stage.create_node(vec!["Other".into()], Map::new());
    let edge = stage.create_relationship(a, b, "KNOWS".into(), Map::new());
    stage.push(Change::AddLabel {
        id: b,
        label: "Person".into(),
    });
    stage.push(Change::AddLabel {
        id: a,
        label: "Other".into(),
    });
    let problems = check(&stage);
    assert!(problems.iter().all(|p| !p.blocking));
    assert_eq!(
        problems
            .iter()
            .map(|p| (p.index, p.missing_property()))
            .collect::<Vec<_>>(),
        [
            (0, Some("name")), // Required by both labels, reported once.
            (0, Some("number")),
            (3, Some("name")),
            (3, Some("since"))
        ]
    );
    stage.push(Change::SetProperty {
        target: Target::Node(a),
        key: "number".into(),
        value: Value::Integer(1),
    });
    for id in [a, b] {
        stage.push(Change::SetProperty {
            target: Target::Node(id),
            key: "name".into(),
            value: Value::String("Test".into()),
        });
    }
    stage.push(Change::SetProperty {
        target: Target::Relationship(edge),
        key: "since".into(),
        value: Value::Integer(2026),
    });
    assert!(check(&stage).is_empty());
    stage.push(Change::RemoveProperty {
        target: Target::Relationship(edge),
        key: "since".into(),
    });
    assert_eq!(check(&stage)[0].index, stage.len() - 1);
    stage.push(Change::DeleteRelationship { id: edge });
    assert!(check(&stage).is_empty());
    stage.create_relationship(b, a, "KNOWS".into(), Map::new());
    assert_eq!(check(&stage)[0].index, stage.len() - 1);
    stage.push(Change::DeleteNode {
        id: a,
        detach: true,
    });
    assert!(check(&stage).is_empty());

    // The same absent name and since on stored elements are unrelated to
    // an age edit or a label that neither definition requires.
    let id = ElementId::Stored(0);
    let old = data::Overlay::from([
        (
            Target::Node(id),
            data::Entity {
                owners: vec!["Person".into(), "Other".into()],
                labels: Some(1),
                added: [("Other".into(), 1)].into(),
                changed: [("age".into(), 0)].into(),
                ..Default::default()
            },
        ),
        (
            Target::Relationship(id),
            data::Entity {
                owners: vec!["KNOWS".into()],
                ends: Some((id, id)),
                ..Default::default()
            },
        ),
    ]);
    let mut problems = Vec::new();
    rules::ontology(&old, doc.model(), &mut problems);
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn approval_uses_the_exact_stage_and_warning_not_the_caption_or_sample() {
    let target = Target::Node(ElementId::Stored(1));
    let value = Value::String("長".repeat(4000));
    let changes = vec![Change::SetProperty {
        target,
        key: "age".into(),
        value: value.clone(),
    }];
    let mut graph = data::Overlay::from([(target, data::Entity::default())]);
    let mut problems = Vec::new();
    data::replay(&mut graph, &changes, &mut problems);
    problems.push(
        Problem::new(0, false, "Ontology", "age is STRING.", "Use INTEGER.")
            .with_value("age", &value),
    );
    let prior = Validation {
        worker: std::thread::current().id(),
        revision: 1,
        fields: data::reviewed_fields(graph, &changes),
        changes,
        problems,
    };
    let mut report = prior.clone();
    report.fields.get_mut(&target).unwrap().caption = "Updated caption".into();
    let Marker::Value { sample, .. } = &mut report.problems[0].marker else {
        panic!()
    };
    assert_eq!(sample, &"長".repeat(80));
    sample.clear();
    assert_ne!(
        prior.problems[0].review_marker(),
        report.problems[0].review_marker()
    );
    assert!(report.acknowledged_by(&prior));
    report.revision += 1;
    assert!(!report.acknowledged_by(&prior));
    report.revision -= 1;
    report.problems[0].marker = Marker::Missing("age".into());
    assert!(!report.acknowledged_by(&prior));
}

#[test]
fn replay_keeps_the_first_stored_value_when_detach_removes_the_edge() {
    let from = ElementId::Stored(1);
    let to = ElementId::Stored(2);
    let edge = Target::Relationship(ElementId::Stored(1));
    let mut graph = data::Overlay::from([
        (Target::Node(to), data::Entity::default()),
        (
            edge,
            data::Entity {
                ends: Some((from, to)),
                properties: Map::from([("since".into(), Value::Integer(1999))]),
                ..Default::default()
            },
        ),
    ]);
    let changes = [
        Change::SetProperty {
            target: edge,
            key: "since".into(),
            value: Value::Integer(2000),
        },
        Change::RemoveProperty {
            target: edge,
            key: "since".into(),
        },
        Change::DeleteNode {
            id: to,
            detach: true,
        },
    ];
    let mut problems = Vec::new();
    data::replay(&mut graph, &changes, &mut problems);
    assert!(problems.is_empty());
    let fields = data::reviewed_fields(graph, &changes);
    assert_eq!(fields[&edge].original["since"], Value::Integer(1999));
    assert_eq!(fields[&edge].last["since"], 1);
    assert!(fields[&edge].deleted);
}

#[test]
fn duplicate_requirements_are_reported_once_and_secondary_labels_supply_only_types() {
    let doc = Document::parse(
        r#"
schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.0.0
id: shared
nodes:
  person:
    labels:
      identifier: Person
      implied: [Human]
      optional: [Active]
    properties:
      name: {type: STRING, must_exist: true}
  member:
    label: Member
    properties:
      name: {type: STRING, must_exist: true}
"#,
    )
    .unwrap();
    let mut stage = Stage::new();
    stage.create_node(vec!["Person".into(), "Member".into()], Map::new());
    for label in ["Human", "Active"] {
        let id = stage.create_node(vec![label.into()], Map::new());
        stage.push(Change::RemoveProperty {
            target: Target::Node(id),
            key: "name".into(),
        });
    }
    let problems = ontology_problems(&stage, &doc);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].missing_property(), Some("name"));
    assert_eq!(problems[0].index, 0);
}

#[test]
fn relabelling_validates_incident_relationships_across_pages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hub");
    crate::engine::seed::build(
        &path,
        "hub.cypher",
        "CREATE (:Hub); MATCH (h:Hub) UNWIND range(1, 513) AS i CREATE (h)-[:LINK]->(:Leaf);",
        Some((
            "hub.yaml",
            r#"
schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.0.0
id: hub
nodes:
  hub: {label: Hub}
  leaf: {label: Leaf}
relationships:
  link:
    type: LINK
    from: {node: hub}
    to: {node: leaf}
"#,
        )),
    )
    .unwrap();
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path))
        .unwrap()
        .enter_edit()
        .unwrap();
    let mut stage = Stage::new();
    stage.push(Change::RemoveLabel {
        id: ElementId::Stored(0),
        label: "Hub".into(),
    });
    let report = stage
        .validate(&session, RunOptions::default())
        .wait()
        .unwrap();
    assert_eq!(report.problems().len(), 513);
    assert!(
        report
            .problems()
            .iter()
            .all(|p| p.index == 0 && p.message.contains("LINK"))
    );
}
