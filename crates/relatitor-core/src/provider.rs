//! Direct provider connections (ADR-0034). Settings tests a key by listing
//! models. It never sends a prompt or anything from a database.
use std::time::Duration;

use reqwest::{Client, Method, RequestBuilder, header::HeaderValue};
use serde::Deserialize;

use crate::settings::{ModelChoice, ModelProvider, SecretValue};

/// The local credential lookup reports presence without retaining the key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CredentialLookup {
    #[default]
    Unchecked,
    Pending,
    Present,
    Missing,
    Unavailable(&'static str),
}

/// Local Ask setup, independent of whether the provider will accept a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskReadiness<'a> {
    Checking,
    Unavailable,
    MissingKey,
    MissingModel,
    Ready(&'a ModelChoice),
}

/// A different provider's saved model cannot be previewed or sent.
pub fn selected_model(provider: ModelProvider, choice: Option<ModelChoice>) -> Option<ModelChoice> {
    choice.filter(|c| c.provider == provider && valid_model_id(&c.model))
}

pub fn ask_readiness(lookup: CredentialLookup, model: Option<&ModelChoice>) -> AskReadiness<'_> {
    use CredentialLookup::*;
    match (lookup, model) {
        (Unchecked | Pending, _) => AskReadiness::Checking,
        (Unavailable(_), _) => AskReadiness::Unavailable,
        (Missing, _) => AskReadiness::MissingKey,
        (Present, None) => AskReadiness::MissingModel,
        (Present, Some(model)) => AskReadiness::Ready(model),
    }
}

pub(crate) fn client(timeout: Duration) -> Result<Client, reqwest::Error> {
    Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
}

/// Only fixed paths from this crate are used. Never take a host or URL from
/// model output or preferences. Mark both kinds of credential sensitive.
pub(crate) fn request(
    client: &Client,
    provider: ModelProvider,
    key: &SecretValue,
    method: Method,
    path: &str,
) -> RequestBuilder {
    match provider {
        ModelProvider::OpenAi => client
            .request(method, format!("https://api.openai.com/v1{path}"))
            .bearer_auth(key.expose()),
        ModelProvider::Anthropic => {
            let request = client
                .request(method, format!("https://api.anthropic.com/v1{path}"))
                .header("anthropic-version", "2023-06-01");
            match HeaderValue::from_str(key.expose()) {
                Ok(mut header) => {
                    header.set_sensitive(true);
                    request.header("x-api-key", header)
                }
                // Let reqwest reject an invalid header before connecting.
                Err(_) => request.header("x-api-key", key.expose()),
            }
        }
    }
}

/// Deliberately omit the response body. Providers can echo a key or part
/// of one even when rejecting the request.
fn rejected(status: u16) -> &'static str {
    match status {
        401 => "The provider rejected this API key (401).",
        403 => "The provider denied access to the model list (403). You can enter a model ID.",
        429 => "The provider rate limit was reached (429). Try again later.",
        500..=599 => "The provider is unavailable. Try again later.",
        _ => "The provider refused the model list request. You can enter a model ID.",
    }
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
}

/// A model ID may be saved in settings. Never save something that looks
/// like a pasted provider credential.
pub fn valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && !id.starts_with("sk-")
        && id.bytes().all(|c| c.is_ascii_graphic())
}

fn parse_models(body: &[u8], key: &SecretValue) -> Result<Vec<String>, &'static str> {
    let list: ModelList = serde_json::from_slice(body)
        .map_err(|_| "The provider returned an invalid model list. Enter a model ID.")?;
    let mut ids: Vec<_> = list
        .data
        .into_iter()
        .map(|model| model.id)
        .filter(|id| valid_model_id(id) && !id.contains(key.expose()))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

/// One bounded GET on the caller's background thread. A manually entered
/// model remains usable if the key cannot list models.
pub fn list_models(
    provider: ModelProvider,
    key: &SecretValue,
) -> Result<Vec<String>, &'static str> {
    let unavailable = "Could not connect to the provider. Check your connection and try again.";
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| unavailable)?;
    runtime.block_on(async {
        let client = client(Duration::from_secs(15)).map_err(|_| unavailable)?;
        let path = match provider {
            ModelProvider::Anthropic => "/models?limit=1000",
            ModelProvider::OpenAi => "/models",
        };
        let mut response = request(&client, provider, key, Method::GET, path)
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "The model list request timed out."
                } else {
                    unavailable
                }
            })?;
        if !response.status().is_success() {
            return Err(rejected(response.status().as_u16()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable)? {
            if body.len() + chunk.len() > 2 * 1024 * 1024 {
                return Err("The model list is too large. Enter a model ID.");
            }
            body.extend_from_slice(&chunk);
        }
        parse_models(&body, key)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_readiness_requires_a_saved_key_and_a_model_for_the_same_provider() {
        use AskReadiness::*;
        use CredentialLookup::{Missing, Pending, Present, Unchecked};
        let selected = ModelChoice {
            provider: ModelProvider::OpenAi,
            model: "recorded".into(),
        };
        assert_eq!(ask_readiness(Unchecked, Some(&selected)), Checking);
        assert_eq!(ask_readiness(Pending, Some(&selected)), Checking);
        assert_eq!(
            ask_readiness(CredentialLookup::Unavailable("locked"), Some(&selected)),
            Unavailable
        );
        assert_eq!(ask_readiness(Missing, None), MissingKey);
        assert_eq!(ask_readiness(Missing, Some(&selected)), MissingKey);
        assert_eq!(ask_readiness(Present, None), MissingModel);
        let model = selected_model(ModelProvider::OpenAi, Some(selected.clone()));
        assert_eq!(ask_readiness(Present, model.as_ref()), Ready(&selected));
        let other = selected_model(ModelProvider::Anthropic, Some(selected.clone()));
        assert_eq!(ask_readiness(Present, other.as_ref()), MissingModel);
        let invalid = ModelChoice {
            model: "sk-private".into(),
            ..selected
        };
        assert!(selected_model(ModelProvider::OpenAi, Some(invalid)).is_none());
    }

    #[test]
    fn authentication_is_confined_to_provider_headers() {
        let client = client(Duration::from_secs(1)).unwrap();
        let key = SecretValue::new("test-only");
        for (provider, host, auth) in [
            (ModelProvider::OpenAi, "api.openai.com", "authorization"),
            (ModelProvider::Anthropic, "api.anthropic.com", "x-api-key"),
        ] {
            let req = request(&client, provider, &key, Method::GET, "/models")
                .build()
                .unwrap();
            assert_eq!(req.url().as_str(), format!("https://{host}/v1/models"));
            assert!(req.body().is_none());
            assert!(req.headers()[auth].is_sensitive());
            assert!(!format!("{req:?}").contains("test-only"));
        }
    }

    #[test]
    fn malformed_and_reflected_values_never_enter_the_picker_or_errors() {
        let key = SecretValue::new("private");
        let sample = br#"{"data":[{"id":"z"},{"id":"a"},{"id":"z"},{"id":"bad private"},{"id":"private"},{"id":"sk-other"}]}"#;
        assert_eq!(parse_models(sample, &key).unwrap(), ["a", "z"]);
        let error = parse_models(br#"{"error":"private"}"#, &key).unwrap_err();
        assert!(!error.contains("private"));
        assert!(rejected(401).contains("401"));
        assert!(!valid_model_id(""));
        assert!(!valid_model_id("sk-ant-example"));
        assert!(valid_model_id("ft:gpt-4.1:example"));
    }
}
