//! Fleet semantic search uses temporary stores and recorded embeddings only.
mod support;

use std::{
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use relatitor_core::{
    explore::meaning::{MODELS, Source},
    fleet::{
        Registry, Row, Sources, Status,
        context_search::{Proposal, Reason, Run, State as RunState, Target},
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

fn targets(rows: &[Row]) -> Vec<Target> {
    rows.iter().cloned().map(Target::from).collect()
}

fn wait(mut run: Run) -> Run {
    let deadline = Instant::now() + Duration::from_secs(30);
    while run.pending() != 0 {
        assert!(Instant::now() < deadline);
        run.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    run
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
    let _writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
    let busy = row(&stores.coding);
    assert_eq!(busy.status, Status::WriterActive);
    let rows = [
        row(&other),
        row(&stores.compatibility),
        busy,
        row(&stores.docs),
    ];
    let cancel = CancelToken::new();
    let client = Arc::new(RecordedClient::new([reply(&AGENT_VECTOR)]));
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
    // A local search and a search after declining consent both omit the plan.
    for text in ["private content", AGENT_QUERY] {
        let run = wait(Run::start(targets(&rows), None, text).unwrap());
        let report = run.databases()[0].report.as_ref().unwrap();
        assert_eq!(report.meaning.as_ref().unwrap_err(), &Issue::NotRequested);
        assert_eq!(report.hits.len(), usize::from(text == "private content"));
    }
    assert!(
        Proposal::new(targets(&rows), "  ", plan.clone())
            .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
            .is_err()
    );
    let mut reordered = targets(&rows);
    reordered.swap(0, 3);
    assert!(
        Proposal::new(reordered, AGENT_QUERY, plan.clone())
            .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
            .is_err()
    );
    assert!(client.take_requests().is_empty());

    let run = wait(
        Proposal::new(targets(&rows), AGENT_QUERY, plan)
            .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
            .unwrap(),
    );
    assert!(client.take_requests() == [request(MODELS[0], AGENT_QUERY)]);
    let databases = run.databases();
    assert_eq!(
        databases.iter().map(|db| &db.row).collect::<Vec<_>>(),
        rows.iter().collect::<Vec<_>>()
    );
    assert_eq!(databases[0].report.as_ref().unwrap().hits.len(), 1);
    assert_eq!(
        databases[1]
            .report
            .as_ref()
            .unwrap()
            .meaning
            .as_ref()
            .unwrap_err(),
        &Issue::NoIndex
    );
    assert_eq!(databases[2].state, RunState::Busy);
    let report = databases[3].report.as_ref().unwrap();
    let matched = &hits(&report.meaning.as_ref().unwrap()[0].state)[0];
    assert!(matched.score > 0.99);
    assert_eq!(matched.node.properties["id"], Value::String("S-1".into()));
    assert_eq!(
        matched.node.properties["text"],
        Value::String("Keep the legacy download endpoint available through 2.4".into())
    );
    assert!(matches!(
        &report.hits[0].reasons[..],
        [Reason::Meaning { rank: 1, .. }]
    ));
}

#[test]
fn busy_target_must_still_be_the_reviewed_file_when_sending() {
    let dir = tempfile::tempdir().unwrap();
    let ready = dir.path().join("ready.rl");
    let busy = dir.path().join("busy.rl");
    write(&ready, &[INDEX, SMALL]);
    write(&busy, &[SMALL]);
    let writer = relate::Database::open(busy.to_str().unwrap()).unwrap();
    let rows = [row(&ready), row(&busy)];
    assert_eq!(rows[1].status, Status::WriterActive);
    let client = Arc::new(RecordedClient::new([reply(&AGENT_VECTOR)]));
    let text = "  private content  ";
    let review = |rows: &[Row]| {
        let plan = check(rows, None, &secrets(), &CancelToken::new());
        assert_eq!(plan.models(), [MODELS[0]]);
        assert!(plan.databases()[1].result.is_err());
        Proposal::new(targets(rows), text, plan).unwrap()
    };
    let proposal = review(&rows);
    let submit = |p: Proposal| p.submit(None, client.clone(), CancelToken::new());
    let control = wait(submit(proposal.clone()).unwrap());
    assert!(client.take_requests() == [request(MODELS[0], text)]);
    assert_eq!(control.databases()[1].state, RunState::Busy);
    assert_eq!(
        control.databases()[0].report.as_ref().unwrap().hits.len(),
        1
    );

    let stop = CancelToken::new();
    stop.cancel();
    assert!(proposal.clone().submit(None, client.clone(), stop).is_err());
    assert!(client.take_requests().is_empty());

    let rejected = |p| {
        assert!(submit(p).is_err(), "no replacement run or hits");
        assert!(client.take_requests().is_empty());
    };
    let mut unidentified = rows.clone();
    unidentified[1].context = Default::default();
    rejected(review(&unidentified));

    drop(writer);
    let original = dir.path().join("original.rl");
    std::fs::rename(&busy, &original).unwrap();
    rejected(proposal.clone());
    std::fs::copy(&original, &busy).unwrap();
    // Compare the copies before the Windows writer locks the file's bytes.
    assert_eq!(
        std::fs::read(&original).unwrap(),
        std::fs::read(&busy).unwrap()
    );
    let _writer = relate::Database::open(busy.to_str().unwrap()).unwrap();
    assert_eq!(row(&busy).status, Status::WriterActive);
    rejected(proposal);
}

#[test]
fn replacing_an_approved_bundle_before_start_prevents_submission() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item.rl");
    write(&path, &[INDEX, SMALL]);
    let rows = [row(&path)];
    let plan = check(&rows, None, &secrets(), &CancelToken::new());
    assert_eq!(plan.models(), [MODELS[0]]);
    let client = Arc::new(RecordedClient::new([reply(&AGENT_VECTOR)]));
    let text = "  private content  ";
    let submit = |settings: Option<&Path>| {
        Proposal::new(targets(&rows), text, plan.clone())
            .unwrap()
            .submit(settings, client.clone(), CancelToken::new())
    };

    let unchanged = wait(submit(None).unwrap());
    assert!(client.take_requests() == [request(MODELS[0], text)]);
    assert_eq!(
        unchanged.databases()[0].report.as_ref().unwrap().hits.len(),
        1
    );

    let rejected = |settings| {
        assert!(submit(settings).is_err());
        assert!(client.take_requests().is_empty());
    };
    let alias = dir.path().join("settings.rl");
    std::fs::hard_link(&path, &alias).unwrap();
    rejected(Some(&alias));

    let original = dir.path().join("original.rl");
    std::fs::rename(&path, &original).unwrap();
    std::fs::copy(&original, &path).unwrap();
    rejected(None);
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
            "CREATE (:Task {title: 'export API'})",
            "CREATE VECTOR INDEX alpha FOR (n:Doc) ON (n.v) OPTIONS {indexConfig:{`vector.dimensions`:4}}",
            "UNWIND range(1,12) AS i CREATE (:Doc {v: vector([0.5,1.0,0.5,-0.5],4,FLOAT32), embedding_model:'openai:text-embedding-3-large'})",
            "CREATE VECTOR INDEX wide FOR (n:Wide) ON (n.v) OPTIONS {indexConfig:{`vector.dimensions`:5}}",
            "CREATE (:Wide {v: vector([1.0,1.0,1.0,1.0,1.0],5,FLOAT32), embedding_model:'text-embedding-3-small'})",
        ],
    );
    let cancel = CancelToken::new();
    let rows = [row(&path)];
    let plan = check(&rows, None, &secrets(), &cancel);
    assert_eq!(plan.models(), [MODELS[1], MODELS[0]]);
    let text = "export API";
    let client = Arc::new(RecordedClient::new([
        reply(&[1., 0., 0., 0.]),
        reply(&AGENT_VECTOR),
        RecordedReply::Error(ModelError::Network),
        reply(&AGENT_VECTOR),
        reply(&AGENT_VECTOR),
        RecordedReply::Error(ModelError::Timeout),
    ]));
    for attempt in 0..3 {
        let run = wait(
            Proposal::new(targets(&rows), text, plan.clone())
                .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
                .unwrap(),
        );
        assert_eq!(run.databases()[0].state, RunState::Partial);
        let report = run.databases()[0].report.as_ref().unwrap();
        assert!(report.hits.iter().any(|hit| {
            hit.reasons
                .iter()
                .any(|reason| matches!(reason, Reason::Text { .. }))
        }));
        assert!(client.take_requests() == [request(MODELS[1], text), request(MODELS[0], text)]);
        let indexes = report.meaning.as_ref().unwrap();
        assert_eq!(
            indexes
                .iter()
                .map(|i| i.choice.index.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "items", "wide"]
        );
        if attempt == 0 {
            assert!(hits(&indexes[0].state)[0].score < hits(&indexes[1].state)[0].score);
        }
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
    let client = Arc::new(RecordedClient::new([reply(&AGENT_VECTOR)]));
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
        wait(
            Proposal::new(targets(&rows), AGENT_QUERY, plan.clone())
                .and_then(|p| {
                    p.submit(
                        Some(&settings.store_path()),
                        client.clone(),
                        CancelToken::new(),
                    )
                })
                .unwrap(),
        );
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
    let run = wait(
        Proposal::new(targets(&rows), AGENT_QUERY, ready)
            .and_then(|p| {
                p.submit(
                    Some(&settings.store_path()),
                    client.clone(),
                    CancelToken::new(),
                )
            })
            .unwrap(),
    );
    assert_eq!(
        hits(
            &run.databases()[0]
                .report
                .as_ref()
                .unwrap()
                .meaning
                .as_ref()
                .unwrap()[0]
                .state
        )
        .len(),
        1
    );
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
        assert!(matches!(states(&plan.databases()[0]), State::Unavailable(found) if found == &issue), "{:?}", plan.databases());
        assert!(!issue.reason().is_empty() && !issue.remedy().is_empty());
    }
}

#[test]
fn invalid_embeddings_suppress_semantic_hits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item.rl");
    write(&path, &[INDEX, SMALL]);
    let rows = [row(&path)];
    let plan = check(&rows, None, &secrets(), &CancelToken::new());
    let client = Arc::new(RecordedClient::new([
        reply(&[0.; 4]),
        reply(&[f32::NAN; 4]),
        reply(&[1.; 3]),
    ]));
    for _ in 0..3 {
        let run = wait(
            Proposal::new(targets(&rows), AGENT_QUERY, plan.clone())
                .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
                .unwrap(),
        );
        assert_eq!(run.databases()[0].state, RunState::Empty);
        let report = run.databases()[0].report.as_ref().unwrap();
        assert!(report.partial);
        assert!(report.hits.is_empty());
        assert!(matches!(
            report.meaning.as_ref().unwrap()[0].state,
            State::Unavailable(Issue::Failed(_))
        ));
        assert!(client.take_requests() == [request(MODELS[0], AGENT_QUERY)]);
    }
}

struct DuringRequest {
    client: Arc<RecordedClient>,
    started: mpsc::Sender<CancelToken>,
    release: Mutex<mpsc::Receiver<()>>,
    returning: mpsc::Sender<()>,
}

impl ModelClient for DuringRequest {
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
        self.started.send(cancel.clone()).unwrap();
        self.release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        self.returning.send(()).unwrap();
        result
    }
}

#[test]
fn late_replies_cannot_search_changed_targets_or_deliver_cancelled_hits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("item.rl");
    write(&path, &[INDEX, SMALL]);
    let rows = [row(&path)];
    let plan = check(&rows, None, &secrets(), &CancelToken::new());
    for stop in [true, false] {
        let (started, waiting) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (returning, returned) = mpsc::channel();
        let client = Arc::new(DuringRequest {
            client: Arc::new(RecordedClient::new([reply(&AGENT_VECTOR)])),
            started,
            release: Mutex::new(gate),
            returning,
        });
        let mut run = Proposal::new(targets(&rows), AGENT_QUERY, plan.clone())
            .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
            .unwrap();
        waiting.recv_timeout(Duration::from_secs(10)).unwrap();
        if stop {
            run.stop();
        } else {
            write(
                &path,
                &["MATCH (n:Item) SET n.embeddingModel = 'text-embedding-3-large'"],
            );
        }
        release.send(()).unwrap();
        returned.recv_timeout(Duration::from_secs(10)).unwrap();
        let mut run = wait(run);
        assert!(!run.poll());
        assert!(client.client.take_requests() == [request(MODELS[0], AGENT_QUERY)]);
        let database = &run.databases()[0];
        if stop {
            assert_eq!(database.state, RunState::Stopped);
            assert!(database.report.is_none());
        } else {
            assert!(matches!(
                &database.state,
                RunState::Failed(message) if message.contains("selected database changed")
            ));
            assert!(database.report.is_none());
        }
    }
}

#[test]
fn withdrawal_cancels_preparation_only_when_no_targets_remain() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("two-models.rl");
    let other = dir.path().join("remaining.rl");
    write(
        &path,
        &[
            INDEX,
            SMALL,
            "CREATE VECTOR INDEX alpha FOR (n:Doc) ON (n.v) OPTIONS {indexConfig:{`vector.dimensions`:4}}",
            "CREATE (:Doc {v: vector([0.5,1.0,0.5,-0.5],4,FLOAT32), embedding_model:'text-embedding-3-large'})",
        ],
    );
    write(&other, &[INDEX, SMALL]);
    let timeout = Duration::from_secs(10);

    for (partial, writer) in [(false, false), (false, true), (true, false)] {
        let mut rows = vec![row(&path)];
        if partial {
            rows.push(row(&other));
        }
        let plan = check(&rows, None, &secrets(), &CancelToken::new());
        assert_eq!(plan.models(), [MODELS[1], MODELS[0]]);
        let (started, waiting) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let (returning, returned) = mpsc::channel();
        let recorded = Arc::new(RecordedClient::new([
            reply(&AGENT_VECTOR),
            reply(&AGENT_VECTOR),
        ]));
        let client = Arc::new(DuringRequest {
            client: recorded.clone(),
            started,
            release: Mutex::new(gate),
            returning,
        });
        let mut run = Proposal::new(targets(&rows), AGENT_QUERY, plan)
            .and_then(|p| p.submit(None, client, CancelToken::new()))
            .unwrap();
        let cancel = waiting.recv_timeout(timeout).unwrap();
        run.withdraw(0, writer);
        run.withdraw(0, !writer);
        assert_eq!(run.pending(), usize::from(partial));
        release.send(()).unwrap();
        let _ = release.send(());
        // Only the preparation worker owns the gated client. Disconnection
        // confirms it has returned from prepare and cannot send another request.
        let mut replies = 0;
        loop {
            match returned.recv_timeout(timeout) {
                Ok(()) => replies += 1,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(error) => panic!("preparation did not finish: {error}"),
            }
        }
        let expected = [
            request(MODELS[1], AGENT_QUERY),
            request(MODELS[0], AGENT_QUERY),
        ];
        let count = 1 + usize::from(partial);
        assert_eq!(replies, count);
        assert!(recorded.take_requests() == expected[..count]);
        assert_eq!(cancel.is_cancelled(), !partial);
        let run = if partial { wait(run) } else { run };
        assert_eq!(run.pending(), 0);
        let withdrawn = &run.databases()[0];
        if writer {
            assert_eq!(withdrawn.state, RunState::Busy);
        } else {
            assert!(matches!(withdrawn.state, RunState::Failed(_)));
        }
        assert!(withdrawn.report.is_none());
        if partial {
            let remaining = &run.databases()[1];
            assert_eq!(remaining.row, rows[1]);
            let report = remaining.report.as_ref().unwrap();
            assert_eq!(report.hits.len(), 1);
            assert!(matches!(
                report.hits[0].reasons[..],
                [Reason::Meaning { rank: 1, .. }]
            ));
        }
    }
}
