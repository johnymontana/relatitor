//! The coordinator never opens a store. It decides which source can run
//! next and accepts each wire response once, on the originating run only.

use super::message;
use relatitor_core::across::BrowserRun;
use relatitor_core::session::{DEFAULT_TIMEOUT, SessionError};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct QueryAcross(BrowserRun);

#[wasm_bindgen]
impl QueryAcross {
    #[wasm_bindgen(constructor)]
    pub fn new(targets: &str, statement: &str, parameters: &str) -> Result<Self, JsValue> {
        let selected = serde_json::from_str(targets).map_err(message)?;
        BrowserRun::start(selected, statement, parameters)
            .map(Self)
            .map_err(message)
    }

    pub fn claim(&mut self) -> Option<usize> {
        self.0.claim()
    }

    pub fn wire(&self) -> String {
        self.0.wire().to_owned()
    }

    pub fn statement(&self) -> String {
        self.0.statement().to_owned()
    }

    pub fn settle(
        &mut self,
        index: usize,
        source: &str,
        elapsed_ms: u32,
        kind: &str,
        payload: &str,
    ) -> Result<(), JsValue> {
        let current = serde_json::from_str(source).map_err(message)?;
        let reply = match kind {
            "rows" => Ok(payload),
            "timeout" => Err(SessionError::TimedOut {
                limit: DEFAULT_TIMEOUT,
            }),
            "stopped" => Err(SessionError::Cancelled),
            "disconnected" => Err(SessionError::Closed),
            "locked" => Err(SessionError::Locked {
                path: Default::default(),
            }),
            "limit" => Err(SessionError::Unsupported {
                message: payload.into(),
            }),
            _ => Err(SessionError::Engine {
                message: payload.into(),
            }),
        };
        self.0.settle(index, current, elapsed_ms, reply);
        Ok(())
    }

    pub fn complete(&self) -> bool {
        self.0.complete()
    }

    pub fn report(&self) -> Result<String, JsValue> {
        self.0.report().map_err(message)
    }

    pub fn stop(&mut self) {
        self.0.stop();
    }
}
