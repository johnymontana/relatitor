use super::*;
use crate::engine::RelateEngine;
use crate::graph::bridge;
use crate::result::{Node, Relationship};
use crate::session::{Location, Params, RunOptions, Session};

fn graph(ids: &[&str], edges: &[(&str, &str, &str)]) -> GraphModel {
    let mut graph = GraphModel::new();
    let nodes = ids
        .iter()
        .map(|id| {
            let mut node = graph.node_from_result(&Node {
                id: 0,
                labels: vec!["Item".into()],
                properties: Map::new(),
            });
            node.id = (*id).into();
            node
        })
        .collect();
    let relationships = edges
        .iter()
        .map(|(id, start, end)| {
            let mut edge = GraphModel::relationship_from_result(&Relationship {
                id: 0,
                start: 0,
                end: 0,
                rel_type: "R".into(),
                properties: Map::new(),
            });
            edge.id = (*id).into();
            edge.from = (*start).into();
            edge.to = (*end).into();
            edge
        })
        .collect();
    graph.add(nodes, relationships).unwrap();
    graph
}

fn propose_fields(
    stage: &Stage,
    graph: &GraphModel,
    gesture: Gesture,
    values: &[&str],
) -> Result<Stage, FormError> {
    let candidate = match (gesture, values) {
        (Gesture::Delete(selection), []) => propose_delete(stage, graph, &selection),
        (Gesture::CreateNode, [labels, props]) => propose_create(
            stage,
            &NodeDraft {
                labels: labels.to_string(),
                properties: props.to_string(),
            },
        ),
        (Gesture::Connect(pair), [kind, props, rest @ ..]) => propose_connection(
            stage,
            graph,
            &pair,
            &ConnectionDraft {
                kind: kind.to_string(),
                properties: props.to_string(),
                node: match rest {
                    [labels, props] => Some(NodeDraft {
                        labels: labels.to_string(),
                        properties: props.to_string(),
                    }),
                    [] => None,
                    _ => panic!(),
                },
            },
        ),
        _ => panic!(),
    };
    candidate.map(|candidate| candidate.stage)
}

fn connect(from: &str, to: Option<&str>) -> Gesture {
    Gesture::Connect(match to {
        Some(to) => Connection::Existing([from.into(), to.into()]),
        None => Connection::ToNew { from: from.into() },
    })
}

#[test]
fn ids_have_one_spelling_and_disjoint_spaces() {
    for id in [
        "0",
        "1",
        "9007199254740993",
        "9223372036854775807",
        "pending:8",
        "pending:18446744073709551615",
    ] {
        assert_eq!(graph_id(parse_id(id).unwrap()), id);
    }
    for id in [
        "",
        "01",
        "-1",
        "+2",
        " 1",
        "1 ",
        "schema:4",
        "9223372036854775808",
        "pending:0",
        "pending:01",
        "pending:-1",
        "pending:",
        "pending:18446744073709551616",
    ] {
        assert!(parse_id(id).is_err(), "{id}");
    }
}

#[test]
fn connecting_existing_nodes_stages_one_parameterized_edge() {
    let stage = Stage::new();
    let graph = graph(&["1", "2"], &[]);
    let before = graph.snapshot();
    let result = propose_fields(
        &stage,
        &graph,
        connect("1", Some("2")),
        &["WORKS WITH", r#"{"name":"Ada's lab"}"#],
    )
    .unwrap();
    assert_eq!(result.len(), 1);
    let plan = result.compile();
    assert!(plan[0].statement.contains(":`WORKS WITH`"));
    assert!(!plan[0].statement.contains("Ada"));
    assert_eq!(plan[0].params["p0"], Value::String("Ada's lab".into()));
    assert_eq!(plan[0].params["start"], Value::Integer(1));
    assert_eq!(plan[0].params["end"], Value::Integer(2));
    assert_eq!(graph.snapshot(), before);
    assert!(stage.is_empty());
}

#[test]
fn edge_direction_disambiguates_captions_and_allows_self_links() {
    let graph = graph(&["1", "2"], &[]);
    let stage = Stage::new();
    assert!(endpoint(&graph, "Item").unwrap_err().contains("#1 or #2"));
    assert_eq!(endpoint(&graph, "#2").unwrap(), "2");
    assert!(endpoint(&graph, "#02").is_err());
    assert_eq!(
        direction(
            &stage,
            &graph,
            &Connection::Existing(["2".into(), "1".into()])
        )
        .unwrap(),
        "From  Item · Item · #2\n→ To  Item · Item · #1"
    );
    for to in ["1", "2"] {
        let candidate =
            propose_fields(&stage, &graph, connect("2", Some(to)), &["R", "{}"]).unwrap();
        let edge = &candidate.compile()[0];
        assert_eq!(edge.params["start"], Value::Integer(2));
        assert_eq!(edge.params["end"], Value::Integer(to.parse().unwrap()));
    }
    assert!(stage.is_empty());
}

#[test]
fn edge_direction_can_start_at_a_new_or_already_pending_node() {
    let mut stage = Stage::new();
    let pending = stage.create_node(vec!["Item".into()], Map::new());
    let graph = graph(&["1", "pending:1"], &[]);
    let proposed = direction(
        &stage,
        &graph,
        &Connection::FromNew {
            to: "pending:1".into(),
        },
    )
    .unwrap();
    assert!(proposed.starts_with("From  New node · #pending:2"));
    assert!(proposed.ends_with("#pending:1"));
    let Candidate {
        stage: mut candidate,
        new_node,
        notice,
    } = propose_connection(
        &stage,
        &graph,
        &Connection::FromNew {
            to: graph_id(pending),
        },
        &ConnectionDraft {
            kind: "R".into(),
            properties: "{}".into(),
            node: Some(NodeDraft {
                labels: "Item".into(),
                properties: "{}".into(),
            }),
        },
    )
    .unwrap();
    assert!(notice.unwrap().contains("R"));
    let plan = candidate.compile();
    assert_eq!(new_node, plan[1].creates);
    assert_eq!(plan[2].bindings["start"].get(), 2);
    assert_eq!(Some(plan[2].bindings["start"]), plan[1].creates);
    assert_eq!(Some(plan[2].bindings["end"]), plan[0].creates);
    assert!(candidate.undo());
    assert_eq!(candidate.compile(), stage.compile());
    assert_eq!(stage.temporary_id().get(), 2);
    stage.push(Change::DeleteNode {
        id: pending,
        detach: false,
    });
    assert!(
        direction(
            &stage,
            &graph,
            &Connection::Existing(["1".into(), "pending:1".into()])
        )
        .is_err()
    );
}

#[test]
fn canvas_feedback_identifies_the_failed_object_and_position() {
    let stage = Stage::new();
    let graph = graph(&["1"], &[]);
    let bad = r#"{"id":90,"name":"Reviewer","active":true,"age":30,}"#;
    for (gesture, values, expected) in [
        (Gesture::CreateNode, vec!["Person", bad], 1),
        (connect("1", None), vec!["KNOWS", bad, "Person", "{}"], 1),
        (connect("1", None), vec!["KNOWS", "{}", "Person", bad], 3),
    ] {
        let failure = propose_fields(&stage, &graph, gesture, &values).unwrap_err();
        let FormError::Properties {
            field,
            message,
            range,
        } = failure
        else {
            panic!("expected a JSON diagnostic");
        };
        assert_eq!(field, expected);
        assert!(message.contains("line 1 column 51"));
        assert_eq!(&bad[range.unwrap()], ",");
        assert!(properties(field, &bad.replace(",}", "}")).is_ok());
    }
    assert!(stage.is_empty());
}

#[test]
fn bad_fields_and_stale_references_never_change_the_stage_or_graph() {
    let graph = graph(&["1", "2", "pending:2"], &[]);
    let before = graph.snapshot();
    let mut stage = Stage::new();
    stage.push(Change::DeleteNode {
        id: ElementId::Stored(2),
        detach: false,
    });
    let revision = stage.revision();
    for (gesture, fields) in [
        (connect("1", Some("2")), vec!["R", "{}"]),
        (connect("pending:2", Some("1")), vec!["R", "{}"]),
        (connect("1", Some("3")), vec!["R", "{}"]),
        (connect("1", None), vec!["R", "{}"]),
        (connect("1", Some("1")), vec![" ", "{}"]),
        (Gesture::CreateNode, vec!["A, ,B", "{}"]),
        (Gesture::CreateNode, vec!["A,A", "{}"]),
        (Gesture::CreateNode, vec!["A", "[]"]),
        (Gesture::CreateNode, vec!["A", r#"{"x":1,"x":2}"#]),
        (Gesture::CreateNode, vec!["A", r#"{" x ":1,"x":2}"#]),
        (Gesture::CreateNode, vec!["A", r#"{"x":{"y":2}}"#]),
        (Gesture::CreateNode, vec!["A", r#"{"x":null}"#]),
        (Gesture::CreateNode, vec!["A", r#"{"x":[1,[2]]}"#]),
        (
            Gesture::CreateNode,
            vec!["A", r#"{"x":9223372036854775808}"#],
        ),
        (
            Gesture::CreateNode,
            vec!["A", r#"{"v":[1.0,2.0,3.0,4.0,5.0,6.0,7.0,8.0]}"#],
        ),
        (Gesture::Delete(Selection::default()), vec![]),
    ] {
        assert!(
            propose_fields(&stage, &graph, gesture, &fields).is_err(),
            "{fields:?}"
        );
    }
    assert_eq!(stage.revision(), revision);
    assert_eq!(stage.len(), 1);
    assert_eq!(graph.snapshot(), before);
}

#[test]
fn integer_bounds_and_trimmed_keys_match_for_creation_and_edits() {
    for number in [
        "-9223372036854775809",
        "9223372036854775808",
        "18446744073709551616",
    ] {
        let raw = format!(r#"{{"key":[1,{number}]}}"#);
        assert!(
            properties(1, &raw)
                .unwrap_err()
                .to_string()
                .contains("64-bit")
        );
        assert!(fields::Kind::Integer.parse(number, "").is_err());
    }

    let Properties(map) = properties(
        1,
        r#"{
            " low ": -9223372036854775808,
            "high": 9223372036854775807,
            "large": 1e30,
            "escaped": "x\",18446744073709551616,\\",
            "other": [1.0, 1.8446744073709552e19]
        }"#,
    )
    .unwrap();
    assert_eq!(map["low"], Value::Integer(i64::MIN));
    assert_eq!(map["high"], Value::Integer(i64::MAX));
    assert_eq!(map["large"], Value::Float(1e30));
    assert_eq!(
        map["escaped"],
        Value::String("x\",18446744073709551616,\\".into())
    );
}

#[test]
fn property_target_pending_values_are_scoped_to_the_creation() {
    let mut stage = Stage::new();
    let id = stage.create_node(
        vec!["Item".into()],
        Map::from([("active".into(), Value::Boolean(false))]),
    );
    let graph = graph(&["1", "pending:1"], &[]);
    let node = bridge::Target::Node { id: graph_id(id) };
    let (target, _) = property_target(&stage, &graph, &node).unwrap();
    assert_eq!(
        pending_properties(&stage, target).unwrap()["active"],
        Value::Boolean(false)
    );
    assert!(pending_properties(&stage, Target::Node(ElementId::Stored(1))).is_none());
    assert!(stage.undo());
    assert!(property_target(&stage, &graph, &node).is_err());
}

#[test]
fn property_target_uses_id_and_kind_even_with_matching_captions() {
    let graph = graph(&["1", "2"], &[("1", "1", "2")]);
    let mut stage = Stage::new();
    let node = |id: &str| bridge::Target::Node { id: id.into() };
    let edit = bridge::Target::Relationship { id: "1".into() };
    let (target, description) = property_target(&stage, &graph, &edit).unwrap();
    assert_eq!(target, Target::Relationship(ElementId::Stored(1)));
    assert_eq!(description, "R · relationship #1");
    assert_eq!(
        property_target(&stage, &graph, &node("2")).unwrap(),
        (
            Target::Node(ElementId::Stored(2)),
            "Item · Item · #2".into()
        )
    );
    assert!(
        property_target(&stage, &graph, &node("3"))
            .unwrap_err()
            .contains("node is no longer")
    );
    assert!(
        property_target(
            &stage,
            &graph,
            &bridge::Target::Relationship { id: "3".into() }
        )
        .unwrap_err()
        .contains("relationship is no longer")
    );
    stage.push(Change::SetProperty {
        target,
        key: "weight".into(),
        value: Value::Integer(42),
    });
    let node = Selection::of_nodes(["1"]);
    assert!(
        propose_delete(&stage, &graph, &node)
            .unwrap_err()
            .to_string()
            .contains("incident relationships first")
    );
    stage.push(Change::DeleteRelationship {
        id: ElementId::Stored(1),
    });
    assert!(property_target(&stage, &graph, &edit).is_err());
    let result = propose_delete(&stage, &graph, &node).unwrap().stage;
    assert!(matches!(
        result.changes().last(),
        Some(Change::DeleteNode {
            id: ElementId::Stored(1),
            detach: false
        })
    ));
}

#[test]
fn new_endpoint_and_edge_are_grouped_and_deleted_in_dependency_order() {
    let stage = propose_fields(
        &Stage::new(),
        &GraphModel::new(),
        Gesture::CreateNode,
        &["Item, Featured", r#"{"name":"First"}"#],
    )
    .unwrap();
    let first = graph(&["pending:1"], &[]);
    let mut pair = propose_fields(
        &stage,
        &first,
        connect("pending:1", None),
        &["NEXT", "{}", "Item", r#"{"tags":["a","b"]}"#],
    )
    .unwrap();
    assert_eq!(pair.len(), 3);
    assert!(pair.group(1).is_some());
    assert_eq!(pair.group(1), pair.group(2));
    let plan = pair.compile();
    assert_eq!(plan[2].bindings["start"], plan[0].creates.unwrap());
    assert_eq!(plan[2].bindings["end"], plan[1].creates.unwrap());
    assert!(pair.undo());
    assert_eq!(pair.len(), 1);
    assert!(pair.redo());
    let hidden = Selection::of_nodes(["pending:1"]);
    assert!(propose_delete(&pair, &first, &hidden).is_err());
    let shown = graph(
        &["pending:1", "pending:2"],
        &[("pending:3", "pending:1", "pending:2")],
    );
    let delete = Selection {
        nodes: vec!["pending:2".into(), "pending:2".into()],
        relationships: vec!["pending:3".into()],
    };
    let mut candidate = propose_delete(&pair, &shown, &delete).unwrap().stage;
    assert_eq!(candidate.len(), 5);
    assert_eq!(candidate.group(3), candidate.group(4));
    assert_ne!(candidate.group(3), candidate.group(2));
    assert!(candidate.checkpoint_by_default());
    assert!(matches!(
        candidate.changes().nth(3),
        Some(Change::DeleteRelationship { .. })
    ));
    assert!(matches!(
        candidate.changes().nth(4),
        Some(Change::DeleteNode { detach: false, .. })
    ));
    assert!(candidate.undo());
    assert_eq!(candidate.len(), 3);
    assert!(candidate.redo());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("canvas.rl");
    drop(Session::create_writer(&RelateEngine, &path, true).unwrap());
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path))
        .unwrap()
        .enter_edit()
        .unwrap();
    let check = candidate
        .validate(&session, RunOptions::default())
        .wait()
        .unwrap();
    assert!(!check.blocked(), "{:?}", check.problems());
    candidate
        .commit(&session, true, RunOptions::default(), None, None)
        .wait()
        .unwrap();
    let remaining = session
        .run(
            "MATCH (n) RETURN n.name LIMIT 2",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .unwrap();
    assert_eq!(remaining.rows, [[Value::String("First".into())]]);
}
