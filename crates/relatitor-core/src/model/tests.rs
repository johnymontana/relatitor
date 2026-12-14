use super::*;
use crate::settings::MemorySecrets;

fn prompt() -> Prompt {
    Prompt {
        model: "example".into(),
        system: "Return a number".into(),
        messages: vec![
            Message::User("How many?".into()),
            Message::Assistant("Two".into()),
            Message::User("Double it".into()),
        ],
        max_tokens: 80,
    }
}

const USAGE: Usage = Usage {
    input_tokens: 23,
    output_tokens: 2,
};

fn reply() -> RecordedReply {
    RecordedReply::Text {
        chunks: vec!["fo".into(), "ur".into()],
        usage: USAGE,
    }
}

#[test]
fn recorded_success_streams_the_script_and_captures_only_the_request() {
    let client = RecordedClient::new([reply()]);
    let mut parts = Vec::new();
    let usage = client.stream(&prompt(), &CancelToken::new(), &mut |s| {
        parts.push(s.to_owned())
    });
    assert_eq!(usage, Ok(USAGE));
    assert_eq!(parts, ["fo", "ur"]);
    assert!(client.take_requests() == [RecordedRequest::Prompt(prompt())]);
    assert!(client.take_requests().is_empty());
}

#[test]
fn recorded_rate_limit_authentication_and_timeout_are_distinct_failures() {
    for error in [
        ModelError::RateLimited,
        ModelError::Authentication,
        ModelError::Timeout,
    ] {
        let client = RecordedClient::new([RecordedReply::Error(error)]);
        let result = client.stream(&prompt(), &CancelToken::new(), &mut |_| panic!());
        assert_eq!(result, Err(error));
    }
}

#[test]
fn cancellation_before_and_during_playback_never_returns_a_partial_success() {
    let client = RecordedClient::new([reply()]);
    let stopped = CancelToken::new();
    stopped.cancel();
    assert_eq!(
        client.stream(&prompt(), &stopped, &mut |_| panic!()),
        Err(ModelError::Cancelled)
    );
    assert!(client.take_requests().is_empty());

    let cancel = CancelToken::new();
    let mut reply = String::new();
    let result = client.stream(&prompt(), &cancel, &mut |chunk| {
        reply.push_str(chunk);
        cancel.cancel();
    });
    assert_eq!(result, Err(ModelError::Cancelled));
    assert_eq!(reply, "fo");
}

#[test]
fn live_client_stops_before_connecting_with_no_key_or_if_cancelled() {
    for provider in [ModelProvider::Anthropic, ModelProvider::OpenAi] {
        let client = ProviderClient::new(provider, Arc::new(MemorySecrets::new()));
        let cancel = CancelToken::new();
        assert_eq!(
            client.stream(&prompt(), &cancel, &mut |_| panic!()),
            Err(ModelError::MissingKey)
        );
        cancel.cancel();
        assert_eq!(
            client.stream(&prompt(), &cancel, &mut |_| panic!()),
            Err(ModelError::Cancelled)
        );
    }
}

#[test]
fn only_the_supplied_messages_and_generation_controls_go_on_the_wire() {
    let turns = json!([
        {"role":"user","content":"How many?"},
        {"role":"assistant","content":"Two"},
        {"role":"user","content":"Double it"},
    ]);
    assert_eq!(
        messages(ModelProvider::OpenAi, &prompt()),
        (
            "/responses",
            json!({
                "model":"example", "instructions":"Return a number", "input":turns,
                "stream":true, "store":false, "max_output_tokens":80,
            })
        )
    );
    assert_eq!(
        messages(ModelProvider::Anthropic, &prompt()),
        (
            "/messages",
            json!({
                "model":"example", "system":"Return a number", "messages":turns,
                "stream":true, "max_tokens":80,
            })
        )
    );
}

const OPENAI: &str = r#"event: response.output_text.delta
data: {"type":"response.output_text.delta","delta":"café"}

data: {"type":"response.output_text.delta",
data: "delta":"!"}

data: {"type":"response.output_text.done","text":"café!"}

data: {"type":"response.completed","response":{"usage":{"input_tokens":23,"output_tokens":2}}}

"#;

const ANTHROPIC: &str = r#"event: message_start
data: {"type":"message_start","message":{"usage":{"input_tokens":23,"output_tokens":1}}}

: heartbeat

data: {"type":"ping"}

data: {"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"private"}}

data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"café"}}

data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"!"}}

data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}

data: {"type":"message_stop"}

"#;

#[test]
fn both_wire_formats_handle_splits_inside_characters_and_between_cr_and_lf() {
    for (provider, body) in [
        (ModelProvider::OpenAi, OPENAI),
        (ModelProvider::Anthropic, ANTHROPIC),
    ] {
        for stream in [body.to_owned(), body.replace('\n', "\r\n")] {
            for size in [1, 7, stream.len()] {
                let mut decoder = stream::Decoder::new(provider);
                let mut text = String::new();
                let cancel = CancelToken::new();
                let usage = stream.as_bytes().chunks(size).find_map(|chunk| {
                    decoder
                        .push(chunk, &cancel, &mut |s| text.push_str(s))
                        .unwrap()
                });
                assert_eq!(usage, Some(USAGE));
                assert_eq!(text, "café!");
            }
        }
    }
}

#[test]
fn stop_discards_later_events_in_the_same_chunk() {
    let mut decoder = stream::Decoder::new(ModelProvider::OpenAi);
    let cancel = CancelToken::new();
    let mut text = String::new();
    let result = decoder.push(OPENAI.as_bytes(), &cancel, &mut |s| {
        text.push_str(s);
        cancel.cancel();
    });
    assert_eq!(result, Err(ModelError::Cancelled));
    assert_eq!(text, "café");
}

#[test]
fn rejected_truncated_and_malformed_events_never_expose_provider_text() {
    use ModelProvider::*;
    for (provider, event, expected) in [
        (
            OpenAi,
            r#"{"type":"response.incomplete"}"#,
            ModelError::Incomplete,
        ),
        (
            OpenAi,
            r#"{"type":"response.failed","message":"private"}"#,
            ModelError::Provider,
        ),
        (
            OpenAi,
            r#"{"type":"response.refusal.delta","delta":"private"}"#,
            ModelError::Refused,
        ),
        (
            OpenAi,
            r#"{"type":"response.completed","response":{}}"#,
            ModelError::InvalidResponse,
        ),
        (
            Anthropic,
            r#"{"type":"error","error":{"message":"private"}}"#,
            ModelError::Provider,
        ),
        (
            Anthropic,
            r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"}}"#,
            ModelError::Incomplete,
        ),
        (
            Anthropic,
            r#"{"type":"message_delta","delta":{"stop_reason":"refusal"}}"#,
            ModelError::Refused,
        ),
        (Anthropic, "private", ModelError::InvalidResponse),
    ] {
        let mut decoder = stream::Decoder::new(provider);
        let response = format!("data: {event}\n\n");
        let err = decoder
            .push(response.as_bytes(), &CancelToken::new(), &mut |_| panic!())
            .unwrap_err();
        assert_eq!(err, expected);
        assert!(!format!("{err:?} {err}").contains("private"));
    }
    let mut remaining = http::MAX_BYTES;
    http::charge(&mut remaining, http::MAX_BYTES).unwrap();
    assert_eq!(http::charge(&mut remaining, 1), Err(ModelError::TooLarge));
}

#[test]
fn embedding_includes_input_usage_and_rejects_missing_or_non_finite_vectors() {
    let value =
        embedding(br#"{"data":[{"embedding":[1.0,-0.5]}],"usage":{"prompt_tokens":3}}"#).unwrap();
    assert_eq!(
        value.usage,
        Usage {
            input_tokens: 3,
            output_tokens: 0
        }
    );
    assert_eq!(value.vector, [1., -0.5]);
    let client = RecordedClient::new([RecordedReply::Embedding(value.clone())]);
    let cancel = CancelToken::new();
    assert!(client.embed("model", "words", &cancel) == Ok(value));
    assert!(
        client.take_requests()
            == [RecordedRequest::Embedding {
                model: "model".into(),
                text: "words".into()
            }]
    );
    for data in ["[]", r#"[{"embedding":[]}]"#, r#"[{"embedding":[1e80]}]"#] {
        let body = format!(r#"{{"data":{data},"usage":{{"prompt_tokens":1}}}}"#);
        assert!(matches!(
            embedding(body.as_bytes()),
            Err(ModelError::InvalidResponse)
        ));
    }
    let client = ProviderClient::new(ModelProvider::Anthropic, Arc::new(MemorySecrets::new()));
    assert!(matches!(
        client.embed("model", "words", &cancel),
        Err(ModelError::UnsupportedEmbedding)
    ));
}

#[test]
fn stop_during_keychain_access_prevents_the_post() {
    use crate::settings::{SecretKey, SecretValue, SecretsError};

    struct PromptingKeychain(CancelToken);

    impl Secrets for PromptingKeychain {
        fn get(&self, _: SecretKey) -> Result<Option<SecretValue>, SecretsError> {
            self.0.cancel();
            // Invalid as an HTTP header so a regression cannot use the network.
            Ok(Some(SecretValue::new("invalid\nkey")))
        }

        fn set(&self, _: SecretKey, _: &SecretValue) -> Result<(), SecretsError> {
            unreachable!()
        }

        fn delete(&self, _: SecretKey) -> Result<(), SecretsError> {
            unreachable!()
        }
    }

    let cancel = CancelToken::new();
    let client = ProviderClient::new(
        ModelProvider::OpenAi,
        Arc::new(PromptingKeychain(cancel.clone())),
    );
    assert_eq!(
        client.stream(&prompt(), &cancel, &mut |_| panic!()),
        Err(ModelError::Cancelled)
    );
}
