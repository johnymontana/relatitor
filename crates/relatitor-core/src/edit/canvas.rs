//! Turn a graph gesture into an independent candidate stage (#70). The
//! caller validates it against the writer and checks that the original
//! revision and database still match before accepting it. Nothing here
//! mutates the displayed graph or opens a store.

mod targets;
use targets::Current;
pub use targets::{direction, endpoint, pending_properties, property_target};
mod typed_create;
pub use typed_create::{PropertyKey, node_keys, property_rows, typed_properties};

use std::collections::BTreeSet;
use std::fmt;
use std::ops::Range;

use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value as Json;

use super::{Change, ElementId, Stage, Target, TempId, fields};
use crate::graph::{GraphModel, Selection};
use crate::query;
use crate::result::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    CreateNode,
    Connect(Connection),
    Delete(Selection),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Connection {
    Existing([String; 2]),
    ToNew { from: String },
    FromNew { to: String },
}

impl Connection {
    pub fn reverse(&mut self) {
        match self {
            Self::Existing(pair) => pair.reverse(),
            Self::ToNew { from } => {
                *self = Self::FromNew {
                    to: std::mem::take(from),
                }
            }
            Self::FromNew { to } => {
                *self = Self::ToNew {
                    from: std::mem::take(to),
                }
            }
        }
    }

    fn endpoints<T, E>(
        &self,
        existing: impl Fn(&str) -> Result<T, E>,
        new: impl FnOnce() -> Result<T, E>,
    ) -> Result<[T; 2], E> {
        Ok(match self {
            Self::Existing([from, to]) => [existing(from)?, existing(to)?],
            Self::ToNew { from } => [existing(from)?, new()?],
            Self::FromNew { to } => [new()?, existing(to)?],
        })
    }
}

#[derive(Debug)]
pub struct NodeDraft {
    pub labels: String,
    pub properties: String,
}

impl NodeDraft {
    fn validate(&self, field: usize) -> Result<NewNode, FormError> {
        NewNode::new(&self.labels, properties(field, &self.properties)?)
    }
}

#[derive(Debug)]
pub struct ConnectionDraft {
    pub kind: String,
    pub properties: String,
    pub node: Option<NodeDraft>,
}

#[derive(Debug)]
pub enum Draft {
    Create(NodeDraft),
    Connect(ConnectionDraft),
    Delete,
}

pub fn graph_id(id: ElementId) -> String {
    match id {
        ElementId::Stored(n) => n.to_string(),
        ElementId::Temporary(t) => format!("pending:{}", t.get()),
    }
}

/// Only canonical graph ids. Schema ids, signs, whitespace and numeric
/// aliases must never silently refer to an existing element.
pub fn parse_id(text: &str) -> Result<ElementId, String> {
    let id = if let Some(value) = text.strip_prefix("pending:") {
        value
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .map(|n| ElementId::Temporary(TempId(n)))
    } else {
        text.parse::<i64>()
            .ok()
            .filter(|n| *n >= 0)
            .map(ElementId::Stored)
    };
    id.filter(|id| graph_id(*id) == text)
        .ok_or_else(|| "Choose a node or relationship in this result.".into())
}

fn name(text: &str, what: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_control) {
        return Err(format!("Enter a {what} without control characters."));
    }
    Ok(text.to_owned())
}

// serde_json turns an integer outside i64 and u64 into an approximate
// float. After syntax validation inspect integer tokens in the original
// text, skipping strings and leaving explicit floats and exponents alone.
fn parse_json<'de, T: Deserialize<'de>>(text: &'de str) -> Result<T, serde_json::Error> {
    let value = serde_json::from_str(text)?;
    let mut quoted = false;
    let mut escaped = false;
    let tokens = text.split(|c| {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        }
        !quoted && matches!(c, '{' | '}' | '[' | ']' | ':' | ',')
    });
    for token in tokens.map(str::trim) {
        if matches!(token.as_bytes().first(), Some(b'-' | b'0'..=b'9'))
            && !token.contains(['.', 'e', 'E'])
            && token.parse::<i64>().is_err()
        {
            return Err(de::Error::custom("Use a signed 64-bit integer."));
        }
    }
    Ok(value)
}

fn property(json: &Json) -> Result<Value, String> {
    fn scalar(json: &Json) -> Result<(), String> {
        match json {
            Json::Null => Err(
                "Use Remove in the Inspector to remove a property. Null cannot be stored.".into(),
            ),
            Json::Object(_) | Json::Array(_) => {
                Err("Use a scalar value or a flat list of scalar values.".into())
            }
            _ => Ok(()),
        }
    }
    if let Json::Array(items) = json {
        for item in items {
            scalar(item)?;
        }
    } else {
        scalar(json)?;
    }
    let value = query::from_json(json);
    if !fields::editable(&value) {
        return Err("Vector properties are read-only.".into());
    }
    Ok(value)
}

/// Property names and values checked by the canvas editors. Only the
/// object parser and the typed rows can construct this map.
#[derive(Debug, PartialEq)]
pub struct Properties(Map);

fn insert(map: &mut Map, key: String, value: Value) -> Result<(), &'static str> {
    if map.insert(key, value).is_some() {
        return Err("Give each property only once.");
    }
    Ok(())
}

struct ParsedObject(Map);

// Deserialize entries in order so duplicate property names cannot silently
// replace each other before the user sees the candidate.
impl<'de> Deserialize<'de> for ParsedObject {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = ParsedObject;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut pairs: A) -> Result<ParsedObject, A::Error> {
                let mut map = Map::new();
                while let Some((key, json)) = pairs.next_entry::<String, Json>()? {
                    let key = name(&key, "property name").map_err(de::Error::custom)?;
                    let value = property(&json).map_err(de::Error::custom)?;
                    insert(&mut map, key, value).map_err(de::Error::custom)?;
                }
                Ok(ParsedObject(map))
            }
        }
        d.deserialize_map(Object)
    }
}

/// Keep the parser's line and column and the exact properties field. A
/// relationship to a new node has two independent JSON objects.
#[derive(Debug)]
pub enum FormError {
    Properties {
        field: usize,
        message: String,
        range: Option<Range<usize>>,
    },
    Message(String),
}

impl From<String> for FormError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl fmt::Display for FormError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Properties { message, .. } => {
                write!(f, "Check Properties (JSON object). {message}")
            }
            Self::Message(message) => f.write_str(message),
        }
    }
}

/// Recheck only the edited field, without building another candidate stage.
pub fn properties(field: usize, text: &str) -> Result<Properties, FormError> {
    if text.trim().is_empty() {
        return Ok(Properties(Map::new()));
    }
    parse_json::<ParsedObject>(text)
        .map(|object| Properties(object.0))
        .map_err(|error| FormError::Properties {
            field,
            message: error.to_string(),
            range: property_range(text, &error),
        })
}

/// serde_json counts bytes from one and reports a trailing comma at
/// the closing delimiter. Select the comma so Delete fixes the input.
fn property_range(text: &str, error: &serde_json::Error) -> Option<Range<usize>> {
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

/// A creation payload independent of both the popup and the writer lease.
#[derive(Debug)]
pub struct NewNode {
    labels: Vec<String>,
    properties: Properties,
}

impl NewNode {
    pub fn new(labels: &str, properties: Properties) -> Result<Self, FormError> {
        Ok(Self {
            labels: Self::labels(labels)?,
            properties,
        })
    }

    pub fn labels(labels: &str) -> Result<Vec<String>, FormError> {
        let mut names = Vec::new();
        if !labels.trim().is_empty() {
            let mut seen = BTreeSet::new();
            for label in labels.split(',') {
                let label = name(label, "label")?;
                if !seen.insert(label.clone()) {
                    return Err(FormError::Message("Give each label only once.".into()));
                }
                names.push(label);
            }
        }
        Ok(names)
    }

    fn change(self, temporary: TempId) -> Change {
        Change::CreateNode {
            temporary,
            labels: self.labels,
            properties: self.properties.0,
        }
    }
}

/// A new node can be the gesture itself or either end of a connection.
/// Keep its allocated id with the candidate so the caller can pin it.
#[derive(Debug)]
pub struct Candidate {
    pub stage: Stage,
    pub new_node: Option<TempId>,
    pub notice: Option<String>,
}

/// Stage the validated map directly, regardless of which editor supplied it.
pub fn propose_node(stage: &Stage, node: NewNode) -> Candidate {
    let mut candidate = stage.clone();
    let temporary = candidate.temporary_id();
    let change = node.change(temporary);
    let notice = Some(change.description());
    candidate.push(change);
    Candidate {
        stage: candidate,
        new_node: Some(temporary),
        notice,
    }
}

/// Return a new candidate, preserving the caller's stage, identifiers and
/// undo history on any error. A new end node and its edge are one undo step.
pub fn propose(
    stage: &Stage,
    graph: &GraphModel,
    gesture: &Gesture,
    draft: &Draft,
) -> Result<Candidate, FormError> {
    match (gesture, draft) {
        (Gesture::CreateNode, Draft::Create(node)) => Ok(propose_node(stage, node.validate(1)?)),
        (Gesture::Delete(selection), Draft::Delete) => {
            let changes = Current::new(stage, graph).deletion(stage, selection)?;
            let mut candidate = stage.clone();
            candidate.push_group(changes);
            Ok(Candidate {
                stage: candidate,
                new_node: None,
                notice: None,
            })
        }
        (Gesture::Connect(connection), Draft::Connect(edge)) => {
            let kind = name(&edge.kind, "relationship type")?;
            let properties = properties(1, &edge.properties)?;
            let current = Current::new(stage, graph);
            let mut candidate = stage.clone();
            let mut changes = Vec::new();
            let mut new_node = None;
            let [start, end] = connection.endpoints(
                |id| {
                    current
                        .node(id)
                        .map(|(id, _)| id)
                        .map_err(FormError::Message)
                },
                || {
                    let draft = edge
                        .node
                        .as_ref()
                        .ok_or_else(|| FormError::Message("Check the new endpoint.".into()))?;
                    let node = draft.validate(3)?;
                    let id = candidate.temporary_id();
                    changes.push(node.change(id));
                    new_node = Some(id);
                    Ok(ElementId::Temporary(id))
                },
            )?;
            if edge.node.is_some() != new_node.is_some() {
                return Err(FormError::Message(
                    "Check the endpoints and their fields.".into(),
                ));
            }
            let change = Change::CreateRelationship {
                temporary: candidate.temporary_id(),
                start,
                end,
                kind,
                properties: properties.0,
            };
            let notice = Some(change.description());
            changes.push(change);
            candidate.push_group(changes);
            Ok(Candidate {
                stage: candidate,
                new_node,
                notice,
            })
        }
        _ => Err(FormError::Message(
            "The fields changed. Open the form again.".into(),
        )),
    }
}

#[cfg(test)]
mod tests;
