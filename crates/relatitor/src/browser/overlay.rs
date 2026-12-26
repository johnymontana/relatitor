use super::comparison::ComparisonGraph;
use relatitor_core::viewer::{
    matching::{self, Report},
    overlay,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Overlay {
    report: Report,
    items: Vec<overlay::Item>,
}

#[wasm_bindgen]
impl Overlay {
    #[wasm_bindgen(constructor)]
    pub fn new(pair: &str) -> Result<Overlay, String> {
        if pair.len() > matching::MAX_BYTES {
            return Err("Narrow the pair to 16 MiB.".into());
        }
        let input = serde_json::from_str(pair).map_err(|e| e.to_string())?;
        Ok(Self {
            report: matching::compare(&input)?,
            items: vec![],
        })
    }

    pub fn report(&self) -> Result<String, String> {
        serde_json::to_string(&self.report).map_err(|e| e.to_string())
    }

    pub fn items(&self) -> Result<String, String> {
        serde_json::to_string(&self.items).map_err(|e| e.to_string())
    }

    pub fn show(&mut self, left: bool, right: bool) -> Result<ComparisonGraph, String> {
        self.items.clear();
        let projection = overlay::project(&self.report, [left, right])?;
        self.items = projection.items;
        Ok(ComparisonGraph::from_model(projection.model))
    }
}
