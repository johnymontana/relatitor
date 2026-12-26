use super::comparison::ComparisonGraph;
use relatitor_core::viewer::{
    diff,
    matching::{self, Report},
    overlay,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Overlay {
    report: Report,
    warnings: Option<Vec<String>>,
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
            warnings: None,
            items: vec![],
        })
    }

    pub fn difference(pair: &str) -> Result<Overlay, String> {
        if pair.len() > matching::MAX_BYTES {
            return Err("Narrow captures to 16 MiB combined.".into());
        }
        let input = serde_json::from_str(pair).map_err(|e| e.to_string())?;
        let (report, warnings) = diff::compare(input)?;
        Ok(Self {
            report,
            warnings: Some(warnings),
            items: vec![],
        })
    }

    pub fn warnings(&self) -> Result<String, String> {
        serde_json::to_string(&self.warnings).map_err(|e| e.to_string())
    }

    pub fn report(&self) -> Result<String, String> {
        serde_json::to_string(&self.report).map_err(|e| e.to_string())
    }

    pub fn items(&self) -> Result<String, String> {
        serde_json::to_string(&self.items).map_err(|e| e.to_string())
    }

    pub fn show(
        &mut self,
        left: bool,
        right: bool,
        filter: Option<String>,
    ) -> Result<ComparisonGraph, String> {
        self.items.clear();
        let projection = if self.warnings.is_some() {
            let status = filter
                .map(|word| serde_json::from_value(serde_json::Value::String(word)))
                .transpose()
                .map_err(|e| e.to_string())?;
            diff::project(&self.report, [left, right], status)?
        } else {
            overlay::project(&self.report, [left, right])?
        };
        self.items = projection.items;
        Ok(ComparisonGraph::from_model(projection.model))
    }
}
