//! Issue #65. Schema reads and the recorded model use a snapshot only.
mod support;
use relatitor_core::{
    engine::RelateEngine,
    model::{Message, RecordedClient, RecordedReply, RecordedRequest},
    ontology::{self, ConstraintType, Document, Neo4jType, draft::Request},
    session::{Location, RunOptions, Session},
};
use std::sync::Arc;

const YAML: &str = include_str!("../../../fixtures/src/ontology.yaml");

fn open(name: &str) -> Option<Session> {
    let fixture = support::fixture(name)?;
    Some(Session::open_snapshot(&RelateEngine, &Location::path(fixture)).unwrap())
}

fn unchanged(session: &Session) {
    assert_eq!(
        ontology::get(session, RunOptions::background())
            .wait()
            .unwrap(),
        None
    );
}

#[test]
fn basic_yields_a_valid_document_with_observed_endpoints_and_constraints() {
    let Some(session) = open("basic") else {
        return;
    };
    let draft = Request::from_schema(&session, RunOptions::background())
        .wait()
        .unwrap();
    let parsed = Document::parse(draft.document().source()).unwrap();
    let model = parsed.model();
    assert_eq!((model.nodes.len(), model.relationships.len()), (3, 3));
    let person = &model.nodes["Person"];
    assert_eq!(person.properties["age"].r#type, Neo4jType::Integer);
    assert_eq!(person.properties["name"].r#type, Neo4jType::String);
    assert!(
        person
            .constraints
            .values()
            .any(|c| c.r#type == ConstraintType::Unique && c.properties == ["id"])
    );
    let works = &model.relationships["WORKS_AT"];
    assert_eq!(works.from.node, "Person");
    assert_eq!(works.to.node, "Company");
    assert_eq!(works.properties["since"].r#type, Neo4jType::Integer);
    assert_eq!(draft.graph(None).relationships().len(), 3);
    unchanged(&session);
}

#[test]
fn assisted_drafting_obeys_the_sample_switch_and_reports_bad_documents() {
    let Some(session) = open("basic") else {
        return;
    };
    let client = Arc::new(RecordedClient::new([
        RecordedReply::text(YAML),
        RecordedReply::text("nodes: ["),
    ]));
    let request = |samples| {
        Request::from_data(
            &session,
            RunOptions::background(),
            samples,
            client.clone(),
            "offline".into(),
        )
    };
    let draft = request(false).wait().unwrap();
    assert_eq!(draft.document().source(), YAML.replace("\r\n", "\n"));
    let problems = request(true).wait().unwrap_err();
    assert!(problems.iter().any(|p| p.position.is_some()));
    let requests = client.take_requests();
    assert_eq!(requests.len(), 2);
    for (index, request) in requests.into_iter().enumerate() {
        let RecordedRequest::Prompt(prompt) = request else {
            panic!("expected a text prompt");
        };
        let [Message::User(context)] = prompt.messages.as_slice() else {
            panic!("expected one user message");
        };
        assert!(context.contains("WORKS_AT"));
        assert_eq!(context.contains("\"sample\""), index == 1);
        assert!(!context.contains("\"row\""));
        if index == 0 {
            assert!(!context.contains("Lisbon"));
        }
    }
    unchanged(&session);
}

#[test]
fn cancel_prevents_model_calls_and_writes() {
    let Some(session) = open("basic") else {
        return;
    };
    let client = Arc::new(RecordedClient::new([RecordedReply::text(YAML)]));
    for request in [
        Request::from_schema(&session, RunOptions::background()),
        Request::from_data(
            &session,
            RunOptions::background(),
            true,
            client.clone(),
            "offline".into(),
        ),
    ] {
        request.cancel_token().cancel();
        assert!(request.wait().is_err());
    }
    assert!(client.take_requests().is_empty());
    unchanged(&session);
}

#[test]
fn property_type_survives_without_any_values() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("typed.rl");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query("CREATE CONSTRAINT expected_year FOR (b:Book) REQUIRE b.year IS :: INTEGER")
            .unwrap();
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    let draft = Request::from_schema(&session, RunOptions::background())
        .wait()
        .unwrap();
    assert_eq!(
        draft.document().model().nodes["Book"].properties["year"].r#type,
        Neo4jType::Integer
    );
    unchanged(&session);
}

#[test]
fn valid_syntax_without_any_node_description_is_not_an_assisted_draft() {
    let Some(session) = open("basic") else { return };
    let no_descriptions = YAML
        .lines()
        .filter(|l| !l.trim_start().starts_with("description:"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(Document::parse(&no_descriptions).is_ok());
    let client = Arc::new(RecordedClient::new([RecordedReply::text(no_descriptions)]));
    let problems = Request::from_data(
        &session,
        RunOptions::background(),
        false,
        client,
        "offline".into(),
    )
    .wait()
    .unwrap_err();
    assert!(problems[0].message.contains("descriptions"));
    unchanged(&session);
}
