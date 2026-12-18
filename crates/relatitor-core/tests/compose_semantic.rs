//! Suggested semantic matches for graph composition
//! (docs/design/graph-composition), with recorded model replies only.
mod support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use relatitor_core::fleet::compose::{
    self, Endpoint, NodeRef, Plan, Source, StoreCandidates, Suggestion, accept_above, disclose,
};
use relatitor_core::fleet::{Registry, Row, Sources};
use relatitor_core::model::{Embedding, RecordedClient, RecordedReply, RecordedRequest, Usage};
use relatitor_core::result::Value;
use relatitor_core::session::{CancelToken, Params, RunOptions};

const SMALL: &str = "text-embedding-3-small";

/// Agent Memory with Concept.
const ONTOLOGY: &str = "schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.2.0
id: agent-memory
name: Agent Memory
nodes:
  concept:
    label: Concept
    properties:
      name: {type: STRING}
";

fn store(dir: &Path, file: &str, script: &str) -> PathBuf {
    let path = dir.join(file);
    support::builder::build(&path, file, script, Some((file, ONTOLOGY))).unwrap();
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

fn read(plan: &Plan) -> Vec<StoreCandidates> {
    compose::candidates(plan, None, &CancelToken::new()).unwrap()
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
        "CREATE (:Concept {name: 'export API'})",
    );
    let b = store(
        dir.path(),
        "researcher",
        "CREATE (:Concept {name: 'legacy download endpoint'})",
    );
    let c = store(
        dir.path(),
        "coder",
        "CREATE (:Concept {name: 'build cache'})",
    );
    let plan = plan(&[&a, &b, &c]);
    let disclosure = disclose(read(&plan), SMALL).unwrap();
    assert_eq!(disclosure.model, SMALL);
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
            matches: accepted.iter().map(|s| s.accepted(UNIX_EPOCH)).collect(),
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
fn a_match_whose_node_was_renamed_is_reported_and_not_merged() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(dir.path(), "a", "CREATE (:Concept {name: 'export API'})");
    let b = store(
        dir.path(),
        "b",
        "CREATE (:Concept {name: 'legacy download endpoint'})",
    );
    let plan = plan(&[&a, &b]);
    let disclosure = disclose(read(&plan), SMALL).unwrap();
    let client = RecordedClient::new([embedding(&[1.0, 0.0]), embedding(&[1.0, 0.1])]);
    let suggestions = disclosure
        .approve()
        .suggest(&client, &CancelToken::new())
        .unwrap();
    let kept = suggestions[0].accepted(UNIX_EPOCH);
    assert!(kept.left.path < kept.right.path);
    assert_eq!(kept.model, SMALL);

    let sources = |plan: &Plan| {
        let composed = compose::compose(plan, None, &CancelToken::new()).unwrap();
        let session = composed.open().unwrap();
        let rows = session
            .run(
                "MATCH (c:Concept) RETURN c.rt_sources ORDER BY c.name LIMIT 5",
                Params::new(),
                RunOptions::background(),
            )
            .wait()
            .unwrap()
            .rows;
        (rows, composed.missing.clone())
    };
    let letters = |l: &[&str]| vec![Value::List(l.iter().map(|v| text(v)).collect())];
    let matched = Plan {
        matches: vec![kept.clone()],
        ..plan.clone()
    };
    assert_eq!(sources(&matched), (vec![letters(&["A", "B"])], vec![]));

    let db = relate::Database::open(b.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("MATCH (c:Concept) SET c.name = 'download endpoint'")
        .unwrap();
    db.checkpoint().unwrap();
    drop(db);
    let (rows, missing) = sources(&matched);
    assert_eq!(rows, [letters(&["B"]), letters(&["A"])], "not merged");
    assert_eq!(missing, [kept], "reported");
}
