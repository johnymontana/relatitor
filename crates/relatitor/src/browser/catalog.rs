//! The GPUI Wasm module owns the portable reducers. The window can use
//! them without loading another copy of the worker's database engine.

use relatitor_core::viewer::catalog::{self, Catalog, Field};
use relatitor_core::viewer::source::Source;
use wasm_bindgen::prelude::*;

fn encode(value: impl serde::Serialize) -> Result<String, String> {
    serde_json::to_string(&value).map_err(|e| e.to_string())
}

fn decode<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, String> {
    serde_json::from_str(value).map_err(|e| e.to_string())
}

#[wasm_bindgen]
pub struct CatalogReader {
    source: Source,
    catalog: Catalog,
}

#[wasm_bindgen]
impl CatalogReader {
    #[wasm_bindgen(constructor)]
    pub fn new(source: &str) -> Result<CatalogReader, String> {
        let source = decode(source)?;
        Ok(Self {
            source,
            catalog: Catalog::new(source),
        })
    }

    pub fn summary(&self) -> Result<String, String> {
        encode(catalog::SUMMARY)
    }

    pub fn observe(
        &mut self,
        source: &str,
        field: &str,
        timestamp: u64,
        rows: Option<String>,
        error: Option<String>,
    ) -> Result<(), String> {
        let rows = rows
            .as_deref()
            .ok_or_else(|| error.unwrap_or_else(|| "No response".into()));
        if !self
            .catalog
            .observe(decode(source)?, decode::<Field>(field)?, timestamp, rows)
        {
            return Err("The database has changed".into());
        }
        Ok(())
    }

    pub fn result(&self) -> Result<String, String> {
        encode(&self.catalog)
    }

    pub fn lookup(&self, request: &str) -> Result<String, String> {
        encode(catalog::lookup(self.source, decode(request)?)?)
    }
}
