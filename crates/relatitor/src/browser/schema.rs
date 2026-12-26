use relatitor_core::viewer::catalog::{Catalog, schema};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn schema_matrix(input: &str, reference: Option<usize>) -> Result<String, JsError> {
    if input.len() > 4 * 1024 * 1024 {
        return Err(JsError::new(
            "Catalogs exceed 4 MiB. Compare fewer sources or smaller snapshots.",
        ));
    }
    let columns: Vec<Option<Catalog>> = serde_json::from_str(input)?;
    let matrix = schema::align(&columns, reference).map_err(|e| JsError::new(&e))?;
    Ok(serde_json::to_string(&matrix)?)
}
