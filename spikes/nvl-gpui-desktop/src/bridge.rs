//! JSON bridge between Rust and the NVL page. One shape each way.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// JS -> Rust, posted with `window.ipc.postMessage(JSON.stringify(msg))`.
#[derive(Debug, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FromJs {
    Ready { w: f64, h: f64, webgl2: bool, href: String },
    Rendered { node_count: usize, rel_count: usize, non_blank: bool, colours: usize, why: String },
    NodeClick { id: String, labels: Vec<String>, properties: Value, synthetic: Value },
    CanvasClick,
    NodesMoved { positions: Vec<Pos>, synthetic: Value },
    DrawEnded { rel: Value, node: Value },
    Resized { w: f64, h: f64 },
    Ack { cmd: String, req_id: Option<u64>, ok: bool, detail: Value },
    Resources { origin: String, names: Vec<String> },
    Error { msg: String },
    /// A keydown the page received (real-input pass).
    Key { key: String, meta: bool, ctrl: bool, shift: bool, alt: bool },
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Pos {
    pub id: String,
    pub x: f64,
    pub y: f64,
}

/// Rust -> JS, delivered with `evaluate_script("window.nvlBridge.receive(<json>)")`.
#[derive(Debug, Serialize)]
#[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ToJs {
    AddNodeAndRel { id: String, node: Value, rel: Value, req_id: u64 },
    Fit { req_id: u64 },
    Mode { value: String, req_id: u64 },
    SelftestDrag { req_id: u64 },
    OfflineReport,
}

impl ToJs {
    /// Wrapped so that a failure inside the page (e.g. nvlBridge not defined yet, or after a
    /// reload) is posted back to Rust instead of being dropped by evaluate_script.
    pub fn script(&self) -> String {
        format!(
            "try{{window.nvlBridge.receive({})}}catch(e){{window.ipc.postMessage(JSON.stringify({{t:'error',msg:'bridge eval: '+((e&&e.message)||e)}}))}}",
            serde_json::to_string(self).expect("serialize")
        )
    }
}
