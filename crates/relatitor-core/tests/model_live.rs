//! Local, potentially billable smoke check. See docs/model-client.md.
//! No environment file is opened unless this test is explicitly enabled.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::Arc;

use relatitor_core::model::{Message, ModelClient, ModelError, Prompt, ProviderClient};
use relatitor_core::session::CancelToken;
use relatitor_core::settings::{MemorySecrets, ModelProvider, SecretKey, SecretValue, Secrets};

const MODEL: &str = "gpt-4.1-mini";

/// Never source a file, expand variables, set the process environment or
/// include input lines in diagnostics. Accept a plain or quoted single line.
fn local_key() -> SecretValue {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.env");
    let file = File::open(path).expect("the ignored .env must exist in this checkout");
    for line in BufReader::new(file).lines() {
        let line = line.expect("could not read the local file");
        if let Some((name, value)) = line.trim().split_once('=')
            && name.trim() == "OPENAI_API_KEY"
        {
            let value = value.trim().trim_matches(['\'', '"']);
            assert!(!value.is_empty(), "OPENAI_API_KEY is empty");
            return SecretValue::new(value);
        }
    }
    panic!("missing OPENAI_API_KEY");
}

#[test]
#[ignore = "two billable OpenAI requests, requires RELATITOR_LIVE_OPENAI=1"]
fn openai_stream_and_stop() {
    if std::env::var("RELATITOR_LIVE_OPENAI").as_deref() != Ok("1") {
        eprintln!("Skipping live OpenAI check. See docs/model-client.md.");
        return;
    }
    eprintln!(
        "OpenAI v1/responses, {MODEL}. Two synthetic counting prompts, up to 64 output tokens each. No database data."
    );
    let secrets = Arc::new(MemorySecrets::new());
    let provider = ModelProvider::OpenAi;
    secrets
        .set(SecretKey::ApiKey(provider), &local_key())
        .unwrap();
    let client = ProviderClient::new(provider, secrets);
    let prompt = Prompt {
        model: MODEL.into(),
        system: "Answer in digits only, separated by spaces.".into(),
        messages: vec![Message::User("Count from 1 through 10.".into())],
        max_tokens: 64,
    };

    let mut received = false;
    let usage = client
        .stream(&prompt, &CancelToken::new(), &mut |chunk| {
            received |= !chunk.is_empty();
        })
        .unwrap();
    assert!(received && usage.input_tokens > 0 && usage.output_tokens > 0);

    let cancel = CancelToken::new();
    let result = client.stream(&prompt, &cancel, &mut |_| cancel.cancel());
    assert_eq!(result, Err(ModelError::Cancelled));
}

#[test]
#[ignore = "up to four billable OpenAI calls with synthetic basic fixture schema"]
fn openai_ask_basic() {
    use relatitor_core::ask::{Conversation, Outcome, Question};
    use relatitor_core::engine::RelateEngine;
    use relatitor_core::result::Value;
    use relatitor_core::session::{Location, Session};
    use std::time::{Duration, Instant};
    if std::env::var("RELATITOR_LIVE_OPENAI").as_deref() != Ok("1") {
        eprintln!("Skipping live OpenAI check. See docs/model-client.md.");
        return;
    }
    eprintln!("OpenAI v1/responses, {MODEL}. Count people on basic.rl. Schema and indexes only.");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out/basic.rl");
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path))
        .expect("build the basic fixture");
    let secrets = Arc::new(MemorySecrets::new());
    let provider = ModelProvider::OpenAi;
    secrets
        .set(SecretKey::ApiKey(provider), &local_key())
        .unwrap();
    let mut turn = Conversation::default().start(
        &session,
        Arc::new(ProviderClient::new(provider, secrets)),
        Question {
            model: MODEL.into(),
            text: "How many people are there? Return only the count.".into(),
            switches: Default::default(),
            options: Default::default(),
        },
    );
    let start = Instant::now();
    loop {
        if let Some(answer) = turn.try_take(&session) {
            let Some(context) = answer.trace.context else {
                panic!("no context")
            };
            assert_eq!((context.samples(), context.rows()), (0, 0));
            let Ok(Outcome::Rows(rows)) = answer.outcome else {
                panic!("expected a read")
            };
            assert!(rows.rows == [[Value::Integer(30)]], "unexpected count");
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(120), "Ask timed out");
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
#[ignore = "one billable OpenAI call with synthetic basic fixture schema"]
fn openai_ontology_basic() {
    use relatitor_core::engine::RelateEngine;
    use relatitor_core::ontology::{self, draft::Request};
    use relatitor_core::session::{Location, RunOptions, Session};
    if std::env::var("RELATITOR_LIVE_OPENAI").as_deref() != Ok("1") {
        eprintln!("Skipping live OpenAI check. See docs/model-client.md.");
        return;
    }
    eprintln!(
        "OpenAI v1/responses, {MODEL}. Draft an ontology from basic.rl. Schema and indexes only."
    );
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out/basic.rl");
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path))
        .expect("build the basic fixture");
    let options = RunOptions::background();
    assert!(ontology::get(&session, options).wait().unwrap().is_none());
    let secrets = Arc::new(MemorySecrets::new());
    let provider = ModelProvider::OpenAi;
    secrets
        .set(SecretKey::ApiKey(provider), &local_key())
        .unwrap();
    let result = Request::from_data(
        &session,
        options,
        false,
        Arc::new(ProviderClient::new(provider, secrets)),
        MODEL.into(),
    )
    .wait();
    assert!(ontology::get(&session, options).wait().unwrap().is_none());
    let Ok(draft) = result else {
        panic!("no valid draft was returned")
    };
    let model = draft.document().model();
    assert_eq!((model.nodes.len(), model.relationships.len()), (3, 3));
    assert!(
        model
            .nodes
            .values()
            .any(|node| !node.description.trim().is_empty())
    );
}

#[test]
#[ignore = "one billable OpenAI embedding request, requires RELATITOR_LIVE_OPENAI=1"]
fn openai_embedding_small() {
    if std::env::var("RELATITOR_LIVE_OPENAI").as_deref() != Ok("1") {
        eprintln!("Skipping live OpenAI check. See docs/model-client.md.");
        return;
    }
    let provider = ModelProvider::OpenAi;
    let secrets = Arc::new(MemorySecrets::new());
    secrets
        .set(SecretKey::ApiKey(provider), &local_key())
        .unwrap();
    let client = ProviderClient::new(provider, secrets);
    let embedding = client
        .embed(
            "text-embedding-3-small",
            "Pines grow on the island.",
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(embedding.vector.len(), 1_536);
    assert!(embedding.vector.iter().all(|value| value.is_finite()));
}

/// An explicitly selected, disposable archive copy. A general opt-in for
/// synthetic prompts must never implicitly opt in a real database.
fn nyt_copy(variable: &str) -> Option<relatitor_core::session::Session> {
    use relatitor_core::engine::RelateEngine;
    use relatitor_core::session::{Location, Session};
    if std::env::var("RELATITOR_LIVE_OPENAI").as_deref() != Ok("1") {
        return None;
    }
    let Some(path) = std::env::var_os(variable).filter(|p| !p.is_empty()) else {
        eprintln!("Skipping local NYTimes check. See docs/model-client.md.");
        return None;
    };
    Some(
        Session::open_snapshot(&RelateEngine, &Location::path(path))
            .expect("could not open NYTimes snapshot"),
    )
}

fn openai_client() -> Arc<ProviderClient> {
    let secrets = Arc::new(MemorySecrets::new());
    let provider = ModelProvider::OpenAi;
    secrets
        .set(SecretKey::ApiKey(provider), &local_key())
        .unwrap();
    Arc::new(ProviderClient::new(provider, secrets))
}

#[test]
#[ignore = "one billable OpenAI call with schema from RELATITOR_NYT_DRAFT_COPY"]
fn openai_ontology_nyt() {
    use relatitor_core::ontology::{self, Document, Neo4jType, draft::Request};
    use relatitor_core::session::RunOptions;

    let Some(session) = nyt_copy("RELATITOR_NYT_DRAFT_COPY") else {
        return;
    };
    let options = RunOptions::background();
    assert!(ontology::get(&session, options).wait().unwrap().is_none());
    let check = |doc: &Document| {
        let model = doc.model();
        assert_eq!((model.nodes.len(), model.relationships.len()), (7, 6));
        let article = &model.nodes["Article"];
        assert_eq!(article.properties["published"].r#type, Neo4jType::Date);
        assert_eq!(article.properties["embedding"].r#type, Neo4jType::ListFloat);
    };
    // Check the input copy before any provider call. The test never drops an ontology.
    let local = Request::from_schema(&session, options)
        .wait()
        .expect("invalid source schema");
    check(local.document());
    eprintln!("OpenAI v1/responses, {MODEL}. NYTimes schema and indexes only.");
    let Ok(draft) =
        Request::from_data(&session, options, false, openai_client(), MODEL.into()).wait()
    else {
        panic!("no valid assisted draft")
    };
    let document = Document::parse(draft.document().source()).expect("invalid draft");
    check(&document);
    assert!(
        !document.model().nodes["Article"]
            .description
            .trim()
            .is_empty()
    );
    let drift = ontology::drift::compare(&session, Some(document), options)
        .wait()
        .expect("local drift check")
        .expect("draft provided");
    assert_eq!(drift.findings.len(), 0, "unexpected schema drift");
    assert!(ontology::get(&session, options).wait().unwrap().is_none());
}

#[test]
#[ignore = "three billable OpenAI Ask turns with ontology from RELATITOR_NYT_ASK_COPY"]
fn openai_ask_nyt() {
    use relatitor_core::ask::{ContextSource, Conversation, Outcome, Question};
    use relatitor_core::ontology;
    use relatitor_core::result::{ResultSet, Value};
    use relatitor_core::session::{Params, RunOptions};
    use std::time::{Duration, Instant};

    let Some(session) = nyt_copy("RELATITOR_NYT_ASK_COPY") else {
        return;
    };
    assert!(
        ontology::get(&session, RunOptions::background())
            .wait()
            .unwrap()
            .is_some()
    );
    let pairs = |result: &ResultSet| {
        let mut topics: Vec<_> = result
            .rows
            .iter()
            .map(|row| match row.as_slice() {
                [Value::String(topic), Value::Integer(n)] => (*n, topic.clone()),
                _ => panic!("expected a topic and its article count"),
            })
            .collect();
        assert_eq!(topics.len(), 5);
        assert!(topics.windows(2).all(|w| w[0].0 >= w[1].0));
        topics.sort_unstable();
        topics
    };
    // Establish two independent baselines before any provider request.
    let reference = |cypher: &str, value: &str| {
        let rows = session
            .run(
                cypher,
                Params::from([("term".into(), Value::String(value.into()))]),
                RunOptions::default(),
            )
            .wait()
            .expect("local reference read");
        pairs(&rows)
    };
    let section = reference(
        "MATCH (a:Article)-[:HAS_TOPIC]->(t:Topic) WHERE a.section = $term RETURN t.name, count(DISTINCT a) AS articles ORDER BY articles DESC LIMIT 5",
        "Climate",
    );
    let title = reference(
        "MATCH (a:Article)-[:HAS_TOPIC]->(t:Topic) WHERE toLower(a.title) CONTAINS $term RETURN t.name, count(DISTINCT a) AS articles ORDER BY articles DESC LIMIT 5",
        "climate",
    );
    assert_eq!(section[4].0, 543, "unexpected archive version");
    assert_eq!(title[4].0, 252, "unexpected archive version");
    let client = openai_client();
    eprintln!("OpenAI v1/responses, {MODEL}. NYTimes ontology and indexes only.");
    for (name, text, expected) in [
        (
            "named category",
            "Which five topics appear most often in Climate articles? Show the topic name and article count, highest first.",
            &section,
        ),
        (
            "explicit section",
            "Which five topics appear most often in articles where the section is exactly Climate? Show the topic and article count, highest first.",
            &section,
        ),
        (
            "explicit title",
            "Which five topics appear most often in articles whose titles contain 'climate' (case insensitive), regardless of section? Show the topic name and article count, highest first.",
            &title,
        ),
    ] {
        let mut turn = Conversation::default().start(
            &session,
            client.clone(),
            Question {
                model: MODEL.into(),
                text: text.into(),
                switches: Default::default(),
                options: Default::default(),
            },
        );
        let start = Instant::now();
        let answer = loop {
            if let Some(answer) = turn.try_take(&session) {
                break answer;
            }
            assert!(start.elapsed() < Duration::from_secs(400), "Ask timed out");
            std::thread::sleep(Duration::from_millis(25));
        };
        let context = answer.trace.context.as_ref().expect("no context");
        assert_eq!(context.source(), ContextSource::Ontology);
        assert_eq!((context.samples(), context.rows()), (0, 0));
        let Ok(Outcome::Rows(rows)) = answer.outcome else {
            panic!("expected a planned read for {name}");
        };
        assert!(answer.trace.final_draft().is_some());
        assert!(
            &pairs(&rows) == expected,
            "{name} differs from the reference"
        );
        eprintln!(
            "{name} matched all five topics and counts in {} attempt(s)",
            answer.trace.attempts.len()
        );
    }
}
