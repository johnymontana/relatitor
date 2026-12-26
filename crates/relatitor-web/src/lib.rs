//! Narrow boundary for the dedicated worker. Only typed reads cross it.
#![cfg(target_arch = "wasm32")]

mod across;

use relatitor_core::engine::{BrowserEngine, ENGINE_VERSION};
use relatitor_core::session::{Location, Params, RunOptions, Session};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Snapshot(Session);

fn message(error: impl ToString) -> JsValue {
    JsValue::from_str(&error.to_string())
}

#[wasm_bindgen]
impl Snapshot {
    pub fn max_bytes() -> usize {
        BrowserEngine::MAX_BYTES
    }

    pub fn version() -> String {
        ENGINE_VERSION.into()
    }

    #[wasm_bindgen(constructor)]
    pub fn open(bytes: &[u8]) -> Result<Snapshot, JsValue> {
        Session::open_snapshot(&BrowserEngine::new(bytes), &Location::Memory)
            .map(Snapshot)
            .map_err(message)
    }

    pub fn run(&self, statement: &str, parameters: &str) -> Result<String, JsValue> {
        let params: Params = serde_json::from_str(parameters).map_err(message)?;
        let result = self
            .0
            .run(statement, params, RunOptions::default())
            .wait()
            .map_err(message)?;
        serde_json::to_string(&result).map_err(message)
    }

    pub fn explain(&self, statement: &str, parameters: &str) -> Result<String, JsValue> {
        let params: Params = serde_json::from_str(parameters).map_err(message)?;
        let plan = self.0.explain(statement, params).wait().map_err(message)?;
        serde_json::to_string(&plan).map_err(message)
    }
}

#[wasm_bindgen]
pub fn binding_params(parameters: &str) -> Result<String, JsValue> {
    let params = serde_json::from_str(parameters).map_err(message)?;
    let plain = relatitor_core::engine::wasm_wire::parameters(params).map_err(message)?;
    Ok(plain.to_string())
}

#[wasm_bindgen]
pub fn binding_result(text: &str, explain: bool) -> Result<String, JsValue> {
    let result = relatitor_core::engine::wasm_wire::result(text, explain).map_err(message)?;
    serde_json::to_string(&result).map_err(message)
}
