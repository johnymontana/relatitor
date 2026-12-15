//! Fleet semantic search uses temporary stores and recorded embeddings only.
mod support;

use std::path::Path;

use relatitor_core::{
    explore::meaning::{MODELS, Source},
    fleet::{
        Registry, Row, Sources, Status,
        meaning::{Database, Issue, State, check},
    },
    inspect::similar::SimilarHit,
    model::{
        Embedding, ModelClient, ModelError, Prompt, RecordedClient, RecordedReply, RecordedRequest,
        Usage,
    },
    result::Value,
    session::CancelToken,
    settings::{
        MemorySecrets, ModelProvider, SecretKey, SecretValue, Secrets, SettingsStore, StoreIdentity,
    },
};
use support::builder::{AGENT_QUERY, AGENT_VECTOR, agent_context, run_script};

const INDEX: &str = "CREATE VECTOR INDEX items FOR (n:Item) ON (n.embedding)
    OPTIONS {indexConfig:{`vector.dimensions`:4,`vector.similarity_function`:'cosine'}}";
const SMALL: &str = "CREATE (:Item {embedding: vector([0.5,1.0,0.5,-0.5],4,FLOAT32),
    embeddingModel:' openai/text-embedding-3-small ', text:'private content'})";

fn write(path: &Path, statements: &[&str]) {
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    run_script(&mut db.connect().unwrap(), &statements.join(";\n")).unwrap();
    db.checkpoint().unwrap();
}

fn row(path: &Path) -> Row {
    Registry::default()
        .scan(&Sources {
            recents: vec![path.to_owned()],
            ..Sources::default()
        })
        .rows
        .pop()
        .unwrap()
}

fn secrets() -> MemorySecrets {
    let secrets = MemorySecrets::new();
    secrets
        .set(
            SecretKey::ApiKey(ModelProvider::OpenAi),
            &SecretValue::new("offline"),
        )
        .unwrap();
    secrets
}

fn reply(vector: &[f32]) -> RecordedReply {
    RecordedReply::Embedding(Embedding {
        vector: vector.to_vec(),
        usage: Usage::default(),
    })
}

fn request(model: &str, text: &str) -> RecordedRequest {
    RecordedRequest::Embedding {
        model: model.into(),
        text: text.into(),
    }
}

fn states(db: &Database) -> &State {
    &db.result.as_ref().unwrap().indexes[0].state
}

fn hits(state: &State) -> &[SimilarHit] {
    match state {
        State::Complete(hits) => hits,
        other => panic!("expected local hits, got {other:?}"),
    }
}

#[test]
fn one_payload_for_shared_models_and_attributed_paraphrase_matches() {
    let temp = tempfile::tempdir().unwrap();
    let stores = agent_context(&temp.path().join("stores")).unwrap();
    let other = temp.path().join("another.rl");
    write(&other, &[INDEX, SMALL]);
    let mut busy = row(&stores.coding);
    busy.status = Status::WriterActive;
    let rows = [
        row(&other),
        row(&stores.compatibility),
        busy,
        row(&stores.docs),
    ];
    let cancel = CancelToken::new();
    let client = RecordedClient::new([reply(&AGENT_VECTOR)]);
    let plan = check(&rows, None, &secrets(), &cancel);
    assert_eq!(plan.models(), [MODELS[0]]);
    let docs = &plan.databases()[3].result.as_ref().unwrap().indexes[0];
    assert_eq!(
        docs.target.as_ref().unwrap().model,
        Some((MODELS[0].into(), Source::Ontology))
    );
    assert!(!docs.can_choose_model());
    assert_eq!(
        docs.choice.title(),
        "statement_embedding · Statement.embedding"
    );
    for text in [None, Some("  ")] {
        let result = plan.submit(text, &client, &cancel);
        assert!(matches!(
            states(&result[0]),
            State::Unavailable(Issue::NotRequested)
        ));
    }
    assert!(client.take_requests().is_empty());
    let result = plan.submit(Some(AGENT_QUERY), &client, &cancel);
    assert!(client.take_requests() == [request(MODELS[0], AGENT_QUERY)]);
    assert_eq!(
        result.iter().map(|db| &db.row).collect::<Vec<_>>(),
        rows.iter().collect::<Vec<_>>()
    );
    assert_eq!(hits(states(&result[0])).len(), 1);
    assert_eq!(result[1].result.as_ref().unwrap_err(), &Issue::NoIndex);
    assert!(matches!(result[2].result, Err(Issue::Unchecked(_))));
    let matched = &hits(states(&result[3]))[0];
    assert!(matched.score > 0.99);
    assert_eq!(matched.node.properties["id"], Value::String("S-1".into()));
    assert_eq!(
        matched.node.properties["text"],
        Value::String("Keep the legacy download endpoint available through 2.4".into())
    );
}

#[test]
fn distinct_models_share_neither_scores_nor_failures() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("several.rl");
    write(
        &path,
        &[
            INDEX,
            SMALL,
            "CREATE VECTOR INDEX alpha FOR (n:Doc) ON (n.v) OPTIONS {indexConfig:{`vector.dimensions`:4}}",
            "UNWIND range(1,12) AS i CREATE (:Doc {v: vector([0.5,1.0,0.5,-0.5],4,FLOAT32), embedding_model:'openai:text-embedding-3-large'})",
            "CREATE VECTOR INDEX wide FOR (n:Wide) ON (n.v) OPTIONS {indexConfig:{`vector.dimensions`:5}}",
            "CREATE (:Wide {v: vector([1.0,1.0,1.0,1.0,1.0],5,FLOAT32), embedding_model:'text-embedding-3-small'})",
        ],
    );
    let cancel = CancelToken::new();
    let plan = check(&[row(&path)], None, &secrets(), &cancel);
    assert_eq!(plan.models(), [MODELS[1], MODELS[0]]);
    let text = "  export API  ";
    let client = RecordedClient::new([
        reply(&AGENT_VECTOR),
        reply(&AGENT_VECTOR),
        RecordedReply::Error(ModelError::Network),
        reply(&AGENT_VECTOR),
        reply(&AGENT_VECTOR),
        RecordedReply::Error(ModelError::Timeout),
    ]);
    for attempt in 0..3 {
        let result = plan.submit(Some(text), &client, &cancel);
        assert!(client.take_requests() == [request(MODELS[1], text), request(MODELS[0], text)]);
        let indexes = &result[0].result.as_ref().unwrap().indexes;
        assert_eq!(
            indexes
                .iter()
                .map(|i| i.choice.index.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "items", "wide"]
        );
        if attempt == 1 {
            assert!(matches!(
                indexes[0].state,
                State::Unavailable(Issue::Failed(_))
            ));
        } else {
            let top = hits(&indexes[0].state);
            assert_eq!(top.len(), 10);
            assert!(top.windows(2).all(|pair| pair[0].node.id < pair[1].node.id));
        }
        if attempt == 2 {
            for index in &indexes[1..] {
                assert!(
                    matches!(&index.state, State::Unavailable(Issue::Failed(reason)) if reason == &ModelError::Timeout.to_string())
                );
            }
        } else {
            assert_eq!(hits(&indexes[1].state).len(), 1);
            assert!(
                matches!(&indexes[2].state, State::Unavailable(Issue::Failed(reason))
                if reason.contains("4 dimensions") && reason.contains("requires 5"))
            );
        }
    }
}

#[test]
fn a_confirmed_choice_and_local_recheck_enable_search_without_persisting_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unknown.rl");
    write(
        &path,
        &[
            INDEX,
            "CREATE (:Item {embedding:vector([1.0,0.0,0.0,0.0],4,FLOAT32)})",
        ],
    );
    let rows = [row(&path)];
    let settings = SettingsStore::at(dir.path().join("isolated"));
    let secrets = MemorySecrets::new();
    let cancel = CancelToken::new();
    let client = RecordedClient::new([reply(&AGENT_VECTOR)]);
    let local = check(&rows, Some(&settings), &secrets, &cancel);
    let report = local.databases()[0].result.as_ref().unwrap();
    assert!(matches!(
        report.indexes[0].state,
        State::Unavailable(Issue::UnknownModel)
    ));
    assert!(report.indexes[0].sparse);
    assert_eq!(
        report.remember(&settings, "untrusted"),
        Err(Issue::Unsupported)
    );
    report.remember(&settings, MODELS[0]).unwrap();
    settings.flush().unwrap();
    let missing = check(&rows, Some(&settings), &secrets, &cancel);
    assert!(matches!(
        states(&missing.databases()[0]),
        State::Unavailable(Issue::Key(ModelError::MissingKey))
    ));
    for plan in [&local, &missing] {
        assert!(plan.models().is_empty());
        plan.submit(Some(AGENT_QUERY), &client, &cancel);
    }
    assert!(client.take_requests().is_empty());
    secrets
        .set(
            SecretKey::ApiKey(ModelProvider::OpenAi),
            &SecretValue::new("offline"),
        )
        .unwrap();
    let ready = check(&rows, Some(&settings), &secrets, &cancel);
    assert_eq!(ready.models(), [MODELS[0]]);
    assert!(client.take_requests().is_empty());
    let result = ready.submit(Some(AGENT_QUERY), &client, &cancel);
    assert_eq!(hits(states(&result[0])).len(), 1);
    assert!(client.take_requests() == [request(MODELS[0], AGENT_QUERY)]);
    let id = StoreIdentity::from_path(&path, None);
    assert!(settings.history(&id).unwrap().is_empty());
    let prefs = settings.load_database(&id).unwrap();
    assert_eq!(prefs.embedding_model.as_deref(), Some(MODELS[0]));
    assert_eq!(
        prefs,
        relatitor_core::settings::DatabasePreferences {
            embedding_model: Some(MODELS[0].into()),
            ..Default::default()
        }
    );
}

#[test]
fn a_declaration_cannot_be_overridden_and_unusable_indexes_never_send() {
    let dir = tempfile::tempdir().unwrap();
    let settings = SettingsStore::at(dir.path().join("settings"));
    let cancel = CancelToken::new();
    let client = RecordedClient::new([]);
    for (i, (issue, statements)) in [
        (Issue::NoVectors, vec![INDEX]),
        (Issue::InvalidVectors, vec![INDEX, "CREATE (:Item {embedding:vector([0.0,0.0,0.0,0.0],4,FLOAT32),embeddingModel:'text-embedding-3-small'})"]),
        (Issue::Conflict, vec![INDEX, SMALL, "CREATE (:Item {embedding:vector([1.0,2.0,3.0,4.0],4,FLOAT32),embeddingModel:'text-embedding-3-large'})"]),
        (Issue::Unsupported, vec![INDEX, "CREATE (:Item {embedding:vector([1.0,2.0,3.0,4.0],4,FLOAT32),embeddingModel:'untrusted'})"]),
        (Issue::Unsupported, vec![INDEX, "CREATE (:Item {embedding:vector([1.0,2.0,3.0,4.0],4,FLOAT32),embeddingModel:123})"]),
    ].into_iter().enumerate() {
        let path = dir.path().join(format!("{i}.rl"));
        write(&path, &statements);
        let mut prefs = settings.load_database(&StoreIdentity::from_path(&path, None)).unwrap();
        prefs.embedding_model = Some(MODELS[1].into());
        settings.save_database(&StoreIdentity::from_path(&path, None), &prefs);
        let plan = check(&[row(&path)], Some(&settings), &secrets(), &cancel);
        assert!(plan.models().is_empty());
        let result = plan.submit(Some(AGENT_QUERY), &client, &cancel);
        assert!(matches!(states(&result[0]), State::Unavailable(found) if found == &issue), "{result:?}");
        assert!(!issue.reason().is_empty() && !issue.remedy().is_empty());
    }
    assert!(client.take_requests().is_empty());
}

#[test]
fn invalid_embeddings_and_prior_cancellation_suppress_semantic_hits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item.rl");
    write(&path, &[INDEX, SMALL]);
    let cancel = CancelToken::new();
    let plan = check(&[row(&path)], None, &secrets(), &cancel);
    let client = RecordedClient::new([reply(&[0.; 4]), reply(&[f32::NAN; 4]), reply(&[1.; 3])]);
    for _ in 0..3 {
        let result = plan.submit(Some(AGENT_QUERY), &client, &cancel);
        assert!(matches!(
            states(&result[0]),
            State::Unavailable(Issue::Failed(_))
        ));
        assert!(client.take_requests() == [request(MODELS[0], AGENT_QUERY)]);
    }
    cancel.cancel();
    let result = plan.submit(Some(AGENT_QUERY), &client, &cancel);
    assert!(matches!(
        states(&result[0]),
        State::Unavailable(Issue::Cancelled)
    ));
    assert!(client.take_requests().is_empty());
}

struct DuringRequest<'a> {
    client: RecordedClient,
    path: Option<&'a Path>,
}

impl ModelClient for DuringRequest<'_> {
    fn stream(
        &self,
        _: &Prompt,
        _: &CancelToken,
        _: &mut dyn FnMut(&str),
    ) -> Result<Usage, ModelError> {
        panic!("meaning search must never send a chat prompt");
    }

    fn embed(
        &self,
        model: &str,
        text: &str,
        cancel: &CancelToken,
    ) -> Result<Embedding, ModelError> {
        let result = self.client.embed(model, text, cancel);
        if let Some(path) = self.path {
            // A writer can take the bundle during the network wait.
            write(
                path,
                &["MATCH (n:Item) SET n.embeddingModel = 'text-embedding-3-large'"],
            );
        } else {
            cancel.cancel();
        }
        result
    }
}

#[test]
fn late_replies_cannot_search_changed_targets_or_deliver_cancelled_hits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item.rl");
    write(&path, &[INDEX, SMALL]);
    let plan = check(&[row(&path)], None, &secrets(), &CancelToken::new());
    for (path, issue) in [
        (None, Issue::Cancelled),
        (Some(path.as_path()), Issue::Changed),
    ] {
        let client = DuringRequest {
            client: RecordedClient::new([reply(&AGENT_VECTOR)]),
            path,
        };
        let result = plan.submit(Some(AGENT_QUERY), &client, &CancelToken::new());
        assert!(client.client.take_requests() == [request(MODELS[0], AGENT_QUERY)]);
        assert!(matches!(states(&result[0]), State::Unavailable(found) if found == &issue));
    }
}
