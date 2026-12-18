//! Release 2.4 across three fresh Fleet stores. Only the embedding is recorded.
mod support;

use std::path::Path;

use relatitor_core::{
    engine::RelateEngine,
    explore::meaning::{MODELS, Source, resolve},
    inspect::similar::{VectorIndexChoice, find_similar},
    model::{Embedding, RecordedClient, RecordedReply},
    ontology::{self, Document},
    result::Value,
    session::{CancelToken, Location, Params, RunOptions, Session},
};
use support::builder::{AGENT_QUERY, AGENT_VECTOR, agent_context, engine_counts};

fn open(path: &Path, name: &str, version: &str) -> Session {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let yaml = ontology::get(&session, RunOptions::background())
        .wait()
        .unwrap()
        .expect("stored ontology");
    let doc = Document::parse(yaml).unwrap();
    assert_eq!(doc.model().name, name);
    assert_eq!(doc.model().version, version);
    session
}

#[test]
fn follow_a_semantic_hit_to_the_decision_and_check_the_task_and_test_result() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let docs = open(&stores.docs, "Agent Memory", "1.2.0");
    let coding = open(&stores.coding, "Agent Memory", "1.3.0");
    let run = open(&stores.compatibility, "Test Results", "1.0.0");

    let options = RunOptions::background();
    let choice = VectorIndexChoice {
        index: "statement_embedding".into(),
        label: "Statement".into(),
        property: "embedding".into(),
    };
    let target = resolve(&docs, choice, None, options).wait().unwrap();
    assert_eq!(target.model, Some((MODELS[0].into(), Source::Ontology)));
    let client = RecordedClient::new([RecordedReply::Embedding(Embedding {
        vector: AGENT_VECTOR.to_vec(),
        usage: Default::default(),
    })]);
    let request = target
        .embed(&client, AGENT_QUERY, &CancelToken::new())
        .unwrap();
    let hits = find_similar(&docs, &request, options).wait().unwrap();
    let statement = &hits[0].node.properties;
    let claim = "Keep the legacy download endpoint available through 2.4";
    assert_eq!(statement["id"], Value::String("S-1".into()));
    assert_eq!(statement["text"], Value::String(claim.into()));
    assert!(!claim.to_lowercase().contains(&AGENT_QUERY.to_lowercase()));

    let source = docs
        .run(
            "MATCH (s:Statement {id: $id})-[:EXTRACTED_FROM]->(m:Message)-[:CITES]->(d:Decision), \
             (s)-[:MENTIONS]->(other:Message) RETURN m.id, d.id, d.text, other.id LIMIT 2",
            Params::from([("id".into(), statement["id"].clone())]),
            options,
        )
        .wait()
        .unwrap();
    assert_eq!(
        source.rows,
        [["M-8", "D-17", claim, "M-9"].map(|s| Value::String(s.into()))]
    );

    let task = coding
        .run(
            "MATCH (:Note)-[:ABOUT]->(t:Task {id: $id}) RETURN t.title, t.status LIMIT 2",
            Params::from([("id".into(), Value::String("T-42".into()))]),
            options,
        )
        .wait()
        .unwrap();
    assert_eq!(
        task.rows,
        [["Remove export API in 2.4", "Open"].map(|s| Value::String(s.into()))]
    );

    assert_eq!(
        engine_counts("run-81", &stores.compatibility)
            .unwrap()
            .indexes,
        0
    );
    let result = run
        .run(
            "MATCH (r:TestResult) WHERE toLower(r.result) CONTAINS toLower($query) \
             RETURN r.result LIMIT 2",
            Params::from([("query".into(), Value::String(AGENT_QUERY.into()))]),
            options,
        )
        .wait()
        .unwrap();
    assert_eq!(
        result.rows,
        [[Value::String(
            "Export API compatibility test passed.".into()
        )]]
    );
}

#[test]
fn fixture_seed_failure_names_the_repository_relative_script() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("basic.cypher"), "INVALID STATEMENT").unwrap();
    let error = support::builder::build_all(temp.path(), &temp.path().join("out"))
        .expect_err("invalid basic fixture");
    assert!(
        error
            .0
            .starts_with("fixtures/src/basic.cypher: statement 1 failed:"),
        "{error}"
    );
}

#[test]
fn fixture_seed_failure_names_the_ontology_separately_from_the_script() {
    let temp = tempfile::tempdir().unwrap();
    for name in ["basic", "typed", "vectors", "document"] {
        std::fs::write(
            temp.path().join(format!("{name}.cypher")),
            "CREATE (:Synthetic {name: 'fixture'});",
        )
        .unwrap();
    }
    std::fs::write(temp.path().join("ontology.yaml"), "[").unwrap();
    let error = support::builder::build_all(temp.path(), &temp.path().join("out"))
        .expect_err("invalid fixture ontology");
    assert!(
        error
            .0
            .starts_with("fixtures/src/ontology.yaml: db.ontology.set failed:"),
        "{error}"
    );
}
