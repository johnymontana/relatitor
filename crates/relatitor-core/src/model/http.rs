//! Bounded POSTs. Stop wakes the caller even during a stalled connect, body
//! read or backoff. Dropping the future drops the request and its response.

use std::future::poll_fn;
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

use reqwest::{Method, Response, header::RETRY_AFTER};

use super::{ModelError, ProviderClient};
use crate::provider;
use crate::session::CancelToken;
use crate::settings::SecretKey;

const TIMEOUT: Duration = Duration::from_secs(90);
pub(super) const MAX_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn charge(remaining: &mut usize, bytes: usize) -> Result<(), ModelError> {
    *remaining = remaining.checked_sub(bytes).ok_or(ModelError::TooLarge)?;
    Ok(())
}

pub(super) fn error(err: reqwest::Error) -> ModelError {
    if err.is_timeout() {
        ModelError::Timeout
    } else {
        ModelError::Network
    }
}

/// One runtime per call, on the caller's worker thread. The deadline covers
/// every attempt, the waits in between and consumption of the entire body.
pub(super) fn run<T>(
    cancel: &CancelToken,
    operation: impl Future<Output = Result<T, ModelError>>,
) -> Result<T, ModelError> {
    if cancel.is_cancelled() {
        return Err(ModelError::Cancelled);
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| ModelError::Network)?;
    runtime.block_on(async {
        let mut io = pin!(tokio::time::timeout(TIMEOUT, operation));
        let mut registered = false;
        poll_fn(|cx| {
            if !registered {
                // This is the outermost future of block_on, always polled by
                // the same task. Register just one wake-up for the whole call.
                let waker = cx.waker().clone();
                cancel.on_cancel(move || waker.wake());
                registered = true;
            }
            if cancel.is_cancelled() {
                return Poll::Ready(Err(ModelError::Cancelled));
            }
            io.as_mut()
                .poll(cx)
                .map(|result| result.unwrap_or(Err(ModelError::Timeout)))
        })
        .await
    })
}

impl ProviderClient {
    pub(super) async fn post(
        &self,
        path: &'static str,
        body: serde_json::Value,
        cancel: &CancelToken,
    ) -> Result<Response, ModelError> {
        let key = self
            .secrets
            .get(SecretKey::ApiKey(self.provider))
            .map_err(|_| ModelError::Keychain)?
            .ok_or(ModelError::MissingKey)?;
        let client = provider::client(TIMEOUT).map_err(error)?;
        retry(Duration::from_secs(1), async || {
            // Reading the key can block on a system prompt. Stop may have
            // arrived during that prompt, before Tokio could poll again.
            if cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
            let response = provider::request(&client, self.provider, &key, Method::POST, path)
                .json(&body)
                .send()
                .await
                .map_err(error)?;
            let after = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|h| h.to_str().ok())
                .and_then(|s| s.parse().ok())
                .map(Duration::from_secs);
            Ok((response.status().as_u16(), after, response))
        })
        .await
    }
}

/// Retry only 429 responses received before the first byte of a reply is
/// delivered. Replaying after any text has arrived could duplicate a draft.
async fn retry<T>(
    initial: Duration,
    mut send: impl AsyncFnMut() -> Result<(u16, Option<Duration>, T), ModelError>,
) -> Result<T, ModelError> {
    for attempt in 0..=2 {
        let (status, after, response) = send().await?;
        match status {
            200..=299 => return Ok(response),
            401 | 403 => return Err(ModelError::Authentication),
            429 if attempt < 2 => {
                drop(response);
                let delay = (initial * (1 << attempt)).max(after.unwrap_or_default());
                if delay >= TIMEOUT {
                    return Err(ModelError::RateLimited);
                }
                tokio::time::sleep(delay).await;
            }
            429 => return Err(ModelError::RateLimited),
            _ => return Err(ModelError::Http(status)),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rate_limits_are_retried_and_at_most_twice() {
        for (statuses, expected, calls) in [
            (vec![429, 429, 200], Ok(()), 3),
            (vec![429, 429, 429], Err(ModelError::RateLimited), 3),
            (vec![401], Err(ModelError::Authentication), 1),
            (vec![503], Err(ModelError::Http(503)), 1),
        ] {
            let mut seen = 0;
            let result = run(
                &CancelToken::new(),
                retry(Duration::ZERO, async || {
                    seen += 1;
                    Ok((statuses[seen - 1], None, ()))
                }),
            );
            assert_eq!(result, expected);
            assert_eq!(seen, calls);
        }
    }

    #[test]
    fn stop_wakes_pending_backoff() {
        let cancel = CancelToken::new();
        let mut calls = 0;
        let result = run(
            &cancel,
            retry(Duration::from_secs(1), async || {
                calls += 1;
                cancel.cancel();
                Ok((429, Some(Duration::from_secs(10)), ()))
            }),
        );
        assert_eq!(result, Err(ModelError::Cancelled));
        assert_eq!(calls, 1);
    }
}
