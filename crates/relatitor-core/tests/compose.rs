//! Graph composition across Fleet stores (docs/design/graph-composition),
//! on fresh stores that share the ontology name Agent Memory.
mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use relatitor_core::engine::RelateEngine;
use relatitor_core::fleet::compose::{
    self, Composed, Exclusion, LabelQuorum, NODE_CAP_PER_STORE, Plan, Source,
};
use relatitor_core::fleet::{Registry, Row, Sources, Status, snapshots_opened};
use relatitor_core::operate::clone::count_store;
use relatitor_core::result::Value;
use relatitor_core::session::{CancelToken, Params, RunOptions, Session, SessionKind};
use relatitor_core::settings::{AcceptedMatch, MatchEnd};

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

fn row(path: &Path) -> Row {
    Registry::default()
        .scan(&Sources {
            recents: vec![path.to_owned()],
            ..Default::default()
        })
        .rows
        .pop()
        .expect("a Fleet row")
}

fn plan(paths: &[&Path]) -> Plan {
    Plan {
        sources: paths
            .iter()
            .map(|p| Source {
                row: row(p),
                labels: BTreeSet::new(),
            })
            .collect(),
        ..Default::default()
    }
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
        .map(|s| s.ontology.as_ref().unwrap().version.clone().unwrap())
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
}

/// An accepted Concept match between the node named `left` in `a` and the
/// node named `right` in `b`.
fn accepted(a: &Path, left: &str, b: &Path, right: &str) -> AcceptedMatch {
    let end = |path: &Path, text: &str| MatchEnd {
        path: path.canonicalize().unwrap(),
        text: text.into(),
    };
    AcceptedMatch {
        label: "Concept".into(),
        left: end(a, left),
        right: end(b, right),
        score: 0.9,
        model: "text-embedding-3-small".into(),
        accepted_at: std::time::UNIX_EPOCH,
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
fn a_compose_with_accepted_matches_reads_each_store_once() {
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
    let paths = [a.canonicalize().unwrap(), b.canonicalize().unwrap()];
    let before = paths.each_ref().map(|p| snapshots_opened(p));
    let plan = Plan {
        matches: vec![accepted(&a, "export API", &b, "legacy download endpoint")],
        ..plan(&[&a, &b])
    };
    let composed = compose(&plan);
    let after = paths.each_ref().map(|p| snapshots_opened(p));
    assert_eq!(
        [after[0] - before[0], after[1] - before[1]],
        [1, 1],
        "one snapshot read per source"
    );
    assert!(composed.missing.is_empty());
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
        preview[0].ontology.as_ref().unwrap().version.as_deref(),
        Some("1.3.0")
    );
    assert_eq!(preview[0].exclusion, None);
    assert_eq!(
        preview[1].exclusion,
        Some(Exclusion::Reserved(vec![
            "rt_conflicts".into(),
            "rt_status".into()
        ]))
    );
    assert!(
        preview[1]
            .exclusion
            .as_ref()
            .unwrap()
            .reason()
            .contains("rt_status")
    );
    assert_eq!(preview[2].exclusion, Some(Exclusion::Locked));
    assert!(
        preview[2]
            .exclusion
            .as_ref()
            .unwrap()
            .reason()
            .contains("writer")
    );
    assert_eq!(
        preview[3].exclusion,
        Some(Exclusion::OverCap {
            nodes: NODE_CAP_PER_STORE + 2
        })
    );
    assert!(
        preview[3]
            .exclusion
            .as_ref()
            .unwrap()
            .reason()
            .contains("Choose labels")
    );

    plan.sources[3].labels = BTreeSet::from(["Person".to_owned()]);
    let preview = compose::preview(&plan, None, &CancelToken::new()).unwrap();
    assert_eq!(preview[3].exclusion, None);
    assert_eq!(preview[3].nodes, Some(1));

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
fn a_source_checkpoint_makes_the_composition_stale() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(dir.path(), "a", "1.3.0", "CREATE (:Person {id: 1})");
    let b = store(dir.path(), "b", "1.2.0", "CREATE (:Person {id: 1})");
    let composed = compose(&plan(&[&a, &b]));
    assert!(!composed.is_stale());
    let db = relate::Database::open(a.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("CREATE (:Person {id: 2})")
        .unwrap();
    db.checkpoint().unwrap();
    drop(db);
    assert!(composed.is_stale());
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
    assert!(previews.iter().all(|p| p.exclusion.is_none()));
    assert_eq!(previews[1].labels, ["Person", "Release", "Source"]);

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
    let found = compose::provenance(&decision.properties).unwrap();
    assert_eq!(found.sources, ["A", "C"]);
    assert_eq!(found.status.as_deref(), Some("contradicted"));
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
    let (nodes, _) = compose::not_from(&graph, "B");
    assert_eq!(
        graph.nodes.len() - nodes.len(),
        4,
        "Ada, 2.4 and two sources"
    );
}
