//! Typed entry and Advanced JSON are two views of the same canvas object.
//! Hints never supply values, coerce a draft or restrict the allowed names.

use std::collections::BTreeMap;
use std::ops::Range;

use super::{FormError, Json, Properties, name, parse_json, property};
use crate::catalog::{Catalog, EntityKind, base_types};
use crate::ontology::{Document, Neo4jType, required_keys};
use crate::query::{ParamKind, ParamRow, param_row, parse_param, to_json};
use crate::result::{Map, Value};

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

fn ontology_kind(ty: Neo4jType) -> ParamKind {
    use Neo4jType::*;
    match ty {
        Integer | Integer8 | Integer16 | Integer32 => ParamKind::Integer,
        Float | Float32 => ParamKind::Float,
        Boolean => ParamKind::Boolean,
        ListAny | ListBoolean | ListDate | ListDuration | ListFloat32 | ListFloat
        | ListInteger8 | ListInteger16 | ListInteger32 | ListInteger | ListLocalDatetime
        | ListLocalTime | ListPoint | ListString | ListZonedDatetime | ListZonedTime => {
            ParamKind::Json
        }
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
                    && rule.kind.requires_properties()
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
                keys.entry(key.clone()).or_default().kind = ontology_kind(field.r#type);
            }
            for key in required_keys(&node.properties, &node.constraints) {
                keys.entry(key.clone()).or_default().required = true;
            }
        }
    }
    keys
}

/// Only values already accepted by the canvas parser reach this conversion.
pub fn property_rows(properties: &Properties) -> Vec<ParamRow> {
    properties
        .0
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
) -> Result<Properties, String> {
    let mut properties = Properties(Map::new());
    for (key, kind, text) in rows {
        let key = name(key, "property name")?;
        let value = match kind {
            ParamKind::Json => {
                let json = parse_json::<Json>(text).map_err(|e| format!("{key} · {e}"))?;
                property(&json).map_err(|e| format!("{key} · {e}"))?
            }
            ParamKind::String | ParamKind::Integer | ParamKind::Float | ParamKind::Boolean => {
                parse_param(kind, text).map_err(|e| format!("{key} {e}"))?
            }
            _ => return Err(format!("Choose a JSON value for {key}.")),
        };
        properties.insert(key, value)?;
    }
    Ok(properties)
}

impl Properties {
    /// Only the switch to Advanced JSON needs a textual representation.
    pub fn into_json(self) -> String {
        let object = to_json(&Value::Map(self.0)).expect("validated canvas properties are JSON");
        serde_json::to_string_pretty(&object).expect("a JSON object always serializes")
    }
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
    use super::super::{Gesture, GraphModel, NewNode, Stage, properties, propose, propose_node};
    use super::*;

    #[test]
    fn typed_create_round_trips_values_allowed_by_the_canvas() {
        let json = r#"{"active":true,"age":30,"id":90,"name":"Reviewer","empty":"","note":"a\nb\rc","real":1.0,"$odd":["a\nb",true,-9223372036854775808,2.0],"none":[]}"#;
        let props = properties(1, json).unwrap();
        let rows = property_rows(&props);
        assert!(rows.iter().all(|r| !r.text.contains(['\n', '\r'])));
        let typed = typed_properties(
            rows.iter()
                .map(|r| (r.name.as_str(), r.kind, r.text.as_str())),
        )
        .unwrap();
        assert_eq!(typed, props);
        assert_eq!(properties(1, &props.into_json()).unwrap(), typed);
        let stage = Stage::new();
        let direct = propose_node(&stage, NewNode::new("Item", typed).unwrap());
        let mut from_page = propose(
            &stage,
            &GraphModel::new(),
            &Gesture::CreateNode,
            &["Item".into(), json.into()],
        )
        .unwrap();
        assert_eq!(direct.stage.compile(), from_page.stage.compile());
        assert_eq!(direct.new_node, direct.stage.compile()[0].creates);
        assert_eq!(direct.new_node, from_page.new_node);
        assert!(from_page.stage.undo() && from_page.stage.is_empty() && stage.is_empty());
        for bad in [
            "null",
            "[null]",
            "[{}]",
            "[[1]]",
            "[9223372036854775808]",
            "-9223372036854775809",
            "18446744073709551616",
            "[1.0,2.0,3.0,4.0,5.0,6.0,7.0,8.0]",
        ] {
            assert!(properties(1, &format!(r#"{{"x":{bad}}}"#)).is_err());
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
        let mut model = doc.model().clone();
        let fields = &mut model.nodes["person"].properties;
        fields["age"].r#type = Neo4jType::Integer8;
        fields["active"].r#type = Neo4jType::ListBoolean;
        fields["name"].r#type = Neo4jType::Float32;
        let doc = Document::from_model(&model).unwrap();
        let person = node_keys("Person", None, Some(&doc));
        assert_eq!(person["age"].kind, ParamKind::Integer);
        assert_eq!(person["active"].kind, ParamKind::Json);
        assert_eq!(person["name"].kind, ParamKind::Float);
        assert!(!node_keys("City", None, Some(&doc)).contains_key("id"));
        assert!(node_keys("City, Person", None, Some(&doc)).contains_key("country"));
    }
}
