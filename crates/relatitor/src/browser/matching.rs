//! Keep typed 64-bit keys and source-local IDs out of JS Number conversion.
use relatitor_core::viewer::matching::{MAX_BYTES, compare};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn compare_graphs(json: &str) -> Result<String, String> {
    if json.len() > MAX_BYTES {
        return Err("Narrow the comparison to 16 MiB of results.".into());
    }
    let input = serde_json::from_str(json).map_err(|e| e.to_string())?;
    serde_json::to_string(&compare(&input)?).map_err(|e| e.to_string())
}
