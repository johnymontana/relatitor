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
