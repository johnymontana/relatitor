//! Portable catalog observations and scoped inspector reads (#760).
//! A refresh runs eight independent statements. Group labels and directed
//! edges in the engine, never one round-trip per name or one row per entity.

use super::source::{Element, Kind, Source, decode_rows};
use crate::catalog::{EntityKind, IndexKind, PropertyEntry, reads};
use crate::inspect::statements;
use crate::result::{ResultSet, Value};
use crate::session::Params;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const LABELS: &str = "MATCH (n) UNWIND labels(n) AS label \
    RETURN label AS name, count(*) AS count ORDER BY name LIMIT 201";
const TYPES: &str = "MATCH ()-[r]->() RETURN type(r) AS name, count(r) AS count \
    ORDER BY name LIMIT 201";
const GROUP_LIMIT: usize = 200;
const HOP_LIMIT: i64 = 50;

/// Keep the center alongside the returned edges so the graph also has
/// both endpoints when the center is outside the Overview sample.
const NEIGHBORS: &str = "MATCH (n)-[r]-(m) WHERE id(n) = $id \
    WITH DISTINCT n, r, m RETURN n, r, m ORDER BY id(r) LIMIT $limit";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Field {
    Nodes,
    Relationships,
    Labels,
    Types,
    NodeProperties,
    RelationshipProperties,
    Indexes,
    Constraints,
}

pub const SUMMARY: [(Field, &str); 8] = [
    (Field::Nodes, super::NODE_COUNT),
    (Field::Relationships, super::EDGE_COUNT),
    (Field::Labels, LABELS),
    (Field::Types, TYPES),
    (Field::NodeProperties, reads::NODE_PROPERTIES),
    (
        Field::RelationshipProperties,
        reads::RELATIONSHIP_PROPERTIES,
    ),
    (Field::Indexes, reads::INDEXES),
    (Field::Constraints, reads::CONSTRAINTS),
];

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Group {
    name: String,
    count: u64,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Property {
    owner: String,
    key: String,
    types: Vec<String>,
    mandatory: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Definition {
    name: String,
    kind: String,
    entity: EntityKind,
    owners: Vec<String>,
    properties: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Fact {
    Count(u64),
    Groups(Vec<Group>),
    Properties(Vec<Property>),
    Definitions(Vec<Definition>),
}

fn properties(owners: BTreeMap<String, Vec<PropertyEntry>>) -> Fact {
    let mut properties = Vec::new();
    for (owner, entries) in owners {
        for entry in entries {
            properties.push(Property {
                owner: owner.clone(),
                key: entry.name,
                types: entry.types,
                mandatory: entry.mandatory,
            });
        }
    }
    Fact::Properties(properties)
}

fn groups(rows: &ResultSet) -> Result<Fact, String> {
    let name = rows.column_index("name").ok_or("Missing group name")?;
    let count = rows.column_index("count").ok_or("Missing group count")?;
    let mut groups = Vec::new();
    for row in rows.rows.iter().take(GROUP_LIMIT) {
        let (Value::String(name), Value::Integer(n)) = (&row[name], &row[count]) else {
            return Err("Invalid catalog group".into());
        };
        groups.push(Group {
            name: name.clone(),
            count: u64::try_from(*n).map_err(|_| "Negative group count")?,
        });
    }
    Ok(Fact::Groups(groups))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Coverage {
    Exact,
    Sampled,
    Unsupported,
    Stale,
}

fn reduce(field: Field, wire: &str) -> Result<(Fact, Coverage), String> {
    let rows = decode_rows(wire)?;
    let mut partial = rows.truncated;
    let error = |e: crate::session::SessionError| e.to_string();
    let value = match field {
        Field::Nodes | Field::Relationships => {
            if rows.total_rows != 1
                || rows.columns.len() != 1
                || rows.column_index("count").is_none()
            {
                return Err("Expected one store total".into());
            }
            Fact::Count(reads::count(&rows, "Store total").map_err(error)?)
        }
        Field::Labels | Field::Types => {
            partial |= rows.rows.len() > GROUP_LIMIT;
            groups(&rows)?
        }
        Field::NodeProperties => properties(reads::node_properties(&rows).map_err(error)?),
        Field::RelationshipProperties => {
            properties(reads::relationship_properties(&rows).map_err(error)?)
        }
        Field::Indexes => Fact::Definitions(
            reads::indexes(&rows)
                .map_err(error)?
                .into_iter()
                .filter(|entry| entry.kind != IndexKind::Lookup)
                .map(|entry| Definition {
                    name: entry.name,
                    kind: entry.kind.to_string(),
                    entity: entry.entity,
                    owners: entry.labels_or_types,
                    properties: entry.properties,
                })
                .collect(),
        ),
        Field::Constraints => Fact::Definitions(
            reads::constraints(&rows)
                .map_err(error)?
                .into_iter()
                .map(|entry| Definition {
                    name: entry.name,
                    kind: entry.kind.to_string(),
                    entity: entry.entity,
                    owners: vec![entry.label_or_type],
                    properties: entry.properties,
                })
                .collect(),
        ),
    };
    Ok((
        value,
        if partial {
            Coverage::Sampled
        } else {
            Coverage::Exact
        },
    ))
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub observed_at: u64,
    pub coverage: Coverage,
    pub value: Option<Fact>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Catalog {
    source: Source,
    #[serde(flatten)]
    facts: BTreeMap<Field, Observation>,
}

impl Catalog {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            facts: BTreeMap::new(),
        }
    }

    /// Failed metadata reads leave successful siblings intact. Keep the
    /// original timestamp on any prior value to avoid presenting it as fresh.
    pub fn observe(
        &mut self,
        source: Source,
        field: Field,
        observed_at: u64,
        rows: Result<&str, String>,
    ) -> bool {
        if source != self.source {
            return false;
        }
        let observation = match rows.and_then(|wire| reduce(field, wire)) {
            Ok((value, coverage)) => Observation {
                observed_at,
                coverage,
                value: Some(value),
                error: None,
            },
            Err(error) => {
                if let Some(old) = self.facts.get_mut(&field)
                    && old.value.is_some()
                {
                    old.coverage = Coverage::Stale;
                    old.error = Some(error);
                    return true;
                }
                Observation {
                    observed_at,
                    coverage: Coverage::Unsupported,
                    value: None,
                    error: Some(error),
                }
            }
        };
        self.facts.insert(field, observation);
        true
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Lookup {
    Sample,
    Inspect(Element),
    Neighbors(Element),
}

#[derive(Serialize)]
pub struct Read {
    pub statement: &'static str,
    /// Preserve the integer parameter over JSON transports.
    pub parameters: String,
    pub coverage: Coverage,
}

pub fn lookup(source: Source, request: Lookup) -> Result<Read, String> {
    let mut params = Params::new();
    let mut coverage = Coverage::Sampled;
    let statement = match request {
        Lookup::Sample => super::SAMPLE,
        Lookup::Inspect(element) | Lookup::Neighbors(element) => {
            if element.source != source {
                return Err("This element belongs to another source".into());
            }
            params.insert("id".into(), Value::Integer(element.id));
            if matches!(request, Lookup::Neighbors(_)) {
                if element.kind != Kind::Node {
                    return Err("Choose a node to read neighbors".into());
                }
                params.insert("limit".into(), Value::Integer(HOP_LIMIT));
                NEIGHBORS
            } else {
                coverage = Coverage::Exact;
                match element.kind {
                    Kind::Node => statements::NODE_BY_ID,
                    Kind::Relationship => statements::RELATIONSHIP_BY_ID,
                }
            }
        }
    };
    Ok(Read {
        statement,
        parameters: serde_json::to_string(&params).map_err(|e| e.to_string())?,
        coverage,
    })
}

#[cfg(test)]
mod tests;

pub mod schema;
