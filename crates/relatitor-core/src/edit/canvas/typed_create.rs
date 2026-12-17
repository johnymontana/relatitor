//! Typed entry and Advanced JSON are two views of the same canvas object.
//! Hints never supply values, coerce a draft or restrict the allowed names.

use std::collections::BTreeMap;
use std::ops::Range;

use super::{FormError, Json, name, parse_json, property};
use crate::catalog::{Catalog, ConstraintKind, EntityKind, base_types};
use crate::ontology::{ConstraintType, Document, drift};
use crate::query::{ParamKind, ParamRow, param_row, parse_param, to_json};
use crate::result::Map;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropertyKey {
    pub kind: ParamKind,
    pub required: bool,
}

impl Default for PropertyKey {
    fn default() -> Self {
        Self {
            kind: ParamKind::String,
            required: false,
        }
    }
}

fn kind(ty: &str) -> ParamKind {
    match ty {
        "INTEGER" | "INTEGER8" | "INTEGER16" | "INTEGER32" => ParamKind::Integer,
        "FLOAT" | "FLOAT32" => ParamKind::Float,
        "BOOLEAN" => ParamKind::Boolean,
        list if list.starts_with("LIST") => ParamKind::Json,
        _ => ParamKind::String,
    }
}

pub fn node_keys(
    labels: &str,
    catalog: Option<&Catalog>,
    stored: Option<&Document>,
) -> BTreeMap<String, PropertyKey> {
    let mut keys = BTreeMap::<String, PropertyKey>::new();
    for label in labels.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(catalog) = catalog {
            if let Some(entry) = catalog.label(label) {
                for field in &entry.properties {
                    let hint = keys.entry(field.name.clone()).or_default();
                    if let [ty] = base_types(&field.types).as_slice() {
                        hint.kind = kind(ty);
                    }
                }
            }
            for rule in catalog.constraints.iter().filter(|rule| {
                rule.entity == EntityKind::Node
                    && rule.label_or_type == label
                    && matches!(
                        rule.kind,
                        ConstraintKind::Existence | ConstraintKind::NodeKey
                    )
            }) {
                for key in &rule.properties {
                    keys.entry(key.clone()).or_default().required = true;
                }
            }
        }
        let Some(stored) = stored else { continue };
        for (id, node) in &stored.model().nodes {
            if node.labels.identifier.as_ref().unwrap_or(id) != label {
                continue;
            }
            for (id, field) in &node.properties {
                let key = field.name.as_ref().unwrap_or(id);
                keys.entry(key.clone()).or_default().kind = kind(&drift::expected(field));
            }
            // The ontology reader expands must_exist to EXISTS, as in Review.
            for id in node
                .constraints
                .values()
                .filter(|c| c.r#type == ConstraintType::Exists)
                .flat_map(|c| &c.properties)
            {
                let key = node
                    .properties
                    .get(id)
                    .and_then(|p| p.name.as_ref())
                    .unwrap_or(id);
                keys.entry(key.clone()).or_default().required = true;
            }
        }
    }
    keys
}

/// Only values already accepted by the canvas parser reach this conversion.
pub fn property_rows(properties: &Map) -> Vec<ParamRow> {
    properties
        .iter()
        .map(|(key, value)| {
            let mut row = param_row(key, value);
            // Never flatten a pasted string to fit a single-line input.
            if row.text.contains(['\n', '\r']) {
                row.kind = ParamKind::Json;
                row.text = Json::String(row.text).to_string();
            }
            row
        })
        .collect()
}

/// Use the same scalar parsers as the inspector. A JSON value (including
/// a list or an escaped multiline string) must pass the canvas checks too.
pub fn typed_properties<'a>(
    rows: impl IntoIterator<Item = (&'a str, ParamKind, &'a str)>,
) -> Result<String, String> {
    let mut object = serde_json::Map::new();
    for (key, kind, text) in rows {
        let key = name(key, "property name")?;
        let json = if kind == ParamKind::Json {
            let value = parse_json::<Json>(text).map_err(|e| format!("{key} · {e}"))?;
            property(&value).map_err(|e| format!("{key} · {e}"))?;
            value
        } else {
            let value = parse_param(kind, text).map_err(|e| format!("{key} {e}"))?;
            to_json(&value)
                .filter(|j| !j.is_null())
                .ok_or_else(|| format!("Choose a JSON value for {key}."))?
        };
        if object.insert(key, json).is_some() {
            return Err("Give each property only once.".into());
        }
    }
    serde_json::to_string_pretty(&object).map_err(|e| e.to_string())
}

impl FormError {
    /// serde_json counts bytes from one and reports a trailing comma at
    /// the closing delimiter. Select the comma so Delete fixes the input.
    pub fn property_range(&self, text: &str) -> Option<Range<usize>> {
        let Self::Properties { error, .. } = self else {
            return None;
        };
        if !error.is_syntax() || error.line() == 0 || error.column() == 0 {
            return None;
        }
        let start = text
            .split_inclusive('\n')
            .take(error.line() - 1)
            .map(str::len)
            .sum::<usize>();
        let offset = text.floor_char_boundary(start + error.column() - 1);
        let ch = text[offset..].chars().next()?;
        let before = text[..offset].trim_end();
        if matches!(ch, '}' | ']') && before.ends_with(',') {
            return Some(before.len() - 1..before.len());
        }
        Some(offset..offset + ch.len_utf8())
    }
}

#[cfg(test)]
mod tests {
    use super::super::properties;
    use super::*;

    #[test]
    fn typed_create_round_trips_values_allowed_by_the_canvas() {
        let json = r#"{"active":true,"age":30,"id":90,"name":"Reviewer","empty":"","note":"a\nb\rc","real":1.0,"$odd":["a\nb",true,-9223372036854775808,2.0],"none":[]}"#;
        let props = properties(1, json).unwrap();
        let rows = property_rows(&props);
        assert!(rows.iter().all(|r| !r.text.contains(['\n', '\r'])));
        let text = typed_properties(
            rows.iter()
                .map(|r| (r.name.as_str(), r.kind, r.text.as_str())),
        )
        .unwrap();
        assert_eq!(properties(1, &text).unwrap(), props);
        for bad in ["null", "[null]", "[{}]", "[9223372036854775808]"] {
            assert!(typed_properties([("x", ParamKind::Json, bad)]).is_err());
        }
        assert!(typed_properties([("x", ParamKind::Integer, "1.2")]).is_err());
        assert!(
            typed_properties([
                ("x", ParamKind::String, "a"),
                (" x ", ParamKind::Float, "1")
            ])
            .is_err()
        );
    }

    #[test]
    fn typed_create_selects_the_comma_after_multibyte_text() {
        for text in [
            "{\"id\":90,}",
            "{\n  \"name\":\"Léa🌱\",  \n}",
            "{\"list\":[1,]}",
        ] {
            let error = properties(1, text).unwrap_err();
            assert_eq!(&text[error.property_range(text).unwrap()], ",");
        }
    }

    #[test]
    fn typed_create_keys_follow_declared_requirements() {
        let doc =
            Document::parse(include_str!("../../../../../fixtures/src/ontology.yaml")).unwrap();
        let person = node_keys("Person", None, Some(&doc));
        assert!(person["id"].required && person["name"].required);
        assert_eq!(
            person["age"],
            PropertyKey {
                kind: ParamKind::Integer,
                required: false
            }
        );
        assert_eq!(person["active"].kind, ParamKind::Boolean);
        assert!(!node_keys("City", None, Some(&doc)).contains_key("id"));
        assert!(node_keys("City, Person", None, Some(&doc)).contains_key("country"));
    }
}
