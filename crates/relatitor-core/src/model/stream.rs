//! Server-sent events, decoded incrementally across arbitrary HTTP chunks.
//! The caller bounds the entire stream, including unfinished lines and events.

use serde_json::Value;

use super::{CancelToken, ModelError, ModelProvider, Usage};

pub(super) struct Decoder {
    provider: ModelProvider,
    line: Vec<u8>,
    data: Vec<u8>,
    after_cr: bool,
    input: Option<u64>,
    output: Option<u64>,
}

impl Decoder {
    pub(super) fn new(provider: ModelProvider) -> Self {
        Self {
            provider,
            line: Vec::new(),
            data: Vec::new(),
            after_cr: false,
            input: None,
            output: None,
        }
    }

    /// Only a provider's final event marks success. A transport EOF after a
    /// plausible-looking query is still a truncated reply.
    pub(super) fn push(
        &mut self,
        chunk: &[u8],
        cancel: &CancelToken,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Option<Usage>, ModelError> {
        for &byte in chunk {
            if std::mem::take(&mut self.after_cr) && byte == b'\n' {
                continue;
            }
            if !matches!(byte, b'\r' | b'\n') {
                self.line.push(byte);
                continue;
            }
            self.after_cr = byte == b'\r';
            if self.line.is_empty() && !self.data.is_empty() {
                if cancel.is_cancelled() {
                    return Err(ModelError::Cancelled);
                }
                let event =
                    serde_json::from_slice(&self.data).map_err(|_| ModelError::InvalidResponse)?;
                self.data.clear();
                let usage = self.event(event, on_text)?;
                if cancel.is_cancelled() {
                    return Err(ModelError::Cancelled);
                }
                if usage.is_some() {
                    return Ok(usage);
                }
            } else if let Some(data) = self.line.strip_prefix(b"data:") {
                self.data
                    .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
                self.data.push(b'\n');
            }
            self.line.clear();
        }
        Ok(None)
    }

    fn event(
        &mut self,
        event: Value,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Option<Usage>, ModelError> {
        let kind = event["type"].as_str().ok_or(ModelError::InvalidResponse)?;
        match (self.provider, kind) {
            (_, "error") | (ModelProvider::OpenAi, "response.failed") => {
                return Err(ModelError::Provider);
            }
            (ModelProvider::OpenAi, "response.incomplete") => return Err(ModelError::Incomplete),
            (ModelProvider::OpenAi, "response.refusal.delta") => return Err(ModelError::Refused),
            (ModelProvider::OpenAi, "response.output_text.delta") => {
                on_text(event["delta"].as_str().ok_or(ModelError::InvalidResponse)?);
            }
            (ModelProvider::OpenAi, "response.completed") => {
                let usage = &event["response"]["usage"];
                self.input = usage["input_tokens"].as_u64();
                self.output = usage["output_tokens"].as_u64();
                return self.finish();
            }
            (ModelProvider::Anthropic, "message_start") => {
                let usage = &event["message"]["usage"];
                self.input = usage["input_tokens"].as_u64();
            }
            (ModelProvider::Anthropic, "content_block_delta") => {
                let delta = &event["delta"];
                if delta["type"] == "text_delta" {
                    on_text(delta["text"].as_str().ok_or(ModelError::InvalidResponse)?);
                }
            }
            (ModelProvider::Anthropic, "message_delta") => {
                // Cumulative, not a new charge for every event.
                let usage = &event["usage"];
                self.input = usage["input_tokens"].as_u64().or(self.input);
                self.output = usage["output_tokens"].as_u64().or(self.output);
                match event["delta"]["stop_reason"].as_str() {
                    Some("refusal") => return Err(ModelError::Refused),
                    Some("end_turn" | "stop_sequence") | None => {}
                    Some(_) => return Err(ModelError::Incomplete),
                }
            }
            (ModelProvider::Anthropic, "message_stop") => return self.finish(),
            // Pings, thinking, full-text echoes and future events are not text deltas.
            _ => {}
        }
        Ok(None)
    }

    fn finish(&self) -> Result<Option<Usage>, ModelError> {
        Ok(Some(Usage {
            input_tokens: self.input.ok_or(ModelError::InvalidResponse)?,
            output_tokens: self.output.ok_or(ModelError::InvalidResponse)?,
        }))
    }
}
