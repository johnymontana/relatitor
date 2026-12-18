//! Full Ask turns against the embedded engine with a recorded model. No
//! provider request, key or UI is involved (issue #60).

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use relatitor_core::ask::{
    Answer, AskError, Conversation, MAX_ATTEMPTS, Outcome, Progress, Question, Turn,
};
use relatitor_core::engine::RelateEngine;
use relatitor_core::model::{
    Message, ModelError, RecordedClient, RecordedReply, RecordedRequest, Usage,
};
use relatitor_core::result::{QueryKind, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session, SessionError};
use relatitor_core::settings::AiDataSwitches;

const MISS: &str = r#"{"statement":"MATCH (n:Pllace) RETURN count(n) AS total","params":{}}"#;
const COUNT: &str = r#"{"statement":"MATCH (n:Place) RETURN count(n) AS total","params":{}}"#;
const PLACE: &str =
    r#"{"statement":"MATCH (n:Place) RETURN n.name AS place LIMIT $n","params":{"n":8}}"#;
const CREATE: &str =
    r#"{"statement":"CREATE (:Place {name: $name})","params":{"name":"Test place"}}"#;

fn open(name: &str) -> Option<Session> {
    let path = support::fixture(name)?;
    Some(Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap())
}

fn question(text: &str) -> Question {
    Question {
        text: text.into(),
        model: "recorded".into(),
        switches: AiDataSwitches::default(),
        options: RunOptions::default(),
    }
}

fn client(replies: &[&str]) -> Arc<RecordedClient> {
    Arc::new(RecordedClient::new(replies.iter().map(|text| {
        RecordedReply::Text {
            chunks: vec![String::from(*text)],
            usage: Usage {
                input_tokens: 30,
                output_tokens: 20,
            },
        }
    })))
}

fn wait_for_preview(mut poll: impl FnMut() -> bool) {
    let start = Instant::now();
    while !poll() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn finish(session: &Session, turn: &mut Turn) -> Answer {
    let start = Instant::now();
    loop {
        if let Some(answer) = turn.try_take(session) {
            assert!(turn.try_take(session).is_none());
            return answer;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            turn.progress()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn ask(
    session: &Session,
    recorded: &Arc<RecordedClient>,
    conversation: &Conversation,
    question: Question,
) -> Answer {
    finish(
        session,
        &mut conversation.start(session, recorded.clone(), question),
    )
}

fn requests(recorded: &RecordedClient) -> Vec<String> {
    recorded
        .take_requests()
        .into_iter()
        .map(|request| {
            let RecordedRequest::Prompt(prompt) = request else {
                panic!("expected prompt")
            };
            let mut all = prompt.system;
            for message in prompt.messages {
                let (Message::User(text) | Message::Assistant(text)) = message;
                all.push_str(&text);
            }
            all
        })
        .collect()
}

#[test]
fn repairs_the_engine_warning_and_runs_only_the_accepted_read() {
    let Some(session) = open("typed") else { return };
    let recorded = client(&[MISS, COUNT]);
    let answer = ask(
        &session,
        &recorded,
        &Conversation::default(),
        question("How many places?"),
    );
    let Outcome::Rows(rows) = answer.outcome.unwrap() else {
        panic!("expected rows")
    };
    assert_eq!(rows.rows, [[Value::Integer(8)]]);
    assert_eq!(answer.trace.attempts.len(), 2);
    let plan = answer.trace.attempts[0]
        .explain
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert!(
        plan.notifications
            .iter()
            .any(|n| n.is_warning() && n.code.ends_with("UnknownLabelWarning"))
    );
    assert!(
        answer
            .trace
            .final_draft()
            .unwrap()
            .statement
            .contains("n:Place")
    );
    assert_eq!(
        answer.trace.usage(),
        Usage {
            input_tokens: 60,
            output_tokens: 40
        }
    );
    assert!(answer.trace.run_time.is_some());
    assert!(
        answer
            .trace
            .attempts
            .iter()
            .all(|a| a.explain_time.is_some())
    );

    let sent = requests(&recorded);
    assert_eq!(sent.len(), 2);
    assert!(sent[1].contains(MISS) && sent[1].contains("UnknownLabelWarning"));
    for request in sent {
        assert!(request.contains(answer.trace.context.as_ref().unwrap().as_str()));
        for value in ["Lisbon", "Portugal", "2024", "example.org", "Asia/Tokyo"] {
            assert!(!request.contains(value), "{value}");
        }
    }
}

#[test]
fn fourth_rejection_is_returned_with_its_engine_error_and_no_run() {
    let Some(session) = open("typed") else { return };
    let invalid = r#"{"statement":"MATCH (p:Place) RETURN undefinedName LIMIT 1","params":{}}"#;
    let recorded = client(&[invalid, invalid, invalid, invalid, COUNT]);
    let answer = ask(
        &session,
        &recorded,
        &Conversation::default(),
        question("Which places?"),
    );
    assert!(matches!(answer.outcome, Err(AskError::AttemptsExhausted)));
    assert_eq!(answer.trace.attempts.len(), MAX_ATTEMPTS);
    assert!(answer.trace.final_draft().is_none());
    assert!(answer.trace.run_time.is_none());
    let sent = requests(&recorded);
    assert_eq!(sent.len(), 4);
    let Some(Err(SessionError::Rejected { message, .. })) = &answer.trace.attempts[3].explain
    else {
        panic!("missing diagnostic")
    };
    assert!(message.contains("undefinedName"));
    assert!(sent[3].contains(message));
}

#[test]
fn proposals_that_write_never_reach_run() {
    let Some(session) = open("typed") else { return };
    let recorded = client(&[CREATE]);
    let answer = ask(
        &session,
        &recorded,
        &Conversation::default(),
        question("Add a place"),
    );
    assert!(matches!(answer.outcome, Ok(Outcome::NeedsApproval)));
    assert!(answer.trace.run_time.is_none());
    let draft = answer.trace.final_draft().unwrap();
    assert_eq!(draft.params["name"], Value::String("Test place".into()));
    let plan = answer.trace.attempts[0]
        .explain
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(plan.query_kind, QueryKind::Write);
    let counts = session
        .run(
            "MATCH (n:Place) RETURN count(n)",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .unwrap();
    assert_eq!(counts.rows, [[Value::Integer(8)]]);
}

#[test]
fn follow_up_rows_and_samples_stay_out_of_repairs_after_switches_are_off() {
    let Some(session) = open("typed") else { return };
    let echo = r#"{"statement":"RETURN $answer AS answer","params":{"answer":"echo-only"}}"#;
    let recorded = client(&[PLACE, echo, MISS, COUNT]);
    let mut first = question("List places");
    first.options.row_limit = Some(2);
    first.options.timeout = Some(Duration::ZERO);
    first.options.namespace = relatitor_core::session::Namespace::System;
    first.options.safe_mode = Some(false);
    let answer = ask(&session, &recorded, &Conversation::default(), first);
    let Outcome::Rows(rows) = answer.outcome.unwrap() else {
        panic!("expected rows")
    };
    assert_eq!(
        answer.trace.options.timeout,
        Some(relatitor_core::session::DEFAULT_TIMEOUT)
    );
    assert_eq!(
        answer.trace.options.namespace,
        relatitor_core::session::Namespace::Data
    );
    assert_eq!(answer.trace.options.safe_mode, None);
    assert!(session.safe_mode());
    assert_eq!(rows.kept_rows, 2);
    assert!(rows.truncated);
    let Value::String(place) = &rows.rows[0][0] else {
        panic!("expected a place")
    };
    let mut second = question("Repeat the first");
    second.switches = AiDataSwitches {
        sample_values: true,
        result_rows: true,
    };
    let second = ask(&session, &recorded, &answer.conversation, second);
    assert!(second.outcome.is_ok());
    let last = ask(
        &session,
        &recorded,
        &second.conversation,
        question("Count instead"),
    );
    assert!(last.outcome.is_ok());

    let sent = requests(&recorded);
    assert_eq!(sent.len(), 4);
    assert!(!sent[0].contains(place));
    assert!(sent[1].contains(place));
    assert!(sent[1].contains("MATCH (n:Place) RETURN n.name"));
    assert!(sent[1].contains("example.org"));
    for request in &sent[2..] {
        assert!(request.contains("Repeat the first") && request.contains("List places"));
        assert!(!request.contains(place));
        assert!(!request.contains("echo-only"));
        assert!(!request.contains("RETURN $answer AS answer"));
        assert!(!request.contains("example.org"));
    }
}

#[test]
fn changing_sessions_starts_clean_and_cannot_redirect_an_in_flight_turn() {
    let (Some(first), Some(other)) = (open("typed"), open("basic")) else {
        return;
    };
    let recorded = client(&[
        PLACE,
        r#"{"statement":"MATCH (n:Person) RETURN count(n)","params":{}}"#,
    ]);
    let first_answer = ask(
        &first,
        &recorded,
        &Conversation::default(),
        question("List places"),
    );
    let mut turn = first_answer
        .conversation
        .start(&first, recorded.clone(), question("Details"));
    assert!(matches!(
        turn.try_take(&other).unwrap().outcome,
        Err(AskError::SessionChanged)
    ));
    let mut next = question("Count people");
    next.switches.result_rows = true;
    let answer = ask(&other, &recorded, &first_answer.conversation, next);
    assert!(answer.outcome.is_ok());
    let sent = requests(&recorded);
    assert_eq!(sent.len(), 2);
    assert!(!sent[1].contains("List places"));
    assert!(!sent[1].contains("Lisbon"));
    assert_eq!(answer.trace.context.unwrap().rows(), 0);
}

#[test]
fn stop_at_every_step_prevents_the_next_step() {
    let Some(session) = open("typed") else { return };
    for stage in [
        Progress::Context,
        Progress::Generating(1),
        Progress::Explaining(1),
        Progress::Running,
    ] {
        let recorded = client(&[COUNT]);
        let mut turn = Conversation::default().start(&session, recorded.clone(), question("Count"));
        let start = Instant::now();
        while turn.progress() != stage {
            assert!(turn.try_take(&session).is_none());
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        turn.cancel();
        let answer = finish(&session, &mut turn);
        assert!(matches!(answer.outcome, Err(AskError::Cancelled)));
        if stage == Progress::Context {
            assert!(recorded.take_requests().is_empty());
        }
    }
}

#[test]
fn provider_failure_stops_without_repairing() {
    let Some(session) = open("typed") else { return };
    let recorded = Arc::new(RecordedClient::new([RecordedReply::Error(
        ModelError::Authentication,
    )]));
    let answer = ask(
        &session,
        &recorded,
        &Conversation::default(),
        question("Count"),
    );
    assert!(matches!(
        answer.outcome,
        Err(AskError::Model(ModelError::Authentication))
    ));
    assert!(answer.trace.attempts.is_empty());
    assert_eq!(recorded.take_requests().len(), 1);
}

#[test]
fn malformed_proposal_is_repaired_and_never_submitted_to_the_engine() {
    let Some(session) = open("typed") else { return };
    let malformed = r#"{"statement":"RETURN $a; CREATE (:Place)","params":{"a":1}}"#;
    let recorded = client(&[malformed, COUNT]);
    let answer = ask(
        &session,
        &recorded,
        &Conversation::default(),
        question("Count places"),
    );
    assert!(answer.outcome.is_ok());
    assert!(answer.trace.attempts[0].draft.is_err());
    assert!(answer.trace.attempts[0].explain.is_none());
    assert_eq!(answer.trace.attempts.len(), 2);
    assert!(requests(&recorded)[1].contains("one statement"));
}

const CLIMATE: &str = "Which five topics appear most often in Climate articles? Show the topic name and article count, highest first.";
const BY_TITLE: &str = r#"{"statement":"MATCH (a:Article)-[:HAS_TOPIC]->(t:Topic) WHERE toLower(a.title) CONTAINS $keyword RETURN t.name AS topic, count(a) AS articles ORDER BY articles DESC LIMIT 5","params":{"keyword":"climate"}}"#;
const BY_SECTION: &str = r#"{"statement":"MATCH (a:Article)-[:HAS_TOPIC]->(t:Topic) WHERE a.section = $section RETURN t.name AS topic, count(a) AS articles ORDER BY articles DESC LIMIT 5","params":{"section":"Climate"}}"#;

// A valid title search and a valid section filter select opposite rows.
fn articles(stored: bool) -> (tempfile::TempDir, Session) {
    use relate::{Database, OpenMode, OpenOptions, PreviewFeature, PreviewFeatures};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("articles.rl");
    {
        let db = Database::open_with(
            path.to_str().unwrap(),
            OpenOptions {
                preview: PreviewFeatures::none().with_feature(PreviewFeature::Ontology),
                ..OpenOptions::with_mode(OpenMode::Writable)
            },
        )
        .unwrap();
        let mut conn = db.connect().unwrap();
        for (section, title, topic) in [
            ("Climate", "A hidden title", "Section result"),
            ("Business", "Business climate", "Title result"),
        ] {
            conn.query_with_params(
                "CREATE (:Article {section: $section, title: $title})-[:HAS_TOPIC]->(:Topic {name: $topic})",
                [
                    ("section".into(), relate::Value::String(section.into())),
                    ("title".into(), relate::Value::String(title.into())),
                    ("topic".into(), relate::Value::String(topic.into())),
                ].into(),
            ).unwrap();
        }
        if stored {
            let yaml = r#"schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.0.0
id: news
nodes:
  story:
    label: Article
    properties:
      desk: {name: section, type: STRING}
      title: {type: STRING}
  subject:
    label: Topic
    properties:
      name: {type: STRING}
relationships:
  tag: {type: HAS_TOPIC, from: {node: story}, to: {node: subject}}
"#;
            conn.query_with_params(
                "CALL db.ontology.set($ontology)",
                [("ontology".into(), relate::Value::String(yaml.into()))].into(),
            )
            .unwrap();
        }
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    (temp, session)
}

#[test]
fn a_named_section_repairs_a_plannable_title_search_before_explain() {
    for stored in [false, true] {
        let (_temp, session) = articles(stored);
        let recorded = client(&[BY_TITLE, BY_SECTION]);
        let answer = ask(
            &session,
            &recorded,
            &Conversation::default(),
            question(CLIMATE),
        );
        let Outcome::Rows(rows) = answer.outcome.unwrap() else {
            panic!("expected rows")
        };
        assert_eq!(
            rows.rows,
            [[Value::String("Section result".into()), Value::Integer(1)]]
        );
        assert_eq!(answer.trace.attempts.len(), 2);
        let first = &answer.trace.attempts[0];
        assert!(first.draft.is_err());
        assert!(first.explain.is_none());
        assert!(answer.trace.final_draft().is_some());
        let prompts = requests(&recorded);
        assert!(prompts[1].contains(CLIMATE));
        assert!(prompts[1].contains("Diagnostic:") && prompts[1].contains("section"));
        assert!(
            prompts
                .iter()
                .all(|p| !p.contains("A hidden title") && !p.contains("Section result"))
        );
    }
}

#[test]
fn explicit_title_search_still_returns_the_title_match() {
    let (_temp, session) = articles(false);
    for text in [
        "Which five topics appear most often in articles whose titles contain climate?",
        "Which topics appear most often in Climate articles regardless of section?",
        "Which topics appear most often in Climate articles across all sections?",
    ] {
        let recorded = client(&[BY_TITLE]);
        let answer = ask(
            &session,
            &recorded,
            &Conversation::default(),
            question(text),
        );
        let Outcome::Rows(rows) = answer.outcome.unwrap() else {
            panic!("expected rows")
        };
        assert_eq!(
            rows.rows,
            [[Value::String("Title result".into()), Value::Integer(1)]]
        );
        assert_eq!(answer.trace.attempts.len(), 1);
    }
}

#[test]
fn returning_titles_is_distinct_from_filtering_by_title() {
    let (_temp, session) = articles(false);
    let recorded = client(&[
        r#"{"statement":"MATCH (a:Article {title: $term}) RETURN a.title AS title LIMIT 10","params":{"term":"Climate"}}"#,
        r#"{"statement":"MATCH (a:Article {section: $term}) RETURN a.title AS title LIMIT 10","params":{"term":"Climate"}}"#,
    ]);
    let answer = ask(
        &session,
        &recorded,
        &Conversation::default(),
        question("Show the titles of Climate articles."),
    );
    let Outcome::Rows(rows) = answer.outcome.unwrap() else {
        panic!("expected rows")
    };
    assert_eq!(rows.rows, [[Value::String("A hidden title".into())]]);
    assert_eq!(answer.trace.attempts.len(), 2);
    assert!(answer.trace.attempts[0].explain.is_none());
}

#[test]
fn repeated_title_substitution_stops_at_the_repair_limit_without_running() {
    let (_temp, session) = articles(false);
    let recorded = client(&[BY_TITLE; MAX_ATTEMPTS]);
    let answer = ask(
        &session,
        &recorded,
        &Conversation::default(),
        question(CLIMATE),
    );
    assert!(matches!(answer.outcome, Err(AskError::AttemptsExhausted)));
    assert_eq!(answer.trace.attempts.len(), MAX_ATTEMPTS);
    assert!(answer.trace.attempts.iter().all(|a| a.explain.is_none()));
    assert!(answer.trace.run_time.is_none());
}

#[test]
fn preview_identity_uses_effective_guardrails_and_sharing() {
    use relatitor_core::ask::PreviewChange::*;
    use relatitor_core::session::{DEFAULT_TIMEOUT, Namespace};

    let Some(session) = open("typed") else { return };
    let mut q = question("Count");
    q.options.timeout = None;
    let mut options = q.options;
    let mut sharing = q.switches;
    let preview = Conversation::default().preview(&session, q);
    let change = |options, sharing| preview.change(&session, "Count", "recorded", sharing, options);
    options.timeout = Some(Duration::ZERO);
    options.namespace = Namespace::System;
    options.safe_mode = Some(true);
    assert_eq!(change(options, sharing), Unchanged);
    options.timeout = Some(DEFAULT_TIMEOUT + Duration::from_secs(1));
    assert_eq!(change(options, sharing), Context);
    options.timeout = Some(DEFAULT_TIMEOUT);
    let mut limited = options;
    limited.row_limit = Some(3);
    assert_eq!(change(limited, sharing), Context);
    sharing.result_rows = true;
    assert_eq!(change(options, sharing), Context);
    assert_eq!(
        preview.change(&session, "Changed", "recorded", sharing, options),
        Draft
    );
    assert_eq!(
        preview.change(&session, "Count", "other", sharing, options),
        Draft
    );
    let empty = Conversation::default().preview(&session, question(" \n "));
    assert!(matches!(
        empty.request(),
        Some(Err(AskError::EmptyQuestion))
    ));
}

#[test]
fn ask_preview_matches_recorded_initial_follow_up_and_truncated_prompts() {
    use relatitor_core::ask::{ContextSource, DEFAULT_CONTEXT_BYTES, Request};

    let (Some(session), Some(other)) = (open("typed"), open("ontology")) else {
        return;
    };
    let send = |db: &Session,
                thread: &Conversation,
                question: Question,
                reply: &str,
                check: &dyn Fn(&Request<'_>)| {
        let recorded = client(&[reply]);
        let mut preview = thread.preview(db, question);
        wait_for_preview(|| preview.poll());
        let request = preview.request().unwrap().unwrap();
        check(&request);
        let expected = request.prompt();
        assert!(recorded.take_requests().is_empty());
        let answer = finish(db, &mut preview.start(recorded.clone()));
        assert!(answer.outcome.is_ok());
        let requests = recorded.take_requests();
        assert!(matches!(&requests[..], [RecordedRequest::Prompt(actual)] if *actual == expected));
        answer.conversation
    };

    let first = send(
        &session,
        &Conversation::default(),
        question("List places"),
        PLACE,
        &|r| {
            assert_eq!(r.question, "List places");
            assert_eq!(r.thread, "[]");
            assert_eq!(r.context.source(), ContextSource::Schema);
            let parts = r.context.sections();
            assert!(parts.graph.iter().any(|line| line.contains("HELD_IN")));
            assert!(parts.indexes[0].contains("place_location"));
            assert!(parts.samples.is_empty() && parts.rows.is_empty());
        },
    );
    for sample_values in [false, true] {
        for result_rows in [false, true] {
            let mut q = question("Count them");
            q.switches = AiDataSwitches {
                sample_values,
                result_rows,
            };
            send(&session, &first, q, COUNT, &|r| {
                assert_eq!(r.exchanges, 1);
                assert!(r.thread.contains("List places") && r.thread.contains("MATCH (n:Place)"));
                let parts = r.context.sections();
                assert_eq!(!parts.samples.is_empty(), sample_values);
                assert_eq!(!parts.rows.is_empty(), result_rows);
                assert_eq!(r.context.as_str().contains("example.org"), sample_values);
                assert_eq!(r.context.as_str().contains("\"row\":"), result_rows);
                assert!(!r.context.as_str().contains("company_name"));
            });
        }
    }
    let mut other_question = question("Another database");
    other_question.switches.result_rows = true;
    send(
        &other,
        &first,
        other_question,
        r#"{"statement":"RETURN $n","params":{"n":1}}"#,
        &|r| {
            assert_eq!(r.thread, "[]");
            assert_eq!(r.context.source(), ContextSource::Ontology);
            let parts = r.context.sections();
            assert!(parts.graph[0].contains("relatitor-basic"));
            assert!(
                parts
                    .indexes
                    .iter()
                    .any(|line| line.contains("company_name"))
            );
            assert!(parts.rows.is_empty());
            assert!(!r.context.as_str().contains("place_location"));
        },
    );
    let oversized = serde_json::json!({
        "statement": "RETURN $value",
        "params": {"value": "x".repeat(DEFAULT_CONTEXT_BYTES)}
    })
    .to_string();
    let mut with_samples = question("Long answer");
    with_samples.switches.sample_values = true;
    let previous = send(&session, &first, with_samples, &oversized, &|_| {});
    let mut follow_up = question("Count");
    follow_up.switches.result_rows = true;
    send(&session, &previous, follow_up, COUNT, &|r| {
        assert!(r.context.truncated());
        assert!(r.context.as_str().len() <= DEFAULT_CONTEXT_BYTES);
        assert!(r.context.sections().rows.is_empty());
        assert!(r.thread.contains("Long answer"));
        assert!(!r.thread.contains("RETURN $value"));
        assert!(!r.context.as_str().contains("example.org"));
    });
}

#[test]
fn explain_failure_isolated_review_stops_at_the_first_draft_or_plan() {
    use relatitor_core::ask::CorrectionPreview;

    let Some(session) = open("typed") else { return };
    let mut q = question("Prior question");
    q.switches = AiDataSwitches {
        sample_values: true,
        result_rows: true,
    };
    let prior = ask(&session, &client(&[PLACE]), &Conversation::default(), q);
    assert!(matches!(prior.outcome, Ok(Outcome::Rows(_))));
    let follow_up = || {
        let mut q = question("Fix this statement");
        q.switches = AiDataSwitches {
            sample_values: true,
            result_rows: true,
        };
        q
    };
    let inspect = |thread: &Conversation| {
        let mut ordinary = thread.preview(&session, follow_up());
        wait_for_preview(|| ordinary.poll());
        let request = ordinary.request().unwrap().unwrap();
        (
            request.exchanges,
            request.context.samples(),
            request.context.rows(),
        )
    };
    let shared = inspect(&prior.conversation);
    assert!(shared.0 == 1 && shared.1 > 0 && shared.2 > 0);

    for reply in ["invalid output", MISS, COUNT, CREATE] {
        let recorded = client(&[reply, COUNT]);
        let mut review = CorrectionPreview::new(&session, follow_up());
        for _ in 0..2 {
            review = *review.check(recorded.clone()).err().expect("still pending");
            assert!(review.preview().request().is_none());
            assert!(recorded.take_requests().is_empty());
        }
        wait_for_preview(|| review.poll());
        assert!(review.poll());
        let request = review.preview().request().unwrap().unwrap();
        assert_eq!(request.thread, "[]");
        assert_eq!(request.context.samples(), 0);
        assert_eq!(request.context.rows(), 0);
        let expected = request.prompt();
        assert!(recorded.take_requests().is_empty());
        let Ok(mut turn) = review.check(recorded.clone()) else {
            panic!("preview ready")
        };
        let answer = finish(&session, &mut turn);
        assert!(
            matches!(&recorded.take_requests()[..], [RecordedRequest::Prompt(actual)] if *actual == expected)
        );
        assert_eq!(answer.trace.attempts.len(), 1);
        assert!(answer.trace.run_time.is_none());
        match reply {
            COUNT => assert!(matches!(answer.outcome, Ok(Outcome::Suggestion))),
            CREATE => assert!(matches!(answer.outcome, Ok(Outcome::NeedsApproval))),
            _ => assert!(matches!(answer.outcome, Err(AskError::SuggestionRejected))),
        }
        assert_eq!(inspect(&answer.conversation).0, 0);
    }
    assert_eq!(inspect(&prior.conversation), shared);
}
