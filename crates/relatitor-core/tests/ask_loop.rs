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
