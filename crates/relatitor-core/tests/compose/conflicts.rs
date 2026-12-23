//! Review the disagreements in a whole composition before running any query.

use super::*;
use compose::FieldState::{Excluded, NoRecord, Omitted, OutOfScope, Supplied};
use compose::{ConflictKind, FieldState};

fn supplied(value: &str) -> FieldState {
    Supplied(vec![value.to_owned()])
}

#[test]
fn the_demo_has_two_disputes_and_neither_can_be_seen_without_the_coder() {
    let example = compose::Example::create().unwrap();
    let graph = compose(&example.plan);
    let [status, assignment] = graph.conflicts() else {
        panic!("one disputed property and one disputed assignment")
    };
    assert_eq!(status.caption, "Decision · D-17");
    assert_eq!(assignment.caption, "Task · T-42");
    let evidence = graph.conflict_evidence(0).unwrap();
    assert!(evidence.conflicted);
    assert_eq!(evidence.property, "status");
    assert_eq!(
        evidence.sources,
        [supplied("approved"), NoRecord, supplied("superseded")]
    );
    assert!(graph.conflict_evidence(2).is_none());

    // IDs in this store are assigned in batches by label, not by merge order.
    let session = graph.open().unwrap();
    let decision = node_id(&session, "MATCH (d:Decision) RETURN id(d) LIMIT 2");
    let task = node_id(&session, "MATCH (t:Task) RETURN id(t) LIMIT 2");
    let ada = node_id(&session, "MATCH (p:Person {id:7}) RETURN id(p) LIMIT 2");
    let bob = node_id(&session, "MATCH (p:Person {id:8}) RETURN id(p) LIMIT 2");
    assert_eq!(
        status.kind,
        ConflictKind::Node {
            id: decision,
            property: "status".into()
        }
    );
    assert_eq!(
        assignment.kind,
        ConflictKind::Targets {
            anchor: task,
            kind: "ASSIGNED_TO".into(),
            incoming: false
        }
    );
    // The researcher has a record for Ada but supplies no assignment.
    let evidence = graph.conflict_evidence(1).unwrap();
    assert_eq!(evidence.property, "ASSIGNED_TO");
    assert_eq!(
        evidence.sources,
        [
            supplied(&format!("Person · Ada (#{ada})")),
            NoRecord,
            supplied(&format!("Person · Bob (#{bob})"))
        ]
    );
    let mut busy = example.plan.clone();
    busy.sources[2].row.status = Status::WriterActive;
    let partial = compose(&busy);
    assert_eq!(partial.stores[2].exclusion(), Some(&Exclusion::Locked));
    assert!(partial.conflicts().is_empty());
    assert!(partial.conflict_evidence(0).is_none());
    assert_eq!(compose(&example.plan).conflicts(), graph.conflicts());
}

#[test]
fn an_edge_can_have_a_disputed_field_and_two_different_endpoint_disputes() {
    let dir = tempfile::tempdir().unwrap();
    let yaml = ONTOLOGY
        .replace("VERSION", "1.3.0")
        .replace("to: {node: person}", "to: {node: person, max_count: 1}");
    let make = |file: &str, script: &str| {
        let path = dir.path().join(file);
        support::builder::build(&path, file, script, Some((file, &yaml))).unwrap();
        path
    };
    let a = make(
        "a",
        "CREATE (t:Task {id:'T-42'}), (p:Person {id:7}), \
        (t)-[:ASSIGNED_TO {rank:1}]->(p), (t)-[:ASSIGNED_TO {rank:'1'}]->(p)",
    );
    let b = make(
        "b",
        "CREATE (:Task {id:'T-43'})-[:ASSIGNED_TO]->(:Person {id:7})",
    );
    let c = make(
        "c",
        "CREATE (:Task {id:'T-42'})-[:ASSIGNED_TO]->(:Person {id:8})",
    );
    let d = make(
        "d",
        "CREATE (:Task {id:'T-42'})-[:ASSIGNED_TO]->(:Person {id:7})",
    );
    let e = make("e", "CREATE (:Task {id:'T-42'}), (:Person {id:7})");
    let f = make(
        "f",
        "CREATE (:Task {id:'T-42'})-[:ASSIGNED_TO]->(:Person {id:7})",
    );
    let h = make(
        "h",
        "CREATE (:Task {id:'T-42'})-[:ASSIGNED_TO]->(:Person {id:9})",
    );
    let mut selection = plan(&[&a, &b, &c, &d, &e, &f, &a, &h]);
    // F holds the assignment, but only the task was selected.
    selection.sources[5].labels.insert("Task".into());
    let graph = compose(&selection);
    let session = graph.open().unwrap();
    let task = node_id(&session, "MATCH (t:Task {id:'T-42'}) RETURN id(t) LIMIT 2");
    let person = node_id(&session, "MATCH (p:Person {id:7}) RETURN id(p) LIMIT 2");
    assert_eq!(graph.conflicts().len(), 3);
    let sources = |kind| {
        let i = graph
            .conflicts()
            .iter()
            .position(|c| c.kind == kind)
            .unwrap();
        let evidence = graph.conflict_evidence(i).unwrap();
        assert!(evidence.conflicted);
        evidence.sources
    };
    let ranks = sources(ConflictKind::Relationship {
        start: task,
        kind: "ASSIGNED_TO".into(),
        end: person,
        property: "rank".into(),
    });
    assert_eq!(
        ranks,
        [
            Supplied(vec!["Integer(1)".into(), r#"String("1")"#.into()]),
            NoRecord,
            NoRecord,
            Omitted,
            NoRecord,
            OutOfScope,
            Excluded,
            NoRecord
        ]
    );
    let starts = sources(ConflictKind::Targets {
        anchor: person,
        kind: "ASSIGNED_TO".into(),
        incoming: true,
    });
    let targets = sources(ConflictKind::Targets {
        anchor: task,
        kind: "ASSIGNED_TO".into(),
        incoming: false,
    });
    // D holds the same assignment as A. E holds both endpoints but no edge.
    assert_eq!(starts[0], starts[3]);
    assert_eq!(targets[0], targets[3]);
    assert_eq!(starts[2], NoRecord);
    assert_eq!(targets[1], NoRecord);
    assert_eq!(starts[7], NoRecord);
    for values in [&starts, &targets] {
        assert_eq!(&values[4..7], [Omitted, OutOfScope, Excluded]);
    }
    for (source, label) in [
        (&starts[0], "Task · T-42"),
        (&starts[1], "Task · T-43"),
        (&targets[0], "Person · 7"),
        (&targets[2], "Person · 8"),
        (&targets[7], "Person · 9"),
    ] {
        assert!(
            matches!(source, Supplied(values) if values.len() == 1 && values[0].contains(label))
        );
    }
}

#[test]
fn repeated_captions_and_large_lists_keep_one_item_per_disputed_field_in_stable_order() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "UNWIND range(1,256) AS i CREATE (:Person {id:i, name:'Same', rank:1, level:1})",
    );
    let b = store(
        dir.path(),
        "b",
        "1.3.0",
        "UNWIND range(1,256) AS i CREATE (:Person {id:i, name:' same ', rank:2, level:3})",
    );
    let selection = plan(&[&a, &b]);
    let graph = compose(&selection);
    assert_eq!(graph.conflicts().len(), 512);
    assert_eq!(graph.conflicts(), compose(&selection).conflicts());
    let mut seen = BTreeSet::new();
    for (index, conflict) in graph.conflicts().iter().enumerate() {
        let ConflictKind::Node { id, property } = &conflict.kind else {
            panic!("expected node field")
        };
        assert!(seen.insert((*id, property)));
        let evidence = graph.conflict_evidence(index).unwrap();
        assert_eq!(&evidence.property, property);
        let second = match property.as_str() {
            "rank" => "2",
            "level" => "3",
            other => panic!("unexpected conflict in {other}"),
        };
        assert_eq!(evidence.sources, [supplied("1"), supplied(second)]);
    }
}
