//! Suggested semantic matches for graph composition
//! (docs/design/graph-composition), with local model replies only.
mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use relatitor_core::fleet::compose::{self, Plan, StoreCandidates, accept_above, disclose};
use relatitor_core::model::{Embedding, ModelClient, ModelError, Prompt, Usage};
use relatitor_core::result::Value;
use relatitor_core::session::{CancelToken, Params, RunOptions};
use support::compose::plan;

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

fn read(plan: &Plan) -> Vec<StoreCandidates> {
    compose::candidates(plan, None, &CancelToken::new()).unwrap()
}

/// Embeds each text to its own vector, whatever order the requests arrive
/// in, and records every text sent.
struct ByText {
    vectors: HashMap<&'static str, Vec<f32>>,
    sent: Mutex<Vec<(String, String)>>,
}

impl ByText {
    fn new(vectors: impl IntoIterator<Item = (&'static str, Vec<f32>)>) -> Self {
        Self {
            vectors: vectors.into_iter().collect(),
            sent: Mutex::default(),
        }
    }

    /// The (model, text) pairs sent so far, in order of text.
    fn sent(&self) -> Vec<(String, String)> {
        let mut sent = self.sent.lock().unwrap().clone();
        sent.sort_by(|a, b| a.1.cmp(&b.1));
        sent
    }
}

impl ModelClient for ByText {
    fn stream(
        &self,
        _: &Prompt,
        _: &CancelToken,
        _: &mut dyn FnMut(&str),
    ) -> Result<Usage, ModelError> {
        Err(ModelError::InvalidResponse)
    }

    fn embed(&self, model: &str, text: &str, _: &CancelToken) -> Result<Embedding, ModelError> {
        self.sent.lock().unwrap().push((model.into(), text.into()));
        let vector = self.vectors.get(text).ok_or(ModelError::InvalidResponse)?;
        Ok(Embedding {
            vector: vector.clone(),
            usage: Usage::default(),
        })
    }
}

/// The (model, text) pairs, in order of text.
fn sent(model: &str, texts: &[&str]) -> Vec<(String, String)> {
    let mut sent: Vec<(String, String)> =
        texts.iter().map(|t| (model.into(), (*t).into())).collect();
    sent.sort_by(|a, b| a.1.cmp(&b.1));
    sent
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

    let client = ByText::new([
        ("export API", vec![1.0, 0.0, 0.0]),
        ("legacy download endpoint", vec![0.86, 0.510_294, 0.0]),
        ("build cache", vec![0.0, 0.0, 1.0]),
    ]);
    assert!(client.sent().is_empty(), "nothing before approval");
    let suggestions = disclosure
        .approve()
        .suggest(&client, &CancelToken::new())
        .unwrap();
    assert_eq!(
        client.sent(),
        sent(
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
            matches: accepted.iter().map(|s| s.accepted()).collect(),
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
    let client = ByText::new([
        ("export API", vec![1.0, 0.0]),
        ("legacy download endpoint", vec![1.0, 0.1]),
    ]);
    let suggestions = disclosure
        .approve()
        .suggest(&client, &CancelToken::new())
        .unwrap();
    let kept = suggestions[0].accepted();
    assert!(kept.left.path < kept.right.path);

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

#[test]
fn a_saved_match_requires_both_reviewed_files_after_fresh_selection() {
    use relatitor_core::engine::RelateEngine;
    use relatitor_core::operate::clone::count_store;
    use relatitor_core::settings::{Composition, SettingsStore};

    let dir = tempfile::tempdir().unwrap();
    let settings = tempfile::tempdir().unwrap();
    let a = store(dir.path(), "a", "CREATE (:Concept {name: 'one'})");
    let b = store(dir.path(), "b", "CREATE (:Concept {name: 'two'})");
    let client = ByText::new([("one", vec![1.0, 0.0]), ("two", vec![1.0, 0.0])]);
    let approval = disclose(read(&plan(&[&a, &b])), SMALL).unwrap().approve();
    let suggestions = approval.suggest(&client, &CancelToken::new()).unwrap();
    let saved = Composition {
        ontology_name: "Agent Memory".into(),
        matches: vec![suggestions[0].accepted()],
    };
    let save = || {
        let store = SettingsStore::at(settings.path());
        store.save_composition(&saved).unwrap();
        store.store_path()
    };
    let check = |merged| {
        let store = SettingsStore::at(settings.path());
        let matches = store.composition("Agent Memory").unwrap().unwrap().matches;
        assert_eq!(matches.len(), 1);
        let selected = Plan {
            matches,
            ..plan(&[&a, &b])
        };
        let graph =
            compose::compose(&selected, Some(&store.store_path()), &CancelToken::new()).unwrap();
        let count = count_store(&RelateEngine, graph.path()).unwrap().nodes;
        if merged {
            assert!(graph.missing.is_empty());
            assert_eq!(count, 1);
        } else {
            assert_eq!(graph.missing, selected.matches);
            assert_eq!(count, 2);
        }
    };
    let path = save();
    check(true);

    // Earlier draft builds saved only paths and names. They remain visible
    // as unresolved, even if both names still match perfectly.
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query("MATCH (m:AcceptedMatch) REMOVE m.left_file, m.right_file")
            .unwrap();
    }
    check(false);

    // Even a save completing late must keep the identity from review.
    std::fs::rename(&b, dir.path().join("old")).unwrap();
    store(dir.path(), "b", "CREATE (:Concept {name: 'two'})");
    save();
    check(false);

    let approval = disclose(read(&plan(&[&a, &b])), SMALL).unwrap().approve();
    let mut fresh = approval.suggest(&client, &CancelToken::new()).unwrap()[0].accepted();
    assert_ne!(fresh, saved.matches[0]);
    assert!(fresh.same_pair(&saved.matches[0]));
    fresh.right.text = "unrelated".into();
    assert!(!fresh.same_pair(&saved.matches[0]));
}

#[test]
fn replacing_a_disclosed_source_cancels_every_embedding_before_send() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(dir.path(), "a", "CREATE (:Concept {name:'one'})");
    let b = store(dir.path(), "b", "CREATE (:Concept {name:'two'})");
    let approval = disclose(read(&plan(&[&a, &b])), SMALL).unwrap().approve();
    std::fs::rename(&b, dir.path().join("old")).unwrap();
    store(dir.path(), "b", "CREATE (:Concept {name:'two'})");
    let client = ByText::new([("one", vec![1.0, 0.0]), ("two", vec![1.0, 0.0])]);
    assert!(approval.suggest(&client, &CancelToken::new()).is_err());
    assert!(client.sent().is_empty());
}

#[test]
fn an_excluded_store_contributes_no_disclosed_text() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(dir.path(), "a", "CREATE (:Concept {name: 'export API'})");
    let b = store(
        dir.path(),
        "b",
        "CREATE (:Concept {name: 'legacy download endpoint', rt_status: 'agreed'})",
    );
    let c = store(dir.path(), "c", "CREATE (:Concept {name: 'build cache'})");
    assert!(disclose(read(&plan(&[&a, &b])), SMALL).is_err());
    let disclosure = disclose(read(&plan(&[&a, &b, &c])), SMALL).unwrap();
    let listed: Vec<_> = disclosure
        .texts
        .iter()
        .map(|d| (d.letter.as_str(), d.text.as_str()))
        .collect();
    assert_eq!(listed, [("A", "export API"), ("C", "build cache")]);
}
