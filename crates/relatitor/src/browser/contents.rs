//! Keep typed rows in Rust for the lifetime of one reviewed mapping.
use relatitor_core::viewer::contents::{self, Mapping, Observation};
use wasm_bindgen::prelude::*;

fn encode(value: impl serde::Serialize) -> Result<String, String> {
    serde_json::to_string(&value).map_err(|e| e.to_string())
}

fn decode<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, String> {
    serde_json::from_str(value).map_err(|e| e.to_string())
}

#[wasm_bindgen]
pub fn contents_read(mapping: &str) -> Result<String, String> {
    encode(decode::<Mapping>(mapping)?.plan()?)
}

#[wasm_bindgen]
pub struct ContentsData(Observation);

#[wasm_bindgen]
impl ContentsData {
    #[wasm_bindgen(constructor)]
    pub fn new(mapping: &str, version: String, rows: &str) -> Result<ContentsData, String> {
        Ok(Self(Observation::read(decode(mapping)?, version, rows)?))
    }

    pub fn profile(&self) -> Result<String, String> {
        encode(&self.0.profile)
    }

    pub fn pair(&self, other: &ContentsData, detail: bool) -> Result<String, String> {
        encode(contents::pair(&self.0, &other.0, detail)?)
    }

    pub fn inspect(&self, element: &str) -> Result<String, String> {
        encode(self.0.inspect(decode(element)?)?)
    }
}
