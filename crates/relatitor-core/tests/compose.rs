//! Graph composition across Fleet stores (docs/design/graph-composition),
//! on fresh stores that share the ontology name Agent Memory.
#[path = "compose/conflicts.rs"]
mod conflicts;
#[path = "compose/fields.rs"]
mod fields;
mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use relatitor_core::engine::RelateEngine;
use relatitor_core::fleet::compose::{
    self, AcceptedMatch, ComposeError, Composed, Exclusion, LabelQuorum, MatchEnd,
    NODE_CAP_PER_STORE, Plan, Staleness, Target,
};
use relatitor_core::fleet::{Row, Status};
use relatitor_core::operate::clone::count_store;
use relatitor_core::result::Value;
use relatitor_core::session::{CancelToken, Params, RunOptions, Session, SessionKind};
use support::compose::plan;

const ONTOLOGY: &str = "schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: VERSION
id: agent-memory
name: Agent Memory
nodes:
  person:
    label: Person
    properties:
      id: {type: INTEGER, unique: true}
      name: {type: STRING}
  release:
    label: Release
    properties:
      version: {type: STRING, unique: true}
  decision:
    label: Decision
    properties:
      id: {type: STRING, unique: true}
      status: {type: STRING}
  task:
    label: Task
    properties:
      id: {type: STRING, unique: true}
  source:
    label: Source
    properties:
      url: {type: STRING, unique: true}
  concept:
    label: Concept
    properties:
      name: {type: STRING}
relationships:
  assigned_to:
    type: ASSIGNED_TO
    from: {node: task, max_count: 1}
    to: {node: person}
  knows:
    type: KNOWS
    from: {node: person}
    to: {node: person}
";

/// A new store with the Agent Memory ontology at `version`.
fn store(dir: &Path, file: &str, version: &str, script: &str) -> PathBuf {
    let path = dir.join(file);
    let yaml = ONTOLOGY.replace("VERSION", version);
    support::builder::build(&path, file, script, Some((file, &yaml))).unwrap();
    path
}

fn compose(plan: &Plan) -> Composed {
    compose::compose(plan, None, &CancelToken::new()).unwrap()
}

fn rows(session: &Session, statement: &str) -> Vec<Vec<Value>> {
    session
        .run(statement, Params::new(), RunOptions::background())
        .wait()
        .unwrap()
        .rows
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn letters(values: &[&str]) -> Value {
    Value::List(values.iter().map(|v| text(v)).collect())
}

fn node_id(session: &Session, statement: &str) -> i64 {
    let results = rows(session, statement);
    assert_eq!(results.len(), 1);
    let [Value::Integer(id)] = results[0].as_slice() else {
        panic!("expected a node ID")
    };
    *id
}

#[test]
fn the_design_worked_example() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "planner",
        "1.3.0",
        "CREATE (ada:Person {id: 7, name: 'Ada'}), (:Release {version: '2.4'}), \
         (:Decision {id: 'D-17', status: 'approved'}), (t:Task {id: 'T-42'}), \
         (t)-[:ASSIGNED_TO]->(ada)",
    );
    let b = store(
        dir.path(),
        "researcher",
        "1.2.0",
        "CREATE (:Person {id: 7, name: 'Ada'}), (:Release {version: '2.4'}), \
         (:Source {url: 'https://example.com/1'}), (:Source {url: 'https://example.com/2'})",
    );
    let c = store(
        dir.path(),
        "coder",
        "1.2.0",
        "CREATE (:Person {id: 7, name: 'Ada'}), (bob:Person {id: 8, name: 'Bob'}), \
         (:Release {version: '2.4'}), (:Decision {id: 'D-17', status: 'superseded'}), \
         (t:Task {id: 'T-42'}), (t)-[:ASSIGNED_TO]->(bob)",
    );
    let composed = compose(&plan(&[&a, &b, &c]));
    let versions: Vec<_> = composed
        .stores
        .iter()
        .map(|s| {
            s.survey()
                .unwrap()
                .ontology
                .as_ref()
                .unwrap()
                .version
                .clone()
                .unwrap()
        })
        .collect();
    assert_eq!(versions, ["1.3.0", "1.2.0", "1.2.0"]);
    let session = composed.open().unwrap();
    assert_eq!(session.kind(), SessionKind::Snapshot);

    let ada = rows(
        &session,
        "MATCH (p:Person {id: 7}) RETURN p.rt_status, p.rt_sources, p.name LIMIT 5",
    );
    assert_eq!(
        ada,
        [[text("agreed"), letters(&["A", "B", "C"]), text("Ada")]]
    );
    // GC4. The writer batches by label set, so the composed ID of Ada
    // need not be her index in the merge or her original local ID.
    let ada = node_id(&session, "MATCH (p:Person {id: 7}) RETURN id(p) LIMIT 2");
    let bob = node_id(&session, "MATCH (p:Person {id: 8}) RETURN id(p) LIMIT 2");
    let joins = composed.matches_for(ada);
    assert_eq!(joins.len(), 2);
    assert_eq!(
        (joins[0].left.as_str(), joins[0].right.as_str()),
        ("A", "B")
    );
    assert_eq!(
        (joins[1].left.as_str(), joins[1].right.as_str()),
        ("B", "C")
    );
    assert!(
        joins
            .iter()
            .all(|link| link.reason == "Unique key · Person.id")
    );
    assert!(composed.matches_for(bob).is_empty());

    let decision = rows(
        &session,
        "MATCH (d:Decision {id: 'D-17'}) RETURN d.rt_status, d.rt_sources, d.rt_conflicts, d.status LIMIT 5",
    );
    assert_eq!(decision.len(), 1);
    assert_eq!(decision[0][0], text("contradicted"));
    assert_eq!(decision[0][1], letters(&["A", "C"]));
    let Value::String(conflicts) = &decision[0][2] else {
        panic!("rt_conflicts is text: {:?}", decision[0][2]);
    };
    let conflicts: serde_json::Value = serde_json::from_str(conflicts).unwrap();
    assert_eq!(
        conflicts,
        serde_json::json!({"status": {"A": "approved", "C": "superseded"}})
    );
    assert_eq!(decision[0][3], Value::Null);

    let assigned = rows(
        &session,
        "MATCH (:Task {id: 'T-42'})-[r:ASSIGNED_TO]->(p:Person) \
         RETURN p.name, r.rt_status, r.rt_sources ORDER BY p.name LIMIT 5",
    );
    assert_eq!(
        assigned,
        [
            [text("Ada"), text("contradicted"), letters(&["A"])],
            [text("Bob"), text("contradicted"), letters(&["C"])],
        ]
    );
    // GC11. Selecting either relationship gives both sides of the dispute.
    // Ada exists in three stores, but only the planner assigned her T-42.
    let task = node_id(&session, "MATCH (t:Task {id: 'T-42'}) RETURN id(t) LIMIT 2");
    let alternatives = [
        Target {
            id: ada,
            caption: "Person · Ada".into(),
            sources: vec!["A".into()],
        },
        Target {
            id: bob,
            caption: "Person · Bob".into(),
            sources: vec!["C".into()],
        },
    ];
    for end in [ada, bob] {
        let mut conflicts = composed.target_conflicts(task, "ASSIGNED_TO", end);
        let conflict = conflicts.next().unwrap();
        assert!(!conflict.incoming);
        assert_eq!(conflict.targets, alternatives);
        assert!(conflicts.next().is_none());
    }
    assert!(
        composed
            .target_conflicts(task, "KNOWS", ada)
            .next()
            .is_none()
    );

    let sources = rows(
        &session,
        "MATCH (s:Source) RETURN s.rt_status, s.rt_sources LIMIT 5",
    );
    assert_eq!(sources, vec![vec![text("added"), letters(&["B"])]; 2]);
    let quorum = composed.quorum.iter().find(|q| q.name == "Source").unwrap();
    assert_eq!(
        quorum,
        &LabelQuorum {
            name: "Source".into(),
            relationship: false,
            required: 1,
            stores: 1,
        }
    );
}

#[test]
fn a_relationship_can_have_different_alternatives_at_both_ends() {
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
        "CREATE (:Task {id: 'T-42'})-[:ASSIGNED_TO]->(:Person {id: 7})",
    );
    let b = make(
        "b",
        "CREATE (:Task {id: 'T-43'})-[:ASSIGNED_TO]->(:Person {id: 7})",
    );
    let c = make(
        "c",
        "CREATE (:Task {id: 'T-42'})-[:ASSIGNED_TO]->(:Person {id: 8})",
    );
    let composed = compose(&plan(&[&a, &b, &c]));
    let session = composed.open().unwrap();
    let task = node_id(&session, "MATCH (t:Task {id: 'T-42'}) RETURN id(t) LIMIT 2");
    let ada = node_id(&session, "MATCH (p:Person {id: 7}) RETURN id(p) LIMIT 2");
    let mut conflicts = composed.target_conflicts(task, "ASSIGNED_TO", ada);
    let outgoing = conflicts.next().unwrap();
    let incoming = conflicts.next().unwrap();
    assert!(!outgoing.incoming);
    assert!(incoming.incoming);
    assert_eq!(outgoing.targets.len(), 2);
    assert_eq!(incoming.targets.len(), 2);
    assert!(
        outgoing
            .targets
            .iter()
            .any(|t| t.caption == "Person · 8" && t.sources == ["C"])
    );
    assert!(
        incoming
            .targets
            .iter()
            .any(|t| t.caption == "Task · T-43" && t.sources == ["B"])
    );
    assert!(conflicts.next().is_none());
}

#[test]
fn a_relationship_in_two_of_three_stores_meets_quorum_two_but_not_three() {
    let dir = tempfile::tempdir().unwrap();
    let pair = "CREATE (:Person {id: 1})-[:KNOWS]->(:Person {id: 2})";
    let a = store(dir.path(), "a", "1.3.0", pair);
    let b = store(dir.path(), "b", "1.2.0", pair);
    let c = store(
        dir.path(),
        "c",
        "1.2.0",
        "CREATE (:Person {id: 1}), (:Person {id: 2}), (:Person {id: 3})-[:KNOWS]->(:Person {id: 4})",
    );
    let status = |quorum| {
        let composed = compose(&Plan {
            quorum: Some(quorum),
            ..plan(&[&a, &b, &c])
        });
        let session = composed.open().unwrap();
        rows(
            &session,
            "MATCH (:Person {id: 1})-[r:KNOWS]->(:Person {id: 2}) RETURN r.rt_status, r.rt_sources LIMIT 5",
        )
    };
    assert_eq!(status(2), [[text("agreed"), letters(&["A", "B"])]]);
    assert_eq!(status(3), [[text("added"), letters(&["A", "B"])]]);
}

#[test]
fn parallel_relationship_names_and_typed_values_keep_every_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "CREATE (p:Person {id: 1, score: 1, tags: ['a\", \"b']}), (q:Person {id: 2}), \
         (p)-[:KNOWS {name: 'peer'}]->(q), (p)-[:KNOWS {name: 'mentor'}]->(q)",
    );
    let b = store(
        dir.path(),
        "b",
        "1.2.0",
        "CREATE (:Person {id: 1, score: '1', tags: ['a', 'b']})",
    );
    let composed = compose(&plan(&[&a, &b]));
    let session = composed.open().unwrap();
    let conflict = |query| {
        let result = rows(&session, query);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0][0], text("contradicted"));
        assert_eq!(result[0][1], Value::Null);
        let Value::String(json) = &result[0][2] else {
            panic!("missing conflict")
        };
        serde_json::from_str::<serde_json::Value>(json).unwrap()
    };
    assert_eq!(
        conflict("MATCH ()-[r:KNOWS]->() RETURN r.rt_status, r.name, r.rt_conflicts LIMIT 5"),
        serde_json::json!({"name": {"A": ["peer", "mentor"]}})
    );
    assert_eq!(
        conflict("MATCH (p:Person {id: 1}) RETURN p.rt_status, p.score, p.rt_conflicts LIMIT 5"),
        serde_json::json!({
            "score": {"A": "Integer(1)", "B": "String(\"1\")"},
            // A has one string containing quotes. B has two strings.
            "tags": {"A": r#"List([String("a\", \"b")])"#, "B": r#"List([String("a"), String("b")])"#}
        })
    );
}

#[test]
fn names_that_differ_only_in_case_and_whitespace_match() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "CREATE (:Concept {name: 'Export API'})",
    );
    let b = store(
        dir.path(),
        "b",
        "1.2.0",
        "CREATE (:Concept {name: '  export \t  api '})",
    );
    let composed = compose(&plan(&[&a, &b]));
    let session = composed.open().unwrap();
    let concepts = rows(
        &session,
        "MATCH (c:Concept) RETURN c.name, c.rt_sources, c.rt_status LIMIT 5",
    );
    assert_eq!(
        concepts,
        [[text("Export API"), letters(&["A", "B"]), text("agreed")]]
    );
    let concept = node_id(&session, "MATCH (c:Concept) RETURN id(c) LIMIT 2");
    assert_eq!(
        composed.matches_for(concept)[0].reason,
        "Normalised name · Concept.name"
    );
}

/// An accepted Concept match between the node named `left` in `a` and the
/// node named `right` in `b`.
fn accepted(a: &Path, left: &str, b: &Path, right: &str) -> AcceptedMatch {
    let end = |path: &Path, text: &str| MatchEnd::reviewed(&support::compose::row(path), text);
    AcceptedMatch {
        label: "Concept".into(),
        left: end(a, left),
        right: end(b, right),
    }
}

#[test]
fn a_supplied_match_merges_two_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "CREATE (:Concept {name: 'export API'})",
    );
    let b = store(
        dir.path(),
        "b",
        "1.2.0",
        "CREATE (:Concept {name: 'legacy download endpoint'})",
    );
    let concepts = |plan: &Plan| {
        let composed = compose(plan);
        let session = composed.open().unwrap();
        rows(
            &session,
            "MATCH (c:Concept) RETURN c.rt_sources ORDER BY c.name LIMIT 5",
        )
    };
    let unmatched = plan(&[&a, &b]);
    assert_eq!(concepts(&unmatched), [[letters(&["A"])], [letters(&["B"])]]);
    let matched = Plan {
        matches: vec![accepted(&a, "export API", &b, "legacy download endpoint")],
        ..unmatched
    };
    assert_eq!(concepts(&matched), [[letters(&["A", "B"])]]);
}

#[test]
fn approving_two_aliases_does_not_explain_a_third_name_joined_by_key() {
    let dir = tempfile::tempdir().unwrap();
    let create = |file, name| {
        store(
            dir.path(),
            file,
            "1.3.0",
            &format!("CREATE (:Person {{id: 7, name: '{name}'}})"),
        )
    };
    let a = create("a", "Ada");
    let b = create("b", "Augusta");
    let c = create("c", "Grace");
    let alias = |a, left, b, right| AcceptedMatch {
        label: "Person".into(),
        ..accepted(a, left, b, right)
    };
    let mut selection = plan(&[&a, &b, &c]);
    selection.matches.push(alias(&a, "Ada", &b, "Augusta"));
    let person = |plan: &Plan| {
        let composed = compose(plan);
        assert!(composed.missing.is_empty());
        rows(
            &composed.open().unwrap(),
            "MATCH (p:Person) RETURN p.rt_status, p.name, p.rt_conflicts LIMIT 5",
        )
    };
    let result = person(&selection);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0][0], text("contradicted"));
    assert_eq!(result[0][1], Value::Null);
    let Value::String(json) = &result[0][2] else {
        panic!("missing name conflict")
    };
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(json).unwrap(),
        serde_json::json!({"name": {"A":"Ada", "B":"Augusta", "C":"Grace"}})
    );
    selection.matches.push(alias(&b, "Augusta", &c, "Grace"));
    assert_eq!(
        person(&selection),
        [[text("agreed"), text("Ada"), Value::Null]]
    );
}

#[test]
fn an_accepted_match_resolves_when_case_and_spacing_differ() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "CREATE (:Concept {name: 'export API'})",
    );
    let b = store(
        dir.path(),
        "b",
        "1.2.0",
        "CREATE (:Concept {name: 'legacy  download endpoint'})",
    );
    let composed = compose(&Plan {
        matches: vec![accepted(
            &a,
            "Export   api",
            &b,
            "LEGACY download\tendpoint",
        )],
        ..plan(&[&a, &b])
    });
    assert!(composed.missing.is_empty(), "both ends resolved");
    let session = composed.open().unwrap();
    let concept = node_id(&session, "MATCH (c:Concept) RETURN id(c) LIMIT 2");
    let reasons = composed.matches_for(concept);
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].reason.starts_with("Approved alias · Concept"));
    assert!(reasons[0].reason.contains("Export   api"));
    assert_eq!(
        rows(&session, "MATCH (c:Concept) RETURN c.rt_sources LIMIT 5"),
        [[letters(&["A", "B"])]]
    );
}

#[test]
fn mixed_cached_groups_and_unchecked_mixed_ontologies_cannot_be_composed_or_disclosed() {
    let dir = tempfile::tempdir().unwrap();
    let script = "CREATE (:Person {id: 7, name: 'Ada'})";
    let a = store(dir.path(), "a", "1.3.0", script);
    let b = dir.path().join("b");
    let yaml = ONTOLOGY
        .replace("VERSION", "1.3.0")
        .replace("Agent Memory", "Other");
    support::builder::build(&b, "b", script, Some(("b", &yaml))).unwrap();
    let c = store(dir.path(), "c", "1.3.0", script);
    let cancel = CancelToken::new();
    let reject = |plan: &Plan| {
        assert!(matches!(
            compose::preview(plan, None, &cancel),
            Err(ComposeError::MixedGroups)
        ));
        assert!(matches!(
            compose::candidates(plan, None, &cancel),
            Err(ComposeError::MixedGroups)
        ));
        assert!(matches!(
            compose::compose(plan, None, &cancel),
            Err(ComposeError::MixedGroups)
        ));
    };
    reject(&plan(&[&a, &b]));
    // Even when the current snapshots agree, the reviewed selection must
    // itself be from one group.
    let mut selection = plan(&[&a, &c]);
    let named = |row: &mut Row, name: &str| {
        row.context.state = relatitor_core::fleet::context::State::Named;
        row.context.last = Some(relatitor_core::ontology::DocumentMetadata {
            name: Some(name.into()),
            id: None,
            version: None,
        });
    };
    named(&mut selection.sources[0].row, "Agent Memory");
    reject(&selection);
    named(&mut selection.sources[1].row, "Other");
    reject(&selection);
    // When a previously shared name changes, only the changed source is excluded.
    selection.sources[1].row = support::compose::row(&b);
    named(&mut selection.sources[1].row, "Agent Memory");
    let preview = compose::preview(&selection, None, &cancel).unwrap();
    assert!(preview[0].exclusion().is_none());
    assert_eq!(preview[1].exclusion(), Some(&Exclusion::GroupChanged));
}

#[test]
fn preview_reports_versions_and_excludes_with_reasons() {
    let dir = tempfile::tempdir().unwrap();
    let ok = store(dir.path(), "ok", "1.3.0", "CREATE (:Person {id: 1})");
    let reserved = store(
        dir.path(),
        "reserved",
        "1.2.0",
        "CREATE (:Person {id: 1})-[:KNOWS {rt_conflicts: 'x'}]->(:Person {id: 2, rt_status: 'agreed'})",
    );
    let busy = store(dir.path(), "busy", "1.2.0", "CREATE (:Person {id: 1})");
    let large = store(
        dir.path(),
        "large",
        "1.2.0",
        &format!(
            "UNWIND range(1, {}) AS i CREATE (:Source {{url: toString(i)}}); CREATE (:Person {{id: 1}})",
            NODE_CAP_PER_STORE + 1
        ),
    );
    let mut plan = plan(&[&ok, &reserved, &busy, &large]);
    plan.sources[2].row.status = Status::WriterActive;
    let preview = compose::preview(&plan, None, &CancelToken::new()).unwrap();
    assert_eq!(
        preview[0]
            .survey()
            .unwrap()
            .ontology
            .as_ref()
            .unwrap()
            .version
            .as_deref(),
        Some("1.3.0")
    );
    assert_eq!(preview[0].exclusion().cloned(), None);
    assert_eq!(
        preview[1].exclusion().cloned(),
        Some(Exclusion::Reserved(vec![
            "rt_conflicts".into(),
            "rt_status".into()
        ]))
    );
    assert!(
        preview[1]
            .exclusion()
            .unwrap()
            .reason()
            .contains("rt_status")
    );
    assert_eq!(preview[2].exclusion().cloned(), Some(Exclusion::Locked));
    assert!(preview[2].exclusion().unwrap().reason().contains("writer"));
    assert_eq!(
        preview[3].exclusion().cloned(),
        Some(Exclusion::OverCap {
            nodes: NODE_CAP_PER_STORE + 2
        })
    );
    assert!(
        preview[3]
            .exclusion()
            .unwrap()
            .reason()
            .contains("Choose labels")
    );

    plan.sources[3].labels = BTreeSet::from(["Person".to_owned()]);
    let preview = compose::preview(&plan, None, &CancelToken::new()).unwrap();
    assert_eq!(preview[3].exclusion().cloned(), None);
    assert_eq!(preview[3].survey().map(|s| s.nodes), Some(1));

    // Composing leaves the excluded stores out.
    let composed = compose(&plan);
    let session = composed.open().unwrap();
    assert_eq!(
        rows(
            &session,
            "MATCH (p:Person {id: 1}) RETURN p.rt_sources LIMIT 5"
        ),
        [[letters(&["A", "D"])]]
    );
    assert_eq!(
        rows(&session, "MATCH (s:Source) RETURN count(s)"),
        [[Value::Integer(0)]]
    );
}

#[test]
fn a_replacement_with_the_same_checkpoint_is_excluded_from_recompose() {
    let dir = tempfile::tempdir().unwrap();
    let create = |name| {
        store(
            dir.path(),
            name,
            "1.3.0",
            "CREATE (:Person {id: 7, name:'Ada'})",
        )
    };
    let a = create("a");
    let b = create("b");
    let c = create("c");
    let selection = plan(&[&a, &b, &c]);
    let first = compose(&selection);
    let cancel = CancelToken::new();
    assert_eq!(first.is_stale(), Staleness::Unchanged);
    std::fs::rename(&b, dir.path().join("old")).unwrap();
    create("b");
    assert_ne!(first.is_stale(), Staleness::Unchanged);
    let preview = compose::preview(&selection, None, &cancel).unwrap();
    assert!(matches!(
        preview[1].exclusion(),
        Some(Exclusion::Unreadable(_))
    ));
    let candidates = compose::candidates(&selection, None, &cancel).unwrap();
    assert_eq!(
        candidates
            .iter()
            .map(|s| s.letter.as_str())
            .collect::<Vec<_>>(),
        ["A", "C"]
    );
    let second = compose(&selection);
    assert!(second.stores[1].exclusion().is_some());
    assert_eq!(second.quorum[0].stores, 2);
    let session = second.open().unwrap();
    assert_eq!(
        rows(&session, "MATCH (p:Person) RETURN p.rt_sources LIMIT 5"),
        [[letters(&["A", "C"])]]
    );
    let ada = node_id(&session, "MATCH (p:Person) RETURN id(p) LIMIT 2");
    let [reason] = second.matches_for(ada) else {
        panic!("only A and C contributed to this match")
    };
    assert_eq!((reason.left.as_str(), reason.right.as_str()), ("A", "C"));
}

#[test]
fn composite_keys_match_only_as_a_whole_and_kept_names_can_disagree() {
    let dir = tempfile::tempdir().unwrap();
    let yaml = "schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.2.0
id: tasks
name: Tasks
nodes:
  task:
    label: Task
    properties:
      team: {type: STRING}
      ticket: {type: INTEGER}
      name: {type: STRING}
    constraints:
      identity: {type: UNIQUE, properties: [team, ticket]}
";
    let build = |name, script| {
        let path = dir.path().join(name);
        support::builder::build(&path, name, script, Some((name, yaml))).unwrap();
        path
    };
    let a = build("a", "CREATE (:Task {team:'A', ticket:1, name:'First'})");
    let b = build(
        "b",
        "CREATE (:Task {team:'B', ticket:1}), (:Task {team:'A', ticket:2}), (:Task {team:'A'})",
    );
    let c = build("c", "CREATE (:Task {team:'A', ticket:1, name:'Revised'})");
    let composed = compose(&plan(&[&a, &b, &c]));
    let session = composed.open().unwrap();
    assert_eq!(
        rows(&session, "MATCH (t:Task) RETURN count(t)"),
        [[Value::Integer(4)]]
    );
    let conflict = rows(
        &session,
        "MATCH (t:Task {team:'A', ticket:1}) RETURN t.rt_sources, t.rt_status, t.rt_conflicts LIMIT 5",
    );
    let task = node_id(
        &session,
        "MATCH (t:Task {team:'A', ticket:1}) RETURN id(t) LIMIT 2",
    );
    assert_eq!(
        composed.matches_for(task)[0].reason,
        "Unique key · Task.team, Task.ticket"
    );
    assert_eq!(conflict[0][0], letters(&["A", "C"]));
    assert_eq!(conflict[0][1], text("contradicted"));
    let Value::String(json) = &conflict[0][2] else {
        panic!("missing conflict")
    };
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(json).unwrap(),
        serde_json::json!({"name":{"A":"First", "C":"Revised"}})
    );
}

#[test]
fn ambiguous_names_never_coalesce_or_silently_reuse_the_first_hit() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "CREATE (:Concept {name:'API'}), (:Concept {name:' api '})",
    );
    let b = store(dir.path(), "b", "1.2.0", "CREATE (:Concept {name:'api'})");
    let mut selection = plan(&[&a, &b]);
    let ambiguous = accepted(&a, "API", &b, "api");
    selection.matches.push(ambiguous.clone());
    let composed = compose(&selection);
    assert_eq!(composed.missing, [ambiguous]);
    let session = composed.open().unwrap();
    assert_eq!(
        rows(
            &session,
            "MATCH (n:Concept {rt_status:'added'}) RETURN count(n)"
        ),
        [[Value::Integer(3)]]
    );
}

#[test]
fn a_source_checkpoint_makes_the_composition_stale() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(dir.path(), "a", "1.3.0", "CREATE (:Person {id: 1})");
    let b = store(dir.path(), "b", "1.2.0", "CREATE (:Person {id: 1})");
    let composed = compose(&plan(&[&a, &b]));
    assert_eq!(composed.is_stale(), Staleness::Unchanged);
    let db = relate::Database::open(a.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("CREATE (:Person {id: 2})")
        .unwrap();
    db.checkpoint().unwrap();
    drop(db);
    assert_eq!(composed.is_stale(), Staleness::Changed);
}

#[test]
fn save_writes_a_bundle_with_the_composed_counts() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        "1.3.0",
        "CREATE (:Person {id: 1})-[:KNOWS]->(:Person {id: 2})",
    );
    let b = store(
        dir.path(),
        "b",
        "1.2.0",
        "CREATE (:Person {id: 1}), (:Person {id: 3})",
    );
    let composed = compose(&plan(&[&a, &b]));
    let counts = count_store(&RelateEngine, composed.path()).unwrap();
    assert_eq!((counts.nodes, counts.relationships), (3, 1));
    let target = dir.path().join("composed.rl");
    let report = composed.save(&target).unwrap();
    assert!(report.matches());
    assert_eq!(report.target, counts);
    assert_eq!(count_store(&RelateEngine, &target).unwrap(), counts);
}

#[test]
fn the_example_composes_with_provenance_and_a_store_filter() {
    let example = compose::Example::create().unwrap();
    let previews = compose::preview(&example.plan, None, &CancelToken::new()).unwrap();
    assert!(previews.iter().all(|p| p.exclusion().is_none()));
    let survey = previews[1].survey().unwrap();
    assert_eq!(survey.labels, ["Person", "Release", "Source"]);
    assert!(!survey.labels_cut);

    // Only one shared cached ontology name can be composed.
    let mut rows: Vec<Row> = example.plan.sources.iter().map(|s| s.row.clone()).collect();
    assert_eq!(compose::shared_ontology(&rows), None, "not checked yet");
    for (row, name) in rows
        .iter_mut()
        .zip(["Agent Memory", "Agent Memory", "Other"])
    {
        row.context.state = relatitor_core::fleet::context::State::Named;
        row.context.last = Some(relatitor_core::ontology::DocumentMetadata {
            name: Some(name.into()),
            id: None,
            version: None,
        });
    }
    assert_eq!(compose::shared_ontology(&rows), None);
    assert_eq!(compose::shared_ontology(&rows[..2]), Some("Agent Memory"));
    assert_eq!(compose::shared_ontology(&rows[..1]), None, "two or more");

    let composed = compose(&example.plan);
    let session = composed.open().unwrap();
    let result = session
        .run(
            "MATCH (n) RETURN n LIMIT 50",
            Params::new(),
            RunOptions::background(),
        )
        .wait()
        .unwrap();
    let graph = relatitor_core::result::Graph::from_values(result.rows.iter().flatten());
    let decision = graph
        .nodes
        .iter()
        .find(|n| n.labels == ["Decision"])
        .unwrap();
    let found = compose::provenance(&decision.properties).unwrap().unwrap();
    assert_eq!(found.sources, ["A", "C"]);
    assert_eq!(found.status, Some(compose::Status::Contradicted));
    assert_eq!(
        found.conflicts,
        [(
            "status".to_owned(),
            vec![
                ("A".to_owned(), "approved".to_owned()),
                ("C".to_owned(), "superseded".to_owned())
            ]
        )]
    );
    let from_b = graph
        .nodes
        .iter()
        .filter(|n| compose::contributed_by(&n.properties, "B"))
        .count();
    assert_eq!(from_b, 4, "Ada, 2.4 and two sources");
}
