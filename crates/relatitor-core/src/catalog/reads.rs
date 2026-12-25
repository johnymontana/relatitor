//! Schema statements and typed decoders shared by native and browser catalogs.
//! The caller supplies results from its own session.

use super::{ConstraintEntry, ConstraintKind, EntityKind, IndexEntry, IndexKind, PropertyEntry};
use crate::result::{ResultSet, Value};
use crate::session::SessionError;
use std::collections::{BTreeMap, BTreeSet};

pub const NODE_COUNT: &str = "MATCH (n) RETURN count(n) AS count";
pub const EDGE_COUNT: &str = "MATCH ()-[r]->() RETURN count(r) AS count";
pub(crate) const NODE_PROPERTIES: &str = "CALL db.schema.nodeTypeProperties()";
pub(crate) const RELATIONSHIP_PROPERTIES: &str = "CALL db.schema.relTypeProperties()";
pub(crate) const INDEXES: &str = "SHOW INDEXES";
pub(crate) const CONSTRAINTS: &str = "SHOW CONSTRAINTS";

/// The index of `name` among the result's columns.
pub(super) fn column(
    result: &ResultSet,
    statement: &str,
    name: &str,
) -> Result<usize, SessionError> {
    result
        .column_index(name)
        .ok_or_else(|| SessionError::Engine {
            message: format!("`{statement}` returned no `{name}` column"),
        })
}

pub(super) fn text(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}

/// The strings in a list cell. A null cell is an empty list.
fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::List(items) => items.iter().filter_map(text).map(str::to_owned).collect(),
        Value::String(text) => vec![text.clone()],
        _ => Vec::new(),
    }
}

pub(super) fn cell(row: &[Value], at: usize) -> &Value {
    row.get(at).unwrap_or(&Value::Null)
}

/// The strings in one column, nulls left out.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn names(
    result: &ResultSet,
    statement: &str,
    name: &str,
) -> Result<Vec<String>, SessionError> {
    let at = column(result, statement, name)?;
    Ok(result
        .rows
        .iter()
        .filter_map(|row| text(cell(row, at)).map(str::to_owned))
        .collect())
}

/// The one integer a count statement returns.
pub(crate) fn count(result: &ResultSet, statement: &str) -> Result<u64, SessionError> {
    match result.rows.first().and_then(|row| row.first()) {
        Some(Value::Integer(n)) if *n >= 0 => Ok(*n as u64),
        other => Err(SessionError::Engine {
            message: format!("`{statement}` returned {other:?}, not a count"),
        }),
    }
}

/// One property as it builds up across the label combinations it is seen in.
#[derive(Default)]
struct Seen {
    types: BTreeSet<String>,
    /// The label combinations (`nodeType`) that have the property.
    combinations: BTreeSet<String>,
    /// Mandatory in every combination so far; `None` once one did not say.
    mandatory: Option<bool>,
    unknown: bool,
}

impl Seen {
    fn add(&mut self, combination: &str, types: Vec<String>, mandatory: Option<bool>) {
        self.types.extend(types);
        self.combinations.insert(combination.to_owned());
        match mandatory {
            Some(m) => self.mandatory = Some(self.mandatory.unwrap_or(true) && m),
            None => self.unknown = true,
        }
    }

    fn entry(self, name: String, combinations_of_owner: usize) -> PropertyEntry {
        let mandatory = if self.unknown {
            None
        } else {
            self.mandatory
                .map(|m| m && self.combinations.len() == combinations_of_owner)
        };
        PropertyEntry {
            name,
            types: self.types.into_iter().collect(),
            mandatory,
        }
    }
}

fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Boolean(b) => Some(*b),
        _ => None,
    }
}

/// Properties by label, from `db.schema.nodeTypeProperties()`. Its rows are
/// by label combination (`:A:B`); a property is listed under each label of
/// each combination it is seen in. It is mandatory for a label when it is
/// mandatory in every combination that has the label.
pub(crate) fn node_properties(
    result: &ResultSet,
) -> Result<BTreeMap<String, Vec<PropertyEntry>>, SessionError> {
    let s = NODE_PROPERTIES;
    let node_type = column(result, s, "nodeType")?;
    let node_labels = column(result, s, "nodeLabels")?;
    let property_name = column(result, s, "propertyName")?;
    let property_types = column(result, s, "propertyTypes")?;
    let mandatory = column(result, s, "mandatory")?;

    let mut combinations: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut seen: BTreeMap<String, BTreeMap<String, Seen>> = BTreeMap::new();
    for row in &result.rows {
        let combination = text(cell(row, node_type)).unwrap_or_default();
        let labels = texts(cell(row, node_labels));
        for label in &labels {
            combinations
                .entry(label.clone())
                .or_default()
                .insert(combination.to_owned());
            let properties = seen.entry(label.clone()).or_default();
            if let Some(name) = text(cell(row, property_name)) {
                properties.entry(name.to_owned()).or_default().add(
                    combination,
                    texts(cell(row, property_types)),
                    boolean(cell(row, mandatory)),
                );
            }
        }
    }
    Ok(seen
        .into_iter()
        .map(|(label, properties)| {
            let owner = combinations.get(&label).map_or(0, BTreeSet::len);
            let entries = properties
                .into_iter()
                .map(|(name, seen)| seen.entry(name, owner))
                .collect();
            (label, entries)
        })
        .collect())
}

/// The type name in a `relType` cell: Relate writes `[:KNOWS]`, with the name
/// unquoted.
pub(super) fn relationship_type_name(rel_type: &str) -> &str {
    rel_type
        .strip_prefix("[:")
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(rel_type)
}

/// Properties by relationship type, from `db.schema.relTypeProperties()`.
pub(crate) fn relationship_properties(
    result: &ResultSet,
) -> Result<BTreeMap<String, Vec<PropertyEntry>>, SessionError> {
    let s = RELATIONSHIP_PROPERTIES;
    let rel_type = column(result, s, "relType")?;
    let property_name = column(result, s, "propertyName")?;
    let property_types = column(result, s, "propertyTypes")?;
    let mandatory = column(result, s, "mandatory")?;

    let mut seen: BTreeMap<String, BTreeMap<String, Seen>> = BTreeMap::new();
    for row in &result.rows {
        let Some(cell_text) = text(cell(row, rel_type)) else {
            continue;
        };
        let combination = relationship_type_name(cell_text);
        let properties = seen.entry(combination.to_owned()).or_default();
        if let Some(name) = text(cell(row, property_name)) {
            properties.entry(name.to_owned()).or_default().add(
                combination,
                texts(cell(row, property_types)),
                boolean(cell(row, mandatory)),
            );
        }
    }
    Ok(seen
        .into_iter()
        .map(|(name, properties)| {
            let entries = properties
                .into_iter()
                .map(|(property, seen)| seen.entry(property, 1))
                .collect();
            (name, entries)
        })
        .collect())
}

/// Indexes from `SHOW INDEXES`, the lookup indexes included.
pub(crate) fn indexes(result: &ResultSet) -> Result<Vec<IndexEntry>, SessionError> {
    let s = INDEXES;
    let name = column(result, s, "name")?;
    let kind = column(result, s, "type")?;
    let entity = column(result, s, "entityType")?;
    let labels = column(result, s, "labelsOrTypes")?;
    let properties = column(result, s, "properties")?;
    Ok(result
        .rows
        .iter()
        .filter_map(|row| {
            Some(IndexEntry {
                name: text(cell(row, name))?.to_owned(),
                kind: IndexKind::parse(text(cell(row, kind)).unwrap_or_default()),
                entity: EntityKind::from_show(text(cell(row, entity)).unwrap_or_default()),
                labels_or_types: texts(cell(row, labels)),
                properties: texts(cell(row, properties)),
            })
        })
        .collect())
}

/// Constraints from `SHOW CONSTRAINTS`.
pub(crate) fn constraints(result: &ResultSet) -> Result<Vec<ConstraintEntry>, SessionError> {
    let s = CONSTRAINTS;
    let name = column(result, s, "name")?;
    let kind = column(result, s, "type")?;
    let entity = column(result, s, "entityType")?;
    let labels = column(result, s, "labelsOrTypes")?;
    let properties = column(result, s, "properties")?;
    Ok(result
        .rows
        .iter()
        .filter_map(|row| {
            Some(ConstraintEntry {
                name: text(cell(row, name))?.to_owned(),
                kind: ConstraintKind::parse(text(cell(row, kind)).unwrap_or_default()),
                entity: EntityKind::from_show(text(cell(row, entity)).unwrap_or_default()),
                label_or_type: texts(cell(row, labels))
                    .into_iter()
                    .next()
                    .unwrap_or_default(),
                properties: texts(cell(row, properties)),
            })
        })
        .collect())
}
