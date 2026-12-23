//! Support for individual fields belongs to the open composition, even
//! when the stored record has exactly the same provenance as another.

use super::*;
use compose::FieldState::{Excluded, NoRecord, Omitted, OutOfScope, Supplied};
use compose::{FieldEvidence, FieldState};
use relatitor_core::session::Location;

fn supplied(value: &str) -> FieldState {
    Supplied(vec![value.to_owned()])
}

fn field(property: &str, conflicted: bool, sources: impl Into<Vec<FieldState>>) -> FieldEvidence {
    FieldEvidence {
        property: property.into(),
        conflicted,
        sources: sources.into(),
    }
}

#[test]
fn agreement_on_the_record_is_distinct_from_support_for_the_status() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "planner",
        "1.3.0",
        "CREATE (:Decision {id:'D-17', status:'approved'}), (:Decision {id:'D-18', status:'approved'}), \
         (:Decision {id:'D-19', status:'approved'}), (:Decision {id:'D-20', status:'approved'})",
    );
    let b = store(
        dir.path(),
        "researcher",
        "1.2.0",
        "CREATE (:Decision {id:'D-17'}), (:Decision {id:'D-18', status:'approved'}), \
         (:Decision {id:'D-19'}), (:Decision {id:'D-20', status:'approved'})",
    );
    let c = store(
        dir.path(),
        "coder",
        "1.2.0",
        "CREATE (:Decision {id:'D-17'}), (:Decision {id:'D-18', status:'superseded'}), \
         (:Decision {id:'D-19', status:'superseded'}), (:Decision {id:'D-20', status:'approved'})",
    );
    let mut selection = plan(&[&a, &b, &c]);
    for quorum in [None, Some(2)] {
        selection.quorum = quorum;
        let graph = compose(&selection);
        let session = graph.open().unwrap();
        let decisions = rows(
            &session,
            "MATCH (d:Decision) RETURN d ORDER BY d.id LIMIT 5",
        );
        let yes = || supplied("approved");
        let no = || supplied("superseded");
        let expected = [
            ("D-17", false, [yes(), Omitted, Omitted]),
            ("D-18", true, [yes(), yes(), no()]),
            ("D-19", true, [yes(), Omitted, no()]),
            ("D-20", false, [yes(), yes(), yes()]),
        ];
        assert_eq!(decisions.len(), expected.len());
        for (row, (id, disputed, statuses)) in decisions.iter().zip(expected) {
            let [Value::Node(node)] = row.as_slice() else {
                panic!("expected a decision")
            };
            assert_eq!(node.properties["id"], text(id));
            assert_eq!(node.properties["rt_sources"], letters(&["A", "B", "C"]));
            let status = if disputed { "contradicted" } else { "agreed" };
            assert_eq!(node.properties["rt_status"], text(status));
            assert_eq!(
                graph.node_fields(node),
                [
                    field("id", false, vec![supplied(id); 3]),
                    field("status", disputed, statuses),
                ],
                "{id} at quorum {quorum:?}"
            );
        }
    }
}

#[test]
fn coverage_keeps_original_positions_through_exclusions_and_label_filters() {
    let dir = tempfile::tempdir().unwrap();
    let make = |file, script| store(dir.path(), file, "1.3.0", script);
    let approved = "CREATE (:Decision {id:'D-17', status:'approved'})";
    let a = make("a", approved);
    let c = make("c", "CREATE (:Decision {id:'D-17', note:''})");
    let d = make("d", "CREATE (:Decision {id:'other'})");
    let e = make(
        "e",
        "CREATE (:Decision {id:'D-17', status:'hidden'}), (:Person {id:7})",
    );
    let f = make("f", approved);
    let g = make("g", "CREATE (:Person {id:7})");
    let h = make("h", approved);
    let mut selection = plan(&[&a, &a, &c, &d, &e, &f, &g, &h]);
    selection.sources[4].labels.insert("Person".into());
    selection.sources[5].row.status = Status::WriterActive;
    let graph = compose(&selection);
    assert_eq!(
        graph.stores[1].exclusion(),
        Some(&Exclusion::SameFile { first: "A".into() })
    );
    assert_eq!(graph.stores[5].exclusion(), Some(&Exclusion::Locked));
    let result = rows(
        &graph.open().unwrap(),
        "MATCH (d:Decision {id:'D-17'}) RETURN d LIMIT 2",
    );
    assert_eq!(result.len(), 1);
    let [Value::Node(node)] = result[0].as_slice() else {
        panic!("expected D-17")
    };
    assert_eq!(node.properties["rt_sources"], letters(&["A", "C", "H"]));
    let evidence = graph.node_fields(node);
    let note = evidence.iter().find(|f| f.property == "note").unwrap();
    assert_eq!(note.sources[0], Omitted);
    assert_eq!(note.sources[2], supplied(""));
    assert_eq!(
        evidence.iter().find(|f| f.property == "status").unwrap(),
        &field(
            "status",
            false,
            [
                supplied("approved"),
                Excluded,
                Omitted,
                NoRecord,
                OutOfScope,
                Excluded,
                NoRecord,
                supplied("approved")
            ]
        )
    );
}

#[test]
fn matching_keeps_original_spellings_in_memory_only() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "CREATE (:Concept {name:'Export API'})",
    );
    let b = store(
        dir.path(),
        "b",
        "1.3.0",
        "CREATE (:Concept {name:'  export  api '})",
    );
    let c = store(
        dir.path(),
        "c",
        "1.3.0",
        "CREATE (:Concept {name:'Legacy endpoint'})",
    );
    let mut selection = plan(&[&a, &b, &c]);
    selection
        .matches
        .push(accepted(&a, "export api", &c, "legacy endpoint"));
    let graph = compose(&selection);
    let query = "MATCH (n:Concept) RETURN n LIMIT 5";
    let result = rows(&graph.open().unwrap(), query);
    assert_eq!(result.len(), 1);
    let [Value::Node(node)] = result[0].as_slice() else {
        panic!("expected a concept")
    };
    assert_eq!(
        graph.node_fields(node),
        [field(
            "name",
            false,
            [
                supplied("Export API"),
                supplied("  export  api "),
                supplied("Legacy endpoint")
            ]
        )]
    );

    let target = dir.path().join("saved.rl");
    graph.save(&target).unwrap();
    let saved = Session::open_snapshot(&RelateEngine, &Location::path(&target)).unwrap();
    let copy = rows(&saved, query);
    assert_eq!(copy.len(), 1);
    let [Value::Node(concept)] = copy[0].as_slice() else {
        panic!("expected a saved concept")
    };
    assert_eq!(
        concept.properties,
        [
            ("name".into(), text("Export API")),
            ("rt_sources".into(), letters(&["A", "B", "C"])),
            ("rt_status".into(), text("agreed")),
        ]
        .into()
    );
}

#[test]
fn parallel_relationships_keep_typed_values_by_source_and_direction() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "CREATE (p:Person {id:1}), (q:Person {id:2}), (p)-[:KNOWS {rank:1}]->(q), \
         (p)-[:KNOWS {rank:1}]->(q), (p)-[:KNOWS {rank:'1'}]->(q)",
    );
    let b = store(
        dir.path(),
        "b",
        "1.3.0",
        "CREATE (:Person {id:1})-[:KNOWS]->(:Person {id:2})",
    );
    let c = store(
        dir.path(),
        "c",
        "1.3.0",
        "CREATE (:Person {id:2})-[:KNOWS {rank:9}]->(:Person {id:1})",
    );
    let graph = compose(&plan(&[&a, &b, &c]));
    let result = rows(
        &graph.open().unwrap(),
        "MATCH (p:Person)-[r:KNOWS]->() RETURN r ORDER BY p.id LIMIT 3",
    );
    assert_eq!(result.len(), 2);
    let fields = |row: &[Value]| {
        let [Value::Relationship(edge)] = row else {
            panic!("expected KNOWS")
        };
        graph.relationship_fields(edge)
    };
    let both = Supplied(vec!["Integer(1)".into(), r#"String("1")"#.into()]);
    assert_eq!(
        fields(&result[0]),
        [field("rank", true, [both, Omitted, NoRecord])]
    );
    assert_eq!(
        fields(&result[1]),
        [field("rank", false, [NoRecord, NoRecord, supplied("9")])]
    );
}
