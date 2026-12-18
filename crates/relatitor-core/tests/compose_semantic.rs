//! Suggested semantic matches for graph composition
//! (docs/design/graph-composition), with recorded model replies only.
mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use relatitor_core::fleet::compose::{
    self, Endpoint, NodeRef, Plan, Source, StoreCandidates, Suggestion, accept_above, disclose,
    relocate,
};
use relatitor_core::fleet::content::Mapping;
use relatitor_core::fleet::{Registry, Row, Sources};
use relatitor_core::model::{Embedding, RecordedClient, RecordedReply, RecordedRequest, Usage};
use relatitor_core::result::Value;
use relatitor_core::session::{CancelToken, Params, RunOptions};

const SMALL: &str = "text-embedding-3-small";
const LARGE: &str = "text-embedding-3-large";

/// Agent Memory with Concept, whose vectors record `MODEL` when given.
fn ontology(model: Option<&str>) -> String {
    let custom = model.map_or(String::new(), |m| {
        format!("    extensions:\n      custom:\n        embedding_model: {m}\n")
    });
    format!(
        "schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.2.0
id: agent-memory
name: Agent Memory
nodes:
  concept:
    label: Concept
    properties:
      name: {{type: STRING}}
{custom}"
    )
}

fn store(dir: &Path, file: &str, model: Option<&str>, script: &str) -> PathBuf {
    let path = dir.join(file);
    support::builder::build(&path, file, script, Some((file, &ontology(model)))).unwrap();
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

/// The Contents field mapping for Concept, with an optional vector property.
fn concept(property: &str) -> Mapping {
    Mapping {
        label: "Concept".into(),
        name: "name".into(),
        property: property.into(),
        ..Default::default()
    }
}

fn read(plan: &Plan, property: &str) -> Vec<StoreCandidates> {
    let mappings = vec![vec![concept(property)]; plan.sources.len()];
    compose::candidates(plan, &mappings, None, &CancelToken::new()).unwrap()
}

fn embedding(vector: &[f32]) -> RecordedReply {
    RecordedReply::Embedding(Embedding {
        vector: vector.to_vec(),
        usage: Usage::default(),
    })
}

fn sent(model: &str, texts: &[&str]) -> Vec<RecordedRequest> {
    texts
        .iter()
        .map(|t| RecordedRequest::Embedding {
            model: model.into(),
            text: (*t).into(),
        })
        .collect()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

#[test]
fn the_design_example_merges_an_accepted_suggestion() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "planner",
        None,
        "CREATE (:Concept {name: 'export API'})",
    );
    let b = store(
        dir.path(),
        "researcher",
        None,
        "CREATE (:Concept {name: 'legacy download endpoint'})",
    );
    let c = store(
        dir.path(),
        "coder",
        None,
        "CREATE (:Concept {name: 'build cache'})",
    );
    let plan = plan(&[&a, &b, &c]);
    let disclosure = disclose(read(&plan, ""), SMALL).unwrap();
    assert_eq!(disclosure.model, SMALL);
    assert!(!disclosure.reuses_stored_vectors);
    let listed: Vec<_> = disclosure
        .texts
        .iter()
        .map(|d| (d.letter.as_str(), d.label.as_str(), d.text.as_str()))
        .collect();
    assert_eq!(
        listed,
        [
            ("A", "Concept", "export API"),
            ("B", "Concept", "legacy download endpoint"),
            ("C", "Concept", "build cache"),
        ]
    );
    assert_eq!(disclosure.texts[1].path, b.canonicalize().unwrap());

    let client = RecordedClient::new([
        embedding(&[1.0, 0.0, 0.0]),
        embedding(&[0.86, 0.510_294, 0.0]),
        embedding(&[0.0, 0.0, 1.0]),
    ]);
    assert!(client.take_requests().is_empty(), "nothing before approval");
    let suggestions = disclosure
        .approve()
        .suggest(&client, &CancelToken::new())
        .unwrap();
    assert!(
        client.take_requests()
            == sent(
                SMALL,
                &["export API", "legacy download endpoint", "build cache"]
            ),
        "exactly the disclosed texts"
    );
    let best = &suggestions[0];
    assert_eq!(
        (best.left.letter.as_str(), best.left.text.as_str()),
        ("A", "export API")
    );
    assert_eq!(
        (best.right.letter.as_str(), best.right.text.as_str()),
        ("B", "legacy download endpoint")
    );
    assert_eq!(
        (best.left.path.clone(), best.right.path.clone()),
        (a.canonicalize().unwrap(), b.canonicalize().unwrap())
    );
    assert!((best.score - 0.86).abs() < 1e-4, "{}", best.score);

    let accepted = accept_above(&suggestions, 0.8);
    assert_eq!(accepted, std::slice::from_ref(best));
    let composed = compose::compose(
        &Plan {
            matches: accepted.iter().map(Suggestion::pair).collect(),
            ..plan
        },
        None,
        &CancelToken::new(),
    )
    .unwrap();
    let session = composed.open().unwrap();
    let concepts = session
        .run(
            "MATCH (c:Concept) RETURN c.name, c.rt_status, c.rt_sources ORDER BY c.name LIMIT 5",
            Params::new(),
            RunOptions::background(),
        )
        .wait()
        .unwrap()
        .rows;
    let letters = |l: &[&str]| Value::List(l.iter().map(|v| text(v)).collect());
    assert_eq!(
        concepts,
        [
            [text("build cache"), text("added"), letters(&["C"])],
            [text("export API"), text("added"), letters(&["A", "B"])],
        ]
    );
}

#[test]
fn stored_vectors_are_reused_when_every_store_records_the_same_model() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        Some(SMALL),
        "CREATE (:Concept {name: 'export API', embedding: [1.0, 0.0]})",
    );
    let b = store(
        dir.path(),
        "b",
        Some(SMALL),
        "CREATE (:Concept {name: 'legacy download endpoint', embedding: [0.6, 0.8]})",
    );
    let disclosure = disclose(read(&plan(&[&a, &b]), "embedding"), LARGE).unwrap();
    assert_eq!(disclosure.model, SMALL, "the recorded model");
    assert!(disclosure.reuses_stored_vectors);
    assert!(disclosure.texts.is_empty(), "nothing to send");
    let client = RecordedClient::new([]);
    let suggestions = disclosure
        .approve()
        .suggest(&client, &CancelToken::new())
        .unwrap();
    assert!(client.take_requests().is_empty());
    assert_eq!(suggestions.len(), 1);
    assert!((suggestions[0].score - 0.6).abs() < 1e-9);
}

#[test]
fn one_model_embeds_every_candidate_when_stores_record_different_models() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        Some(SMALL),
        "CREATE (:Concept {name: 'export API', embedding: [1.0, 0.0]})",
    );
    let b = store(
        dir.path(),
        "b",
        Some(LARGE),
        "CREATE (:Concept {name: 'legacy download endpoint', embedding: [1.0, 0.0]})",
    );
    let stores = read(&plan(&[&a, &b]), "embedding");
    assert_eq!(
        stores.iter().map(|s| s.model).collect::<Vec<_>>(),
        [Some(SMALL), Some(LARGE)]
    );
    let disclosure = disclose(stores, SMALL).unwrap();
    assert!(!disclosure.reuses_stored_vectors);
    assert_eq!(disclosure.texts.len(), 2, "stored vectors are ignored");
    let client = RecordedClient::new([embedding(&[1.0, 0.0]), embedding(&[0.0, 1.0])]);
    let suggestions = disclosure
        .approve()
        .suggest(&client, &CancelToken::new())
        .unwrap();
    assert!(client.take_requests() == sent(SMALL, &["export API", "legacy download endpoint"]));
    assert_eq!(suggestions[0].score, 0.0, "scored by the one model only");
}

fn suggestion(score: f64) -> Suggestion {
    let end = |store, text: &str| Endpoint {
        node: NodeRef { store, id: 0 },
        letter: String::new(),
        path: PathBuf::new(),
        text: text.into(),
    };
    Suggestion {
        label: "Concept".into(),
        left: end(0, "a"),
        right: end(1, "b"),
        score,
        model: SMALL,
    }
}

#[test]
fn accepting_above_a_threshold_keeps_exactly_the_scores_at_or_above_it() {
    let all: Vec<_> = [0.95, 0.86, 0.85, 0.5].map(suggestion).to_vec();
    let scores = |t| {
        accept_above(&all, t)
            .iter()
            .map(|s| s.score)
            .collect::<Vec<_>>()
    };
    assert_eq!(scores(0.86), [0.95, 0.86]);
    assert_eq!(scores(0.0), [0.95, 0.86, 0.85, 0.5]);
    assert!(scores(0.99).is_empty());
}

#[test]
fn an_accepted_match_is_found_again_by_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(
        dir.path(),
        "a",
        None,
        "CREATE (:Concept {name: 'export API'})",
    );
    let b = store(
        dir.path(),
        "b",
        None,
        "CREATE (:Concept {name: 'legacy download endpoint'})",
    );
    let plan = plan(&[&a, &b]);
    let disclosure = disclose(read(&plan, ""), SMALL).unwrap();
    let client = RecordedClient::new([embedding(&[1.0, 0.0]), embedding(&[1.0, 0.1])]);
    let suggestions = disclosure
        .approve()
        .suggest(&client, &CancelToken::new())
        .unwrap();
    let kept = suggestions[0].accepted(UNIX_EPOCH);
    assert!(kept.left.path < kept.right.path);
    assert_eq!(kept.model, SMALL);

    let fresh = read(&plan, "");
    let (found, missing) = relocate(std::slice::from_ref(&kept), &fresh);
    assert_eq!(found, [suggestions[0].pair()]);
    assert!(missing.is_empty());

    let mut changed = kept.clone();
    changed.right.text = "download endpoint".into();
    let (found, missing) = relocate(&[changed.clone()], &fresh);
    assert!(found.is_empty());
    assert_eq!(missing, [changed]);
}
