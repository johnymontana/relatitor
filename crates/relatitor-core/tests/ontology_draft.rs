//! Issue #65. Schema reads and the recorded model use a snapshot only.
mod support;
use relatitor_core::{
    engine::RelateEngine,
    model::{Message, ModelError, RecordedClient, RecordedReply, RecordedRequest},
    ontology::{self, ConstraintType, Document, Neo4jType, draft::Request},
    session::{Location, RunOptions, Session},
};
use std::sync::Arc;

const YAML: &str = include_str!("../../../fixtures/src/ontology.yaml");

fn open(name: &str) -> Option<Session> {
    let fixture = support::fixture(name)?;
    Some(Session::open_snapshot(&RelateEngine, &Location::path(fixture)).unwrap())
}

fn snapshot(statements: &[&str]) -> (tempfile::TempDir, Session) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("draft.rl");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        let mut conn = db.connect().unwrap();
        for statement in statements {
            conn.query(statement).unwrap();
        }
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    (temp, session)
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
fn descriptions_enrich_the_database_schema_even_when_the_model_guesses_wrong() {
    let (_temp, session) = snapshot(&[
        "CREATE CONSTRAINT slug_key FOR (a:Article) REQUIRE a.slug IS UNIQUE",
        "CREATE (:Article {slug:'first', published:date('2025-01-01'), embedding:[0.3,0.4], mixed:1})
            -[:HAS_TOPIC {since:date('2024-01-01'), weights:[0.8,0.2]}]->(topic:Topic {name:'Climate'}),
            (:Article {slug:'second', mixed:'two'}), (:Editor {active:true})-[:HAS_TOPIC]->(topic)",
    ]);
    let reply = r#"schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: 1.0.0
id: suggested
description: News archive.
nodes:
  article:
    label: Article
    description: A published story.
    properties:
      published: {type: STRING, description: Publication date.}
      embedding: {type: FLOAT}
      mixed: {type: INTEGER}
      invented: {type: STRING}
  topic:
    label: Topic
    description: A subject.
    properties:
      name: {description: Preferred term.}
  invented: {label: Place, description: Should not be added.}
relationships:
  about:
    type: HAS_TOPIC
    from: {node: article}
    to: {node: topic}
    description: Tags a story.
    properties:
      since: {type: STRING, description: First assigned.}
      weights: {type: FLOAT}
  invented:
    type: LOCATED_IN
    from: {node: topic}
    to: {node: invented}
"#;
    let client = Arc::new(RecordedClient::new([RecordedReply::text(reply)]));
    let draft = Request::from_data(
        &session,
        RunOptions::background(),
        false,
        client.clone(),
        "offline".into(),
    )
    .wait()
    .unwrap();
    let requests = client.take_requests();
    let [RecordedRequest::Prompt(prompt)] = requests.as_slice() else {
        panic!("expected a single draft request");
    };
    let [Message::User(context)] = prompt.messages.as_slice() else {
        panic!("expected the schema alone");
    };
    assert!(context.contains("DATE NOT NULL"));
    assert!(context.contains("LIST<FLOAT NOT NULL> NOT NULL"));
    assert!(!context.contains("Climate"));
    let parsed = Document::parse(draft.document().source()).unwrap();
    let model = parsed.model();
    assert_eq!(model.description, "News archive.");
    let story = model
        .nodes
        .values()
        .find(|n| n.labels.identifier.as_deref() == Some("Article"))
        .unwrap();
    assert_eq!(story.properties["published"].r#type, Neo4jType::Date);
    assert_eq!(story.properties["embedding"].r#type, Neo4jType::ListFloat);
    assert_eq!(story.properties["mixed"].r#type, Neo4jType::Any);
    assert_eq!(story.properties["slug"].r#type, Neo4jType::String);
    assert_eq!(story.constraints["slug_key"].r#type, ConstraintType::Unique);
    assert!(!story.properties.contains_key("invented"));
    assert_eq!(story.description, "A published story.");
    assert_eq!(
        story.properties["published"].description,
        "Publication date."
    );
    assert_eq!(
        model.nodes["Topic"].properties["name"].description,
        "Preferred term."
    );
    assert_eq!(
        model.nodes["Topic"].properties["name"].r#type,
        Neo4jType::String
    );
    assert!(model.nodes.contains_key("Editor"));
    assert!(!model.nodes.contains_key("Place"));
    assert_eq!(model.relationships.len(), 2);
    let tag = model
        .relationships
        .values()
        .find(|r| r.from.node == "Article")
        .unwrap();
    assert_eq!(tag.r#type, "HAS_TOPIC");
    assert_eq!(tag.to.node, "Topic");
    assert_eq!(tag.description, "Tags a story.");
    assert_eq!(tag.properties["since"].description, "First assigned.");
    assert_eq!(tag.properties["since"].r#type, Neo4jType::Date);
    assert_eq!(tag.properties["weights"].r#type, Neo4jType::ListFloat);
    let other = model
        .relationships
        .values()
        .find(|r| r.from.node == "Editor")
        .unwrap();
    assert_eq!(other.r#type, "HAS_TOPIC");
    assert_eq!(other.to.node, "Topic");
    assert!(other.description.is_empty());
    assert!(other.properties["since"].description.is_empty());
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
    // The provider's descriptions are kept, with the local structure and IDs.
    let person = &draft.document().model().nodes["Person"];
    assert_eq!(person.description, "A person.");
    assert_eq!(person.properties["age"].r#type, Neo4jType::Integer);
    assert!(!draft.document().source().contains('\r'));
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
fn cancellation_by_the_provider_does_not_fall_back_to_a_local_draft() {
    let Some(session) = open("basic") else { return };
    let client = Arc::new(RecordedClient::new([RecordedReply::Error(
        ModelError::Cancelled,
    )]));
    let error = Request::from_data(
        &session,
        RunOptions::background(),
        false,
        client.clone(),
        "offline".into(),
    )
    .wait()
    .unwrap_err();
    assert_eq!(client.take_requests().len(), 1);
    assert_eq!(error[0].message, ModelError::Cancelled.to_string());
    unchanged(&session);
}

#[test]
fn an_existing_ontology_is_never_sent_or_replaced() {
    let Some(session) = open("ontology") else {
        return;
    };
    let stored = || {
        ontology::get(&session, RunOptions::background())
            .wait()
            .unwrap()
            .unwrap()
    };
    let before = stored();
    let client = Arc::new(RecordedClient::new([]));
    let error = Request::from_data(
        &session,
        RunOptions::background(),
        false,
        client.clone(),
        "offline".into(),
    )
    .wait()
    .unwrap_err();
    assert!(error[0].message.contains("already exists"));
    assert!(client.take_requests().is_empty());
    assert_eq!(before, stored());
}

#[test]
fn property_type_survives_without_any_values() {
    let (_temp, session) =
        snapshot(&["CREATE CONSTRAINT expected_year FOR (b:Book) REQUIRE b.year IS :: INTEGER"]);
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
fn drafts_never_cross_join_the_endpoints_of_a_shared_type() {
    let (_temp, session) = snapshot(&["CREATE (:Person)-[:NEXT]->(:Company)-[:NEXT]->(:Place)"]);
    let options = RunOptions::background();
    let client = Arc::new(RecordedClient::new([RecordedReply::text(YAML)]));
    for request in [
        Request::from_schema(&session, options),
        Request::from_data(&session, options, false, client, "offline".into()),
    ] {
        let draft = request.wait().unwrap();
        let mut ends: Vec<_> = draft
            .document()
            .model()
            .relationships
            .values()
            .map(|rel| (rel.from.node.as_str(), rel.to.node.as_str()))
            .collect();
        ends.sort_unstable();
        assert_eq!(ends, [("Company", "Place"), ("Person", "Company")]);
    }
}

#[test]
fn a_second_label_on_a_constrained_endpoint_is_not_a_second_rule() {
    let (_temp, session) = snapshot(&[
        "CREATE CONSTRAINT src FOR (s)-[r:WORKS_AT]->(t) REQUIRE s:Person",
        "CREATE CONSTRAINT since FOR ()-[r:WORKS_AT]->() REQUIRE r.since IS :: DATE",
        "CREATE (:Person:Editor)-[:WORKS_AT {since:date('2025-01-01')}]->(:Company)",
    ]);
    let draft = Request::from_schema(&session, RunOptions::background())
        .wait()
        .unwrap();
    let model = draft.document().model();
    assert_eq!(model.relationships.len(), 1);
    let work = &model.relationships["WORKS_AT"];
    assert_eq!(work.from.node, "Person");
    assert_eq!(work.to.node, "Company");
    assert_eq!(work.constraints.len(), 1);
}

#[test]
fn graph_type_endpoints_survive_both_drafting_paths() {
    let (_temp, session) = snapshot(&[
        "ALTER CURRENT GRAPH TYPE SET {
            (:Person => {name :: STRING}), (:Company => {name :: STRING}),
            (:Person)-[:WORKS_AT => {since :: DATE}]->(:Company)
        }",
        "CREATE (:Person {name:'Alex'})-[:WORKS_AT {since:date('2025-01-01')}]->(:Company {name:'Acme'})",
    ]);
    let options = RunOptions::background();
    let client = Arc::new(RecordedClient::new([RecordedReply::text(YAML)]));
    for request in [
        Request::from_schema(&session, options),
        Request::from_data(&session, options, false, client, "offline".into()),
    ] {
        let draft = request.wait().unwrap();
        let model = draft.document().model();
        assert_eq!(model.relationships.len(), 1);
        let work = &model.relationships["WORKS_AT"];
        assert_eq!(work.from.node, "Person");
        assert_eq!(work.to.node, "Company");
        assert_eq!(work.properties["since"].r#type, Neo4jType::Date);
        assert_eq!(work.constraints.len(), 1);
        assert_eq!(draft.graph(None).relationships().len(), 1);
    }
    unchanged(&session);
}

#[test]
fn declared_endpoints_define_the_pattern_before_the_first_relationship() {
    let (_temp, session) = snapshot(&[
        "CREATE CONSTRAINT src FOR (s)-[r:WORKS_AT]->(t) REQUIRE s:Person",
        "CREATE CONSTRAINT dst FOR (s)-[r:WORKS_AT]->(t) REQUIRE t:Company",
    ]);
    let draft = Request::from_schema(&session, RunOptions::background())
        .wait()
        .unwrap();
    let work = &draft.document().model().relationships["WORKS_AT"];
    assert_eq!(work.from.node, "Person");
    assert_eq!(work.to.node, "Company");
    assert!(work.constraints.is_empty());
    assert_eq!(draft.graph(None).relationships().len(), 1);
    unchanged(&session);
}

#[test]
fn unsupported_label_constraints_still_block_a_draft() {
    let (_temp, session) =
        snapshot(&["CREATE CONSTRAINT verified FOR (p:Person) REQUIRE p:Verified"]);
    let error = Request::from_schema(&session, RunOptions::background())
        .wait()
        .unwrap_err();
    assert!(
        error[0]
            .message
            .contains("cannot represent constraint verified")
    );
    let client = Arc::new(RecordedClient::new([]));
    let error = Request::from_data(
        &session,
        RunOptions::background(),
        false,
        client.clone(),
        "offline".into(),
    )
    .wait()
    .unwrap_err();
    assert!(
        error[0]
            .message
            .contains("cannot represent constraint verified")
    );
    assert!(client.take_requests().is_empty());
    unchanged(&session);
}

#[test]
fn native_vector_coordinates_and_dimension_survive_both_drafting_paths() {
    let Some(session) = open("vectors") else {
        return;
    };
    let reply = "schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json\nversion: 1.0.0\nid: items\nnodes:\n  Item: {label: Item, description: An item.}\nrelationships: {}\n";
    let options = RunOptions::background();
    let client = Arc::new(RecordedClient::new([RecordedReply::text(reply)]));
    for request in [
        Request::from_schema(&session, options),
        Request::from_data(&session, options, false, client, "offline".into()),
    ] {
        let draft = request.wait().unwrap();
        let field = &draft.document().model().nodes["Item"].properties["embedding"];
        assert_eq!(field.r#type, Neo4jType::VectorFloat32);
        assert_eq!(field.dimension, Some(8));
    }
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
