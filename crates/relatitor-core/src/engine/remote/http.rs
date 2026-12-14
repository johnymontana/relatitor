//! Authenticated requests on the session thread. All errors are local
//! messages so an HTTP response cannot echo an authorization header.

use reqwest::{Client, RequestBuilder, StatusCode};
use serde_json::{Value as Json, json};
use std::num::NonZeroU16;
use std::time::Duration;
use tokio::runtime::{Builder, Runtime};

use super::{malformed, unsupported, values};
use crate::session::{CancelToken, Params, Rejection, SessionError};
use crate::settings::SecretValue;

const TYPED: &str = "application/vnd.neo4j.query";
const MAX_RESPONSE: usize = 64 * 1024 * 1024;

pub(super) struct Connection {
    runtime: Runtime,
    client: Client,
    url: String,
    credential: Option<SecretValue>,
}

fn unreachable() -> SessionError {
    SessionError::Io {
        message: "The served endpoint is unavailable. Check the loopback HTTP port, restart the server and retry, or close the database.".into()
    }
}

impl Connection {
    pub(super) fn new(
        port: NonZeroU16,
        credential: Option<SecretValue>,
    ) -> Result<Self, SessionError> {
        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| unreachable())?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .build()
            .map_err(|_| unreachable())?;
        Ok(Self {
            runtime,
            client,
            url: format!("http://127.0.0.1:{port}/db/neo4j/query/v2/tx"),
            credential,
        })
    }

    pub(super) fn query(
        &self,
        statement: &str,
        params: &Params,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Json, SessionError> {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        // Relate 1.6 enforces READ on managed transactions. Autocommit
        // can accept a write at a read-write server even with accessMode
        // set. Start empty, run one statement and only ever roll back.
        let parameters = values::parameters(params)?;
        let mut request = json!({
            "accessMode": "READ",
            "maxExecutionTime": timeout.as_millis().clamp(1,u128::from(u32::MAX)) as u32,
        });
        let started = self.send(self.client.post(&self.url), Some(&request), timeout, cancel)?;
        let id = started["transaction"]["id"]
            .as_str()
            .filter(|id| {
                !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
            .ok_or_else(malformed)?;
        let url = format!("{}/{id}", self.url);
        request["statement"] = Json::String(statement.into());
        request["parameters"] = parameters;
        let result = self.send(self.client.post(&url), Some(&request), timeout, cancel);
        // Also release a known transaction on Stop or a malformed reply.
        // A dropped endpoint will reap idle transactions server-side.
        let rollback = self.send(
            self.client.delete(&url),
            None,
            Duration::from_secs(2),
            &CancelToken::new(),
        );
        let reply = result?;
        rollback?;
        Ok(reply)
    }

    fn send(
        &self,
        builder: RequestBuilder,
        request: Option<&Json>,
        timeout: Duration,
        cancel: &CancelToken,
    ) -> Result<Json, SessionError> {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let mut send = builder
            .header(reqwest::header::ACCEPT, TYPED)
            .header(reqwest::header::CONTENT_TYPE, TYPED)
            .timeout(timeout);
        if let Some(request) = request {
            send = send.json(request);
        }
        if let Some(auth) = &self.credential {
            let Some((name, password)) = auth
                .expose()
                .split_once(':')
                .filter(|(n, p)| !n.is_empty() && !p.is_empty())
            else {
                return Err(unsupported("Enter the credential as username:password."));
            };
            send = send.basic_auth(name, Some(password));
        }
        let map_err = |e: reqwest::Error| {
            if e.is_timeout() {
                SessionError::TimedOut { limit: timeout }
            } else {
                unreachable()
            }
        };
        self.runtime.block_on(async {
            let mut read = std::pin::pin!(async {
                let mut response = send.send().await.map_err(map_err)?;
                let status = response.status();
                if matches!(status, StatusCode::UNAUTHORIZED|StatusCode::FORBIDDEN) {
                    return Err(unsupported("The server refused the credential. Check the username and password and reconnect."));
                }
                if matches!(status, StatusCode::REQUEST_TIMEOUT|StatusCode::GATEWAY_TIMEOUT) {
                    return Err(SessionError::TimedOut { limit:timeout });
                }
                if status.is_redirection() || status == StatusCode::NOT_FOUND {
                    return Err(malformed());
                }
                let mut chunks = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(map_err)? {
                    if chunks.len().saturating_add(chunk.len()) > MAX_RESPONSE {
                        return Err(unsupported("The HTTP response exceeds 64 MiB. Add a LIMIT or return fewer properties."));
                    }
                    chunks.extend_from_slice(&chunk);
                }
                let data:Json = serde_json::from_slice(&chunks).map_err(|_|malformed())?;
                if !status.is_success() || data["errors"].as_array().is_some_and(|errors| !errors.is_empty()) {
                    return Err(SessionError::Rejected {
                        reason: Rejection::Invalid, code: None, span: None,
                        message: format!("Relate refused the remote statement (HTTP {}). Check the query and the server’s limits.",status.as_u16()),
                    });
                }
                Ok(data)
            });
            loop {
                if cancel.is_cancelled() {
                    return Err(SessionError::Cancelled);
                }
                if let Ok(outcome) = tokio::time::timeout(Duration::from_millis(25), &mut read).await {
                    return outcome;
                }
            }
        })
    }
}
