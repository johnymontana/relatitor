//! Evidence stays in one read-only snapshot, including when an agent's
//! description of its graph differs from the data.
#[path = "support/store.rs"]
mod store;

use relatitor_core::{
    engine::RelateEngine,
    fleet::evidence::{self, Field, Outcome, Step},
    result::Value,
    session::{Location, Params, RunOptions, Session},
};
use std::path::Path;
use store::agent_context;

fn open(path: &Path) -> Session {
    Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap()
}

fn id(session: &Session, key: &str) -> i64 {
    let rows = session
        .run(
            "MATCH (n) WHERE n.id = $key RETURN id(n) LIMIT 1",
            Params::from([("key".into(), Value::String(key.into()))]),
            RunOptions::background(),
        )
        .wait()
        .unwrap();
    let Value::Integer(id) = rows.rows[0][0] else {
        panic!()
    };
    id
}

#[test]
fn follow_the_docs_claim_and_not_the_unrelated_mention() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let before = std::fs::read(&stores.docs).unwrap();
    let docs = open(&stores.docs);
    let report = evidence::inspect(&docs).wait().unwrap();
    let suggestion = &report.suggestions[0];
    let mapping = &suggestion.mapping;
    assert_eq!(mapping.claim, Field::new("Statement", "text"));
    assert_eq!(mapping.steps.len(), 2);
    let reasons = suggestion.reasons.join(" ");
    for words in [
        "extracted claim",
        "STRING",
        "original source",
        "CITES",
        "Decision",
    ] {
        assert!(reasons.contains(words), "{reasons}");
    }
    let hit = id(&docs, "S-1");
    let evidence = evidence::trace(&docs, hit, Some(mapping.clone()))
        .wait()
        .unwrap();
    let path = &evidence.paths[0];
    assert_eq!(path.outcome, Outcome::Source);
    assert_eq!(evidence.paths.len(), 1);
    assert_eq!(path.steps[0].relationship.rel_type, "EXTRACTED_FROM");
    assert_eq!(path.steps[0].record.reference.as_deref(), Some("M-8"));
    let decision = &path.steps[1].record;
    assert_eq!(decision.reference.as_deref(), Some("D-17"));
    assert_eq!(decision.project.as_deref(), Some("Exporter"));
    assert_eq!(decision.release.as_deref(), Some("2.4"));
    assert_eq!(decision.date.as_deref(), Some("2026-11-30"));
    assert_eq!(
        decision.text("text"),
        Some("Keep the legacy download endpoint available through 2.4")
    );
    assert!(
        evidence
            .neighbours
            .iter()
            .any(|n| n.record.reference.as_deref() == Some("M-9"))
    );
    assert!(
        report
            .confirm(
                mapping.claim.clone(),
                vec![Step {
                    rel_type: "MENTIONS".into(),
                    forward: true,
                    source: Field::new("Message", "text")
                }]
            )
            .is_err()
    );
    let coding = open(&stores.coding);
    assert!(
        evidence::inspect(&coding)
            .wait()
            .unwrap()
            .validate(mapping)
            .is_err()
    );
    drop(docs);
    assert_eq!(before, std::fs::read(&stores.docs).unwrap());
}

// Build only in a fresh directory. The engine validates a stored ontology
// but does not require its declarations to agree with the graph.
fn graph(dir: &Path, script: &str, ontology: Option<&str>) -> Session {
    std::fs::create_dir(dir).unwrap();
    std::fs::write(dir.join("graph.cypher"), script).unwrap();
    let file = ontology.map(|doc| {
        std::fs::write(dir.join("roles.yaml"), doc).unwrap();
        "roles.yaml"
    });
    let path = dir.join("graph.rl");
    store::build_store(dir, "graph.cypher", file, &path).unwrap();
    open(&path)
}

const DOC: &str = include_str!("../../../fixtures/src/agent-context/docs.yaml");

fn source(kind: &str, forward: bool, label: &str, property: &str) -> Step {
    Step {
        rel_type: kind.into(),
        forward,
        source: Field::new(label, property),
    }
}

#[test]
fn reversed_relationship_requires_correction_and_reuse_checks_meaning() {
    let temp = tempfile::tempdir().unwrap();
    let script = "CREATE (s:Statement {id:'S', text:'claim'}), (m:Message {text:'source'}), \
        (m)-[:EXTRACTED_FROM]->(s)";
    let db = graph(&temp.path().join("one"), script, Some(DOC));
    let report = evidence::inspect(&db).wait().unwrap();
    let claim = report.suggestions[0].mapping.claim.clone();
    assert!(report.suggestions[0].mapping.steps.is_empty());
    assert!(report.gaps.iter().any(|g| g.contains("EXTRACTED_FROM")));
    let mut step = source("EXTRACTED_FROM", true, "Message", "text");
    assert!(report.confirm(claim.clone(), vec![step.clone()]).is_err());
    step.forward = false;
    let fixed = report.confirm(claim, vec![step]).unwrap();
    let saved = serde_json::to_string(&fixed).unwrap();
    let trace = evidence::trace(
        &db,
        id(&db, "S"),
        Some(serde_json::from_str(&saved).unwrap()),
    )
    .wait()
    .unwrap();
    let link = &trace.paths[0].steps[0];
    assert!(!link.forward);
    assert_eq!(link.relationship.start, link.record.node.id);
    assert_eq!(link.relationship.end, trace.hit.node.id);
    assert_eq!(trace.paths[0].outcome, Outcome::Source);

    let changed = DOC.replace("original source message", "unrelated message");
    let other = graph(&temp.path().join("two"), script, Some(&changed));
    let trace = evidence::trace(&other, id(&other, "S"), Some(fixed))
        .wait()
        .unwrap();
    assert_eq!(trace.paths[0].outcome, Outcome::UnknownRoles);
    assert!(trace.mapping_issue.unwrap().contains("ontology changed"));
    assert_eq!(trace.neighbours.len(), 1);
}

#[test]
fn keep_two_paths_to_one_decision_and_distinguish_missing_links_and_text() {
    let temp = tempfile::tempdir().unwrap();
    let db = graph(
        &temp.path().join("docs"),
        "
        CREATE (s:Statement {id:'S', text:'claim'}), (unlinked:Statement {id:'U', text:'summary'}),
            (m:Message {text:'one'}), (n:Message {text:'two'}), (p:Message {text:'partial'}),
            (d:Decision {id:'D-17', text:'original'}), (blank:Decision {id:'D-18'}),
            (s)-[:EXTRACTED_FROM]->(m)-[:CITES]->(d),
            (s)-[:EXTRACTED_FROM]->(n)-[:CITES]->(d),
            (s)-[:EXTRACTED_FROM]->(p), (n)-[:CITES]->(blank),
            (unlinked)-[:MENTIONS]->(m)",
        Some(DOC),
    );
    let report = evidence::inspect(&db).wait().unwrap();
    let trace = |key| {
        evidence::trace(
            &db,
            id(&db, key),
            Some(report.suggestions[0].mapping.clone()),
        )
        .wait()
        .unwrap()
    };
    let linked = trace("S");
    assert!(!linked.truncated);
    let sources: Vec<_> = linked
        .paths
        .iter()
        .filter(|p| p.outcome == Outcome::Source)
        .collect();
    assert_eq!(sources.len(), 2);
    assert_ne!(
        sources[0].steps[0].record.node.id,
        sources[1].steps[0].record.node.id
    );
    assert!(
        sources
            .iter()
            .all(|p| p.steps[1].record.reference.as_deref() == Some("D-17"))
    );
    let missing = linked
        .paths
        .iter()
        .find(|p| p.outcome == Outcome::MissingLink)
        .unwrap();
    assert_eq!(missing.steps.len(), 1);
    assert_eq!(missing.steps[0].record.text("text"), Some("partial"));
    assert!(
        linked
            .paths
            .iter()
            .any(|p| p.outcome == Outcome::MissingText)
    );
    let unlinked = trace("U");
    assert_eq!(unlinked.paths[0].outcome, Outcome::MissingLink);
    assert!(unlinked.paths[0].steps.is_empty());
    assert_eq!(unlinked.neighbours[0].relationship.rel_type, "MENTIONS");
}

#[test]
fn custom_graph_with_quoted_identifiers_and_no_declarations() {
    let temp = tempfile::tempdir().unwrap();
    let script = "CREATE (c:`Test Check` {id:'C', `check``summary`:'pass', score:5}), \
        (log:`Run Log` {`raw body`:'  original  ', reference:'R-1'}), \
        (log)-[:`REP``ORTS`]->(c)";
    let db = graph(&temp.path().join("run"), script, None);
    let report = evidence::inspect(&db).wait().unwrap();
    assert!(report.suggestions.is_empty());
    assert!(report.gaps[0].contains("No stored ontology"));
    let claim = Field::new("Test Check", "check`summary");
    assert!(report.fields.contains(&claim));
    assert!(!report.fields.contains(&Field::new("Test Check", "score")));
    let hit = id(&db, "C");
    let generic = evidence::trace(&db, hit, None).wait().unwrap();
    assert_eq!(generic.paths[0].outcome, Outcome::UnknownRoles);
    assert_eq!(
        generic.neighbours[0].record.text("raw body"),
        Some("  original  ")
    );
    let step = source("REP`ORTS", false, "Run Log", "raw body");
    let mapping = report.confirm(claim.clone(), vec![step]).unwrap();
    let again = graph(&temp.path().join("another"), script, None);
    let trace = evidence::trace(&again, id(&again, "C"), Some(mapping.clone()))
        .wait()
        .unwrap();
    assert_eq!(trace.hit.field, Some(claim));
    let link = &trace.paths[0].steps[0];
    assert_eq!(link.record.field, Some(Field::new("Run Log", "raw body")));
    assert_eq!(link.record.reference.as_deref(), Some("R-1"));
    assert!(!link.forward);
    let changed = graph(
        &temp.path().join("changed"),
        &script.replace("'  original  '", "4"),
        None,
    );
    let problem = evidence::inspect(&changed)
        .wait()
        .unwrap()
        .validate(&mapping)
        .unwrap_err();
    assert!(problem.contains("INTEGER"));
}

#[test]
fn cycles_are_local_to_a_path_and_both_reads_have_limits() {
    let temp = tempfile::tempdir().unwrap();
    let db = graph(
        &temp.path().join("cycle"),
        "
        CREATE (s:Item {id:'S', text:'start'}), (n:Item {text:'other'}),
            (s)-[:BACK]->(n)-[:BACK]->(s);
        MATCH (s:Item {id:'S'}) UNWIND range(1, 80) AS i
        CREATE (s)-[:REF]->(:Item {text:toString(i)})",
        None,
    );
    let report = evidence::inspect(&db).wait().unwrap();
    let claim = Field::new("Item", "text");
    let twice = vec![source("BACK", true, "Item", "text"); 2];
    let hit = id(&db, "S");
    let map = report.confirm(claim.clone(), twice).unwrap();
    let cycle = evidence::trace(&db, hit, Some(map)).wait().unwrap();
    assert_eq!(cycle.paths[0].outcome, Outcome::Cycle);
    assert_eq!(cycle.paths[0].steps.len(), 2);
    assert!(!cycle.truncated);
    let step = source("REF", true, "Item", "text");
    assert!(
        report
            .confirm(claim.clone(), vec![step.clone(); evidence::MAX_STEPS + 1])
            .is_err()
    );
    let map = report.confirm(claim, vec![step]).unwrap();
    let bounded = evidence::trace(&db, hit, Some(map)).wait().unwrap();
    assert_eq!(bounded.paths.len(), evidence::MAX_PATHS);
    assert!(bounded.truncated);
    assert!(bounded.neighbours_truncated);
    assert_eq!(
        bounded.neighbours.len(),
        relatitor_core::inspect::NEIGHBOUR_PAGE
    );
}

#[test]
fn generic_fields_survive_wrong_types_and_ambiguous_descriptions() {
    let temp = tempfile::tempdir().unwrap();
    let script = "CREATE (s:Statement {text:'lead'}), (m:Message {text:'source'}), (s)-[:EXTRACTED_FROM]->(m)";
    let contrary = DOC.replace(
        "Links a claim to its original source message.",
        "This is not a source.",
    );
    let db = graph(&temp.path().join("ambiguous"), script, Some(&contrary));
    let report = evidence::inspect(&db).wait().unwrap();
    assert!(report.suggestions[0].mapping.steps.is_empty());
    let wrong = DOC.replace(
        "STRING, description: The extracted",
        "INTEGER, description: The extracted",
    );
    let db = graph(&temp.path().join("wrong"), script, Some(&wrong));
    let report = evidence::inspect(&db).wait().unwrap();
    assert!(report.suggestions.is_empty());
    assert!(report.gaps.iter().any(|g| g.contains("INTEGER")));
    let field = Field::new("Statement", "text");
    assert!(report.fields.contains(&field));
    let mixed = format!("{script}; CREATE (:Statement {{text:5}})");
    let db = graph(&temp.path().join("mixed"), &mixed, Some(DOC));
    let report = evidence::inspect(&db).wait().unwrap();
    assert!(report.fields.contains(&field));
    assert!(report.suggestions.is_empty());
    assert!(report.confirm(field, Vec::new()).is_err());
}
