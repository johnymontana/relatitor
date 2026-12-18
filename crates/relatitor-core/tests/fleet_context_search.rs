//! All Fleet search reads are against disposable snapshots. No network.
#[path = "support/fleet.rs"]
mod fleet;
#[path = "support/store.rs"]
mod store;

use std::{
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use relatitor_core::{
    fleet::{
        Registry, Sources,
        context_search::{Proposal, Reason, Report, Run, State, Target},
        evidence::{self, Field, Outcome},
        meaning::{self, Issue},
    },
    model::{
        Embedding, ModelClient, ModelError, Prompt, RecordedClient, RecordedReply, RecordedRequest,
        Usage,
    },
    result::Value,
    search::{FALLBACK_HITS, HITS_PER_INDEX, SearchSource},
    session::CancelToken,
    settings::{MemorySecrets, ModelProvider, SecretKey, SecretValue, Secrets},
};
use store::{AGENT_QUERY, AGENT_VECTOR, agent_context, run_script};

fn write(path: &Path, script: &str) {
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    run_script(&mut db.connect().unwrap(), script).unwrap();
    db.checkpoint().unwrap();
}

fn select(folder: &Path) -> Vec<Target> {
    Registry::default()
        .scan(&Sources {
            watched_folders: vec![folder.to_owned()],
            ..Sources::default()
        })
        .rows
        .into_iter()
        .map(Target::from)
        .collect()
}

fn plan(targets: &[Target]) -> meaning::Plan {
    let secrets = MemorySecrets::new();
    secrets
        .set(
            SecretKey::ApiKey(ModelProvider::OpenAi),
            &SecretValue::new("offline"),
        )
        .unwrap();
    let rows = targets.iter().map(|t| t.row.clone()).collect::<Vec<_>>();
    meaning::check(&rows, None, &secrets, &CancelToken::new())
}

fn embedding() -> Embedding {
    Embedding {
        vector: AGENT_VECTOR.to_vec(),
        usage: Usage::default(),
    }
}

fn wait(mut run: Run) -> Run {
    let deadline = Instant::now() + Duration::from_secs(30);
    while run.pending() > 0 {
        assert!(Instant::now() < deadline);
        run.poll();
        assert!(
            run.databases()
                .iter()
                .filter(|db| db.state == State::Reading)
                .count()
                <= 3
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!run.poll());
    run
}

fn report(run: &Run, i: usize) -> &Report {
    let db = &run.databases()[i];
    db.report.as_ref().unwrap_or_else(|| panic!("{db:?}"))
}

#[test]
fn compare_the_three_examples_with_a_locked_fourth_and_reused_ids() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("watched");
    let stores = agent_context(&dir).unwrap();
    let busy = dir.join("writer.rl");
    std::fs::copy(&stores.coding, &busy).unwrap();
    let _writer = relate::Database::open(busy.to_str().unwrap()).unwrap();
    let mut selected = select(&dir);
    assert_eq!(selected.len(), 4);
    selected[0].row.context.correction = Some("Docs".into());
    selected[0].mapping = Some(
        evidence::inspect(&fleet::open(&stores.docs))
            .wait()
            .unwrap()
            .suggestions[0]
            .mapping
            .clone(),
    );
    let plan = plan(&selected);
    let client = Arc::new(RecordedClient::new([RecordedReply::Embedding(embedding())]));
    let run = wait(
        Proposal::new(selected, AGENT_QUERY, plan)
            .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
            .unwrap(),
    );
    assert_eq!(run.databases()[3].state, State::Busy);
    assert!(run.databases()[3].report.is_none());
    assert!(
        client.take_requests()
            == [RecordedRequest::Embedding {
                model: "text-embedding-3-small".into(),
                text: AGENT_QUERY.into(),
            }]
    );
    let docs = &report(&run, 0).hits[0];
    let coding = &report(&run, 1).hits[0];
    let test = &report(&run, 2).hits[0];
    assert_eq!(docs.context, "Docs");
    assert_eq!(docs.origin.path(), stores.docs.canonicalize().unwrap());
    assert_eq!(docs.origin, report(&run, 0).origin);
    assert_eq!(docs.trace.hit.node.id, coding.trace.hit.node.id);
    assert_ne!(docs.origin, coding.origin);
    assert!(docs.passage.contains("legacy download endpoint"));
    assert!(
        matches!(&docs.reasons[..], [Reason::Meaning{model:"text-embedding-3-small", rank:1, score, ..}] if *score > 0.99)
    );
    let path = &docs.trace.paths[0];
    assert_eq!(path.outcome, Outcome::Source);
    assert_eq!(path.steps[0].relationship.rel_type, "EXTRACTED_FROM");
    assert_eq!(path.steps[1].relationship.rel_type, "CITES");
    let source = docs.source_reference(0, 1).unwrap();
    assert_eq!(source.origin(), &docs.origin);
    assert_eq!(source.key()["id"], Value::String("D-17".into()));
    assert_eq!(
        source.citation("D-17", "text", 0..4).unwrap().excerpt(),
        "Keep"
    );
    assert_eq!(
        coding.reference().unwrap().key()["id"],
        Value::String("T-42".into())
    );
    assert_eq!(coding.trace.hit.project, path.steps[1].record.project);
    assert_eq!(coding.trace.hit.release, test.trace.hit.release);
    assert_ne!(test.trace.hit.date, docs.trace.hit.date);
    assert!(
        matches!(&coding.reasons[..], [Reason::Text{field, ..}] if *field == Field::new("Task", "title"))
    );
    assert!(test.passage.contains("compatibility test passed"));
    assert!(matches!(&report(&run, 2).meaning, Err(Issue::NoIndex)));
    assert_eq!(run.databases()[2].state, State::Partial);
    assert!(
        coding
            .trace
            .neighbours
            .iter()
            .any(|n| !n.forward && n.relationship.rel_type == "ABOUT")
    );
}

#[test]
fn fulltext_titles_alone_miss_a_custom_body_then_a_confirmed_mapping_adds_it() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("chat.rl");
    write(
        &path,
        "CREATE FULLTEXT INDEX titles FOR (m:Message) ON EACH [m.title];
        CREATE (:Message {title:'Navigation', `mail``body`: 'Private export API details'})",
    );
    let mut selected = select(temp.path());
    let run = wait(Run::start(selected.clone(), None, AGENT_QUERY).unwrap());
    let first = report(&run, 0);
    assert_eq!(run.databases()[0].state, State::Empty);
    assert!(first.partial);
    assert!(first.hits.is_empty());
    assert!(matches!(&first.text[0].source, SearchSource::Index(i) if i.properties == ["title"]));
    assert_eq!(first.text[0].limit, HITS_PER_INDEX);
    assert_eq!(first.text[0].matches, Ok(0));
    let body = Field::new("Message", "mail`body");
    assert_eq!(first.omitted, std::slice::from_ref(&body));
    selected[0].mapping = Some(
        first
            .mapping
            .as_ref()
            .unwrap()
            .confirm(body.clone(), vec![])
            .unwrap(),
    );
    let run = wait(Run::start(selected.clone(), None, AGENT_QUERY).unwrap());
    let next = report(&run, 0);
    assert!(next.omitted.is_empty());
    assert_eq!(next.text[0].limit, FALLBACK_HITS);
    assert_eq!(next.hits[0].passage, "Private export API details");
    assert!(matches!(&next.hits[0].reasons[0], Reason::Text{field, ..} if field == &body));
    assert!(matches!(next.meaning, Err(Issue::NotRequested)));
    let miss = wait(Run::start(selected, None, "zznohits").unwrap());
    assert_eq!(miss.databases()[0].state, State::Empty);
    assert!(!report(&miss, 0).partial);
}

#[test]
fn mapping_and_provider_errors_leave_text_and_generic_links_usable() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("watched");
    let stores = agent_context(&dir).unwrap();
    let mut selected = select(&dir);
    selected.truncate(1);
    selected[0].mapping = Some(
        evidence::inspect(&fleet::open(&stores.compatibility))
            .wait()
            .unwrap()
            .suggestions[0]
            .mapping
            .clone(),
    );
    let client = Arc::new(RecordedClient::new([
        RecordedReply::Error(ModelError::Timeout),
        RecordedReply::Embedding(embedding()),
    ]));
    let plan = plan(&selected);
    for failed in [true, false] {
        let run = wait(
            Proposal::new(selected.clone(), "legacy download", plan.clone())
                .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
                .unwrap(),
        );
        let r = report(&run, 0);
        assert!(r.partial && r.mapping_issue.is_some());
        let statements: Vec<_> = r
            .hits
            .iter()
            .filter(|h| h.trace.hit.reference.as_deref() == Some("S-1"))
            .collect();
        assert_eq!(statements.len(), 1);
        let hit = statements[0];
        assert!(!hit.trace.neighbours.is_empty());
        assert_eq!(hit.trace.paths[0].outcome, Outcome::UnknownRoles);
        assert!(matches!(hit.reasons[0], Reason::Text { .. }));
        if failed {
            assert!(matches!(
                &r.meaning.as_ref().unwrap()[0].state,
                meaning::State::Unavailable(Issue::Failed(_))
            ));
            assert_eq!(hit.reasons.len(), 1);
        } else {
            assert!(matches!(hit.reasons[1], Reason::Meaning { .. }));
        }
    }
}

#[test]
fn unavailable_model_and_settings_alias_do_not_silence_local_results() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("items.rl");
    write(&path, "CREATE VECTOR INDEX items FOR (n:Item) ON (n.v) OPTIONS {indexConfig:{`vector.dimensions`:4}};
        CREATE (:Item {title:'export API',v:vector([1.0,2.0,3.0,4.0],4,FLOAT32), embeddingModel:'unknown'})");
    let selected = select(temp.path());
    let plan = plan(&selected);
    let client = Arc::new(RecordedClient::new([]));
    let run = wait(
        Proposal::new(selected.clone(), AGENT_QUERY, plan)
            .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
            .unwrap(),
    );
    assert!(client.take_requests().is_empty());
    let r = report(&run, 0);
    assert_eq!(r.hits.len(), 1);
    assert!(matches!(
        &r.meaning.as_ref().unwrap()[0].state,
        meaning::State::Unavailable(Issue::Unsupported)
    ));
    let alias = temp.path().join("alias.rl");
    std::fs::hard_link(&path, &alias).unwrap();
    let skipped = wait(Run::start(selected, Some(&alias), AGENT_QUERY).unwrap());
    assert!(matches!(skipped.databases()[0].state, State::Failed(_)));
}

struct Delayed {
    started: mpsc::Sender<CancelToken>,
    release: Mutex<mpsc::Receiver<()>>,
    returned: mpsc::Sender<()>,
}

impl ModelClient for Delayed {
    fn stream(
        &self,
        _: &Prompt,
        _: &CancelToken,
        _: &mut dyn FnMut(&str),
    ) -> Result<Usage, ModelError> {
        panic!("unexpected chat request")
    }

    fn embed(&self, _: &str, _: &str, token: &CancelToken) -> Result<Embedding, ModelError> {
        self.started.send(token.clone()).unwrap();
        self.release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        self.returned.send(()).unwrap();
        // Deliberately ignore Stop, as a provider could have replied already.
        Ok(embedding())
    }
}

#[test]
fn selection_is_frozen_and_late_replies_cannot_reach_a_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("watched");
    let stores = agent_context(&dir).unwrap();
    let targets = select(&dir);
    let plan = plan(&targets);
    let (started, waiting) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (returned, done) = mpsc::channel();
    let client = Arc::new(Delayed {
        started,
        release: Mutex::new(gate),
        returned,
    });
    let mut run = Proposal::new(targets.clone(), AGENT_QUERY, plan.clone())
        .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
        .unwrap();
    let token = waiting.recv_timeout(Duration::from_secs(10)).unwrap();
    std::fs::copy(&stores.coding, dir.join("other.rl")).unwrap();
    let more = select(&dir);
    assert_eq!(more.len(), 4);
    assert!(
        Proposal::new(more, AGENT_QUERY, plan.clone())
            .and_then(|p| p.submit(None, client.clone(), CancelToken::new()))
            .is_err()
    );
    release.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(10)).unwrap();
    run = wait(run);
    assert_eq!(run.databases().len(), 3);
    assert_eq!(report(&run, 0).hits.len(), 1);
    assert!(!token.is_cancelled());
    drop(run);

    let mut run = Proposal::new(targets.clone(), AGENT_QUERY, plan)
        .and_then(|p| p.submit(None, client, CancelToken::new()))
        .unwrap();
    let token = waiting.recv_timeout(Duration::from_secs(10)).unwrap();
    // No reader lease should be held across provider work.
    drop(relate::Database::open(stores.docs.to_str().unwrap()).unwrap());
    assert_eq!(run.pending(), 3);
    run = Run::start(targets[1..].to_vec(), None, "zznohits").unwrap();
    assert!(token.is_cancelled());
    release.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(10)).unwrap();
    let run = wait(run);
    assert_eq!(run.databases().len(), 2);
    assert!(run.databases().iter().all(|db| db.state == State::Empty));
}

#[test]
fn bounded_readers_stop_active_and_waiting_targets() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("0.rl");
    write(
        &path,
        "UNWIND range(1, 1000) AS i CREATE (:Item {title:'export API', id:i})",
    );
    for i in 1..7 {
        std::fs::copy(&path, temp.path().join(format!("{i}.rl"))).unwrap();
    }
    let targets = select(temp.path());
    let mut run = Run::start(targets.clone(), None, AGENT_QUERY).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        run.poll();
        let readers = run
            .databases()
            .iter()
            .filter(|db| db.state == State::Reading)
            .count();
        assert!(readers <= 3);
        if readers > 0 && run.databases().iter().any(|db| db.state == State::Waiting) {
            break;
        }
        assert!(run.pending() > 0 && Instant::now() < until);
        std::thread::yield_now();
    }
    run.stop();
    assert!(!run.poll());
    assert_eq!(run.pending(), 0);
    assert!(
        run.databases()
            .iter()
            .filter(|db| db.report.is_none())
            .all(|db| db.state == State::Stopped)
    );
    let run = wait(Run::start(targets, None, AGENT_QUERY).unwrap());
    for db in run.databases() {
        assert_eq!(db.state, State::Partial);
        assert_eq!(db.report.as_ref().unwrap().hits.len(), FALLBACK_HITS);
    }
}

#[test]
fn explicit_fields_use_literal_text_and_only_count_strings() {
    let temp = tempfile::tempdir().unwrap();
    write(
        &temp.path().join("mixed.rl"),
        "CREATE (:`odd label` {custom:'42 notes'}), (:`odd label` {custom:42})",
    );
    let mut targets = select(temp.path());
    let skipped = wait(Run::start(targets.clone(), None, "42").unwrap());
    assert_eq!(skipped.databases()[0].state, State::Partial);
    assert!(report(&skipped, 0).text.is_empty());
    targets[0].fields = vec![Field::new("odd label", "custom")];
    let result = wait(Run::start(targets.clone(), None, "42").unwrap());
    let r = report(&result, 0);
    assert_eq!(r.text[0].matches, Ok(1));
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].passage, "42 notes");
    let literal = wait(Run::start(targets, None, "42' OR true //").unwrap());
    assert_eq!(literal.databases()[0].state, State::Empty);
    assert_eq!(report(&literal, 0).text[0].matches, Ok(0));
}

#[test]
fn identifier_search_preserves_hits_and_only_extends_the_chosen_context() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("watched");
    agent_context(&dir).unwrap();
    let mut targets = select(&dir);
    targets.truncate(2);
    let client = Arc::new(RecordedClient::new([RecordedReply::Embedding(embedding())]));
    let mut run = wait(
        Proposal::new(targets.clone(), "T-42", plan(&targets))
            .unwrap()
            .submit(None, client.clone(), CancelToken::new())
            .unwrap(),
    );
    assert_eq!(client.take_requests().len(), 1);
    let previous = report(&run, 0).hits[0].origin.clone();
    let id = Field::new("Task", "id");
    assert!(report(&run, 1).omitted.contains(&id));
    let old_count = report(&run, 1).text.len();
    assert!(
        run.search_fields(1, vec![Field::new("Task", "title")], None)
            .is_err()
    );
    assert!(run.search_fields(1, vec![id.clone(); 2], None).is_err());
    run.search_fields(1, vec![id.clone()], None).unwrap();
    assert!(run.searching_fields());
    assert_eq!(run.pending(), 1);
    run.withdraw(0, true);
    assert_eq!(run.pending(), 1);
    let run = wait(run);
    assert!(!run.searching_fields());
    let result = report(&run, 1);
    assert_eq!(result.text.len(), old_count + 1);
    assert!(!result.omitted.contains(&id));
    assert!(result.partial);
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].passage, "T-42");
    assert!(matches!(&result.hits[0].reasons[..], [Reason::Text { field, .. }] if *field == id));
    assert_eq!(previous, report(&run, 0).hits[0].origin);
    assert!(client.take_requests().is_empty());
}

#[test]
fn identifier_search_distinguishes_zero_busy_stop_and_changed_store() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("tasks.rl");
    write(&path, "CREATE (:Task {title:'unrelated', id:'T-42'})");
    let targets = select(temp.path());
    let fields = vec![Field::new("Task", "id")];
    let mut run = wait(Run::start(targets.clone(), None, "missing' OR true //").unwrap());
    run.search_fields(0, fields.clone(), None).unwrap();
    let run = wait(run);
    assert_eq!(run.databases()[0].state, State::Empty);
    assert!(!report(&run, 0).partial);
    assert!(report(&run, 0).omitted.is_empty());

    let mut run = wait(Run::start(targets, None, "T-42").unwrap());
    run.search_fields(0, fields.clone(), None).unwrap();
    run.stop();
    assert_eq!(run.databases()[0].state, State::Stopped);
    assert_eq!(report(&run, 0).omitted, fields);
    let writer = relate::Database::open(path.to_str().unwrap()).unwrap();
    run.search_fields(0, fields.clone(), None).unwrap();
    let mut run = wait(run);
    assert_eq!(run.databases()[0].state, State::Busy);
    let delayed = select(temp.path()).remove(0).row;
    drop(writer);
    run.search_fields(0, fields.clone(), None).unwrap();
    run.observe_writer(0, &delayed);
    assert!(run.searching_fields());
    run.withdraw(0, false);
    assert!(!run.poll());
    assert!(matches!(run.databases()[0].state, State::Failed(_)));
    assert!(report(&run, 0).hits.is_empty());
    std::fs::rename(&path, temp.path().join("old.rl")).unwrap();
    write(&path, "CREATE (:Task {title:'replacement', id:'T-42'})");
    run.search_fields(0, fields.clone(), None).unwrap();
    let run = wait(run);
    assert!(matches!(run.databases()[0].state, State::Failed(_)));
    assert_eq!(report(&run, 0).omitted, fields);
    assert!(report(&run, 0).hits.is_empty());
}

#[test]
fn identifier_search_keeps_prior_positions_reasons_and_caps() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("tasks.rl");
    write(
        &path,
        "CREATE (:Task {title:'T-42', id:'T-42'}), (:Task {title:'T-42', id:'other'});
        UNWIND range(1, 30) AS i CREATE (:Other {id:'T-42'})",
    );
    let mut run = wait(Run::start(select(temp.path()), None, "T-42").unwrap());
    let before = report(&run, 0)
        .hits
        .iter()
        .map(|h| h.trace.hit.node.clone())
        .collect::<Vec<_>>();
    run.search_fields(
        0,
        vec![Field::new("Task", "id"), Field::new("Other", "id")],
        None,
    )
    .unwrap();
    let run = wait(run);
    let result = report(&run, 0);
    assert!(result.omitted.is_empty());
    assert!(result.partial);
    assert!(result.text.last().unwrap().capped);
    assert_eq!(result.hits.len(), before.len() + FALLBACK_HITS);
    for (i, node) in before.iter().enumerate() {
        assert_eq!(&result.hits[i].trace.hit.node, node);
    }
    assert_eq!(
        result.hits.iter().filter(|h| h.reasons.len() == 2).count(),
        1
    );
}
