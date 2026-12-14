//! Offline scripts of replies. No credentials, network, sleeps or file I/O.
//! The caller can inspect each exact outbound prompt, including repairs.

use std::collections::VecDeque;
use std::sync::Mutex;

use super::{CancelToken, Embedding, ModelClient, ModelError, Prompt, Usage};

#[derive(Clone, PartialEq, Eq)]
pub enum RecordedRequest {
    Prompt(Prompt),
    Embedding { model: String, text: String },
}

pub enum RecordedReply {
    Text { chunks: Vec<String>, usage: Usage },
    Embedding(Embedding),
    Error(ModelError),
}

impl RecordedReply {
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text {
            chunks: vec![value.into()],
            usage: Usage::default(),
        }
    }
}

/// Each call takes one reply. Exhaustion or the wrong kind of reply fails
/// explicitly, so an unexpected extra request never contacts a provider.
pub struct RecordedClient {
    replies: Mutex<VecDeque<RecordedReply>>,
    requests: Mutex<Vec<RecordedRequest>>,
}

impl RecordedClient {
    pub fn new(replies: impl IntoIterator<Item = RecordedReply>) -> Self {
        Self {
            replies: Mutex::new(replies.into_iter().collect()),
            requests: Mutex::default(),
        }
    }

    pub fn take_requests(&self) -> Vec<RecordedRequest> {
        std::mem::take(&mut *self.requests.lock().unwrap())
    }

    fn reply(
        &self,
        request: RecordedRequest,
        cancel: &CancelToken,
    ) -> Result<RecordedReply, ModelError> {
        if cancel.is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        self.requests.lock().unwrap().push(request);
        match self.replies.lock().unwrap().pop_front() {
            Some(RecordedReply::Error(error)) => Err(error),
            Some(reply) => Ok(reply),
            None => Err(ModelError::InvalidResponse),
        }
    }
}

impl ModelClient for RecordedClient {
    fn stream(
        &self,
        prompt: &Prompt,
        cancel: &CancelToken,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Usage, ModelError> {
        let RecordedReply::Text { chunks, usage } =
            self.reply(RecordedRequest::Prompt(prompt.clone()), cancel)?
        else {
            return Err(ModelError::InvalidResponse);
        };
        for chunk in chunks {
            on_text(&chunk);
            if cancel.is_cancelled() {
                return Err(ModelError::Cancelled);
            }
        }
        Ok(usage)
    }

    fn embed(
        &self,
        model: &str,
        text: &str,
        cancel: &CancelToken,
    ) -> Result<Embedding, ModelError> {
        let request = RecordedRequest::Embedding {
            model: model.into(),
            text: text.into(),
        };
        match self.reply(request, cancel)? {
            RecordedReply::Embedding(value) => Ok(value),
            _ => Err(ModelError::InvalidResponse),
        }
    }
}
