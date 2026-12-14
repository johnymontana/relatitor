//! Streaming text and embeddings for Ask, ontology drafts and semantic search (#58).
//!
//! Call from a worker thread. Each request is independent. There is no conversation
//! state here, so the caller controls exactly what a follow-up sends (ADR-0033).
//! The live client uses the provider's HTTPS API directly (ADR-0034). Tests use
//! [`RecordedClient`]. See `docs/model-client.md` for API versions and manual checks.

mod http;
mod recorded;
mod stream;
#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::Arc;

use serde::Serialize;
use serde_json::json;

use crate::session::CancelToken;
use crate::settings::{ModelProvider, Secrets};

pub use recorded::{RecordedClient, RecordedReply, RecordedRequest};

/// A complete request. Do not log a prompt or its messages, which may contain data.
#[derive(Clone, PartialEq, Eq)]
pub struct Prompt {
    pub model: String,
    pub system: String,
    pub messages: Vec<Message>,
    pub max_tokens: u32,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "role", content = "content", rename_all = "lowercase")]
pub enum Message {
    User(String),
    Assistant(String),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Clone, PartialEq)]
pub struct Embedding {
    pub vector: Vec<f32>,
    pub usage: Usage,
}

/// Errors safe to show in a trace. Never retain response bodies, header values,
/// keychain diagnostics or the text of a network or decoding error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelError {
    MissingKey,
    Keychain,
    Authentication,
    RateLimited,
    Http(u16),
    Network,
    Timeout,
    Cancelled,
    InvalidResponse,
    TooLarge,
    Incomplete,
    Refused,
    Provider,
    UnsupportedEmbedding,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::MissingKey => "Add an API key for this provider in Settings.",
            Self::Keychain => "Could not read the API key from the system keychain.",
            Self::Authentication => "The provider rejected the API key or denied access.",
            Self::RateLimited => "The provider's rate limit was reached. Try again later.",
            Self::Http(status) => return write!(f, "The provider returned HTTP {status}."),
            Self::Network => "Could not communicate with the model provider.",
            Self::Timeout => "The model request timed out.",
            Self::Cancelled => "The model request was stopped.",
            Self::InvalidResponse => "Could not read the model provider's reply.",
            Self::TooLarge => "The model provider's reply was too large.",
            Self::Incomplete => "The model reply ended before it was complete.",
            Self::Refused => "The model declined this request.",
            Self::Provider => "The provider reported an error while streaming.",
            Self::UnsupportedEmbedding => "Embeddings require an OpenAI embedding model.",
        };
        f.write_str(message)
    }
}

impl std::error::Error for ModelError {}

pub trait ModelClient: Send + Sync {
    /// Deliver text as it arrives. A partial reply is for display only. The
    /// caller may use the combined text as a draft only after an `Ok` result.
    fn stream(
        &self,
        prompt: &Prompt,
        cancel: &CancelToken,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Usage, ModelError>;

    /// Embed one string. The caller knows the target index and checks its dimension.
    fn embed(&self, model: &str, text: &str, cancel: &CancelToken)
    -> Result<Embedding, ModelError>;
}

/// A provider with access to the current key. Removing a key affects the very
/// next call, even when reusing a client across turns.
pub struct ProviderClient {
    provider: ModelProvider,
    secrets: Arc<dyn Secrets>,
}

impl ProviderClient {
    pub fn new(provider: ModelProvider, secrets: Arc<dyn Secrets>) -> Self {
        Self { provider, secrets }
    }
}

fn messages(provider: ModelProvider, prompt: &Prompt) -> (&'static str, serde_json::Value) {
    match provider {
        ModelProvider::Anthropic => (
            "/messages",
            json!({
                "model": prompt.model,
                "system": prompt.system,
                "messages": prompt.messages,
                "max_tokens": prompt.max_tokens,
                "stream": true,
            }),
        ),
        ModelProvider::OpenAi => (
            "/responses",
            json!({
                "model": prompt.model,
                "instructions": prompt.system,
                "input": prompt.messages,
                "max_output_tokens": prompt.max_tokens,
                "stream": true,
                "store": false,
            }),
        ),
    }
}

impl ModelClient for ProviderClient {
    fn stream(
        &self,
        prompt: &Prompt,
        cancel: &CancelToken,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Usage, ModelError> {
        http::run(cancel, async {
            let (path, body) = messages(self.provider, prompt);
            let mut response = self.post(path, body, cancel).await?;
            let mut decoder = stream::Decoder::new(self.provider);
            let mut remaining = http::MAX_BYTES;
            while let Some(chunk) = response.chunk().await.map_err(http::error)? {
                http::charge(&mut remaining, chunk.len())?;
                if let Some(usage) = decoder.push(&chunk, cancel, on_text)? {
                    return Ok(usage);
                }
            }
            Err(ModelError::Incomplete)
        })
    }

    fn embed(
        &self,
        model: &str,
        text: &str,
        cancel: &CancelToken,
    ) -> Result<Embedding, ModelError> {
        if self.provider != ModelProvider::OpenAi {
            return Err(ModelError::UnsupportedEmbedding);
        }
        http::run(cancel, async {
            let body = json!({"model": model, "input": text, "encoding_format": "float"});
            let mut response = self.post("/embeddings", body, cancel).await?;
            let mut bytes = Vec::new();
            let mut remaining = http::MAX_BYTES;
            while let Some(chunk) = response.chunk().await.map_err(http::error)? {
                http::charge(&mut remaining, chunk.len())?;
                bytes.extend_from_slice(&chunk);
            }
            embedding(&bytes)
        })
    }
}

fn embedding(bytes: &[u8]) -> Result<Embedding, ModelError> {
    #[derive(serde::Deserialize)]
    struct Data {
        embedding: Vec<f32>,
    }
    #[derive(serde::Deserialize)]
    struct Counts {
        prompt_tokens: u64,
    }
    #[derive(serde::Deserialize)]
    struct Reply {
        data: [Data; 1],
        usage: Counts,
    }

    let Reply {
        data: [data],
        usage,
    } = serde_json::from_slice(bytes).map_err(|_| ModelError::InvalidResponse)?;
    if data.embedding.is_empty() || !data.embedding.iter().all(|v| v.is_finite()) {
        return Err(ModelError::InvalidResponse);
    }
    Ok(Embedding {
        vector: data.embedding,
        usage: Usage {
            input_tokens: usage.prompt_tokens,
            output_tokens: 0,
        },
    })
}
