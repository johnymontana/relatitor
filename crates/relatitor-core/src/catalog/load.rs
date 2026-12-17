//! Loading a catalog through an open session.
//!
//! The statements and the columns read from them are what Relate 1.6.0
//! returns; `tests/catalog.rs` pins them, so an engine upgrade that changes
//! one fails a test (ADR-0045). No engine message text is read here.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use super::{
    Catalog, CatalogSource, ConstraintEntry, ConstraintKind, Count, EntityKind, IndexEntry,
    IndexKind, LabelEntry, PropertyEntry, RelationshipTypeEntry,
};
use crate::cypher::quote_name;
use crate::engine::EngineSession;
use crate::result::{ResultSet, Value};
use crate::session::{
    CancelToken, DEFAULT_TIMEOUT, Params, Pending, Rejection, RunOptions, Session, SessionError,
};

/// The timeout of each catalog statement when the caller's options have none:
/// the same as [`DEFAULT_TIMEOUT`]. The timeout is always on (ADR-0048).
pub const CATALOG_TIMEOUT: Duration = DEFAULT_TIMEOUT;

pub(super) const LABELS: &str = "CALL db.labels()";
pub(super) const RELATIONSHIP_TYPES: &str = "CALL db.relationshipTypes()";
pub(crate) const NODE_PROPERTIES: &str = "CALL db.schema.nodeTypeProperties()";
pub(super) const RELATIONSHIP_PROPERTIES: &str = "CALL db.schema.relTypeProperties()";
pub(super) const INDEXES: &str = "SHOW INDEXES";
pub(super) const CONSTRAINTS: &str = "SHOW CONSTRAINTS";
pub(super) const ALL_NODES: &str = "MATCH (n) RETURN count(n) AS count";
pub(super) const ALL_RELATIONSHIPS: &str = "MATCH ()-[r]->() RETURN count(r) AS count";

/// The statement that counts the nodes with one label.
pub(super) fn label_count(label: &str) -> String {
    format!("MATCH (n:{}) RETURN count(n) AS count", quote_name(label))
}

/// The statement that counts the relationships of one type.
pub(super) fn type_count(relationship_type: &str) -> String {
    format!(
        "MATCH ()-[r:{}]->() RETURN count(r) AS count",
        quote_name(relationship_type)
    )
}

/// [`Catalog::load`], calling `on_step` with the number of each statement
/// (from 0) after it returns. Tests use it to cancel part way.
pub(crate) fn load_with(
    session: &Session,
    options: RunOptions,
    on_step: impl Fn(usize) + Send + 'static,
) -> Pending<Catalog> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let mut runner = Runner {
            engine,
            options: &options,
            cancel,
            on_step: &on_step,
            step: 0,
        };
        load_on(&mut runner, None)
    })
}

/// Unlike a property inferred from data, a declared constraint type exists
/// even when the store is empty. Compare retains it from the same result.
pub(crate) type ComparedCatalog = (Catalog, BTreeMap<String, String>);

pub(crate) fn load_for_comparison(session: &Session) -> Pending<ComparedCatalog> {
    session.submit(|engine, cancel| {
        let mut runner = Runner {
            engine,
            options: &RunOptions::background(),
            cancel,
            on_step: &|_| {},
            step: 0,
        };
        let mut types = BTreeMap::new();
        let catalog = load_on(&mut runner, Some(&mut types))?;
        Ok((catalog, types))
    })
}

/// Runs statements one at a time, and stops before the next one once the
/// load is cancelled.
struct Runner<'a, F> {
    engine: &'a mut dyn EngineSession,
    options: &'a RunOptions,
    cancel: &'a CancelToken,
    on_step: &'a F,
    step: usize,
}

impl<F: Fn(usize)> Runner<'_, F> {
    fn run(&mut self, statement: &str) -> Result<ResultSet, SessionError> {
        if self.cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let result = self
            .engine
            .run(statement, &Params::new(), self.options, self.cancel);
        (self.on_step)(self.step);
        self.step += 1;
        result
    }

    /// A count, or [`Count::Unknown`] when safe mode refuses the statement.
    /// Relate 1.6.0 accepts every count the catalog runs; this keeps a
    /// stricter engine from failing the whole catalog over one number.
    fn count(&mut self, statement: &str) -> Result<Count, SessionError> {
        match self.run(statement) {
            Ok(result) => Ok(Count::Known(count(&result, statement)?)),
            Err(SessionError::Rejected {
                reason: Rejection::SafeMode,
                ..
            }) => Ok(Count::Unknown),
            Err(err) => Err(err),
        }
    }
}

/// The property definitions used by the catalog and Ask. Owners without
/// properties still have an entry. Reading these needs no count queries.
#[derive(Default)]
pub(crate) struct SchemaProperties {
    pub nodes: BTreeMap<String, Vec<PropertyEntry>>,
    pub relationships: BTreeMap<String, Vec<PropertyEntry>>,
    /// Declared source and target labels, including types with no instances.
    /// An empty end is unconstrained. These stay local to schema reads.
    pub endpoints: BTreeMap<String, (String, String)>,
}

pub(crate) fn read_properties(
    mut run: impl FnMut(&str) -> Result<ResultSet, SessionError>,
) -> Result<SchemaProperties, SessionError> {
    let labels = names(&run(LABELS)?, LABELS, "label")?;
    let types = names(
        &run(RELATIONSHIP_TYPES)?,
        RELATIONSHIP_TYPES,
        "relationshipType",
    )?;
    let mut nodes = node_properties(&run(NODE_PROPERTIES)?)?;
    let mut relationships = relationship_properties(&run(RELATIONSHIP_PROPERTIES)?)?;
    for label in labels {
        nodes.entry(label).or_default();
    }
    for name in types {
        relationships.entry(name).or_default();
    }
    Ok(SchemaProperties {
        nodes,
        relationships,
        ..Default::default()
    })
}

/// Ontology drafts also need the declared type of a constrained property
/// when no matching node or relationship has a value yet.
pub(crate) fn read_constraints(
    run: impl FnOnce(&str) -> Result<ResultSet, SessionError>,
    definitions: &mut SchemaProperties,
) -> Result<Vec<ConstraintEntry>, SessionError> {
    let rows = run(CONSTRAINTS)?;
    let entries = constraints(&rows)?;
    let name = column(&rows, CONSTRAINTS, "name")?;
    let declared = column(&rows, CONSTRAINTS, "propertyType")?;
    let enforced = rows.column_index("enforcedLabel");
    let details: BTreeMap<_, _> = rows
        .rows
        .iter()
        .filter_map(|row| {
            let key = text(cell(row, name))?;
            let required_type = text(cell(row, declared));
            let label = enforced.and_then(|i| text(cell(row, i)));
            Some((key, (required_type, label)))
        })
        .collect();
    for constraint in &entries {
        let Some(&(kind, label)) = details.get(constraint.name.as_str()) else {
            continue;
        };
        if let ConstraintKind::Other(rule) = &constraint.kind
            && constraint.entity == EntityKind::Relationship
            && let Some(label) = label
        {
            let source = match rule.as_str() {
                "RELATIONSHIP_SOURCE_LABEL" | "RELATIONSHIP_SOURCE_LABEL_EXISTENCE" => true,
                "RELATIONSHIP_TARGET_LABEL" | "RELATIONSHIP_TARGET_LABEL_EXISTENCE" => false,
                _ => continue,
            };
            let ends = definitions
                .endpoints
                .entry(constraint.label_or_type.clone())
                .or_default();
            if source {
                ends.0 = label.to_owned();
            } else {
                ends.1 = label.to_owned();
            }
        }
        let Some(kind) = kind else { continue };
        let properties = match constraint.entity {
            EntityKind::Node => &mut definitions.nodes,
            EntityKind::Relationship => &mut definitions.relationships,
        }
        .entry(constraint.label_or_type.clone())
        .or_default();
        for key in &constraint.properties {
            let types = vec![kind.to_owned()];
            if let Some(property) = properties.iter_mut().find(|p| &p.name == key) {
                property.types = types;
            } else {
                properties.push(PropertyEntry {
                    name: key.clone(),
                    types,
                    mandatory: None,
                });
            }
        }
    }
    Ok(entries)
}

pub(crate) fn read_indexes(
    run: impl FnOnce(&str) -> Result<ResultSet, SessionError>,
) -> Result<Vec<IndexEntry>, SessionError> {
    let mut entries = indexes(&run(INDEXES)?)?;
    entries.retain(|index| index.kind != IndexKind::Lookup);
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

/// Every statement in turn. The catalog is built only after the last one, so
/// an error or a cancel leaves none.
fn load_on<F: Fn(usize)>(
    runner: &mut Runner<'_, F>,
    types: Option<&mut BTreeMap<String, String>>,
) -> Result<Catalog, SessionError> {
    let SchemaProperties {
        nodes: node_properties,
        relationships: relationship_properties,
        ..
    } = read_properties(|statement| runner.run(statement))?;
    let indexes = read_indexes(|statement| runner.run(statement))?;
    let rows = runner.run(CONSTRAINTS)?;
    let constraints = constraints(&rows)?;
    if let Some(types) = types {
        let name = column(&rows, CONSTRAINTS, "name")?;
        let kind = column(&rows, CONSTRAINTS, "propertyType")?;
        for row in &rows.rows {
            if let (Some(name), Some(kind)) = (text(cell(row, name)), text(cell(row, kind))) {
                types.insert(name.to_owned(), kind.to_owned());
            }
        }
    }
    let nodes = runner.count(ALL_NODES)?;
    let relationships = runner.count(ALL_RELATIONSHIPS)?;

    let mut labels = Vec::with_capacity(node_properties.len());
    for label in node_properties.keys() {
        labels.push((label.clone(), runner.count(&label_count(label))?));
    }
    let mut relationship_types = Vec::with_capacity(relationship_properties.len());
    for name in relationship_properties.keys() {
        relationship_types.push((name.clone(), runner.count(&type_count(name))?));
    }
    if runner.cancel.is_cancelled() {
        return Err(SessionError::Cancelled);
    }

    Ok(build(Parts {
        nodes,
        relationships,
        labels,
        relationship_types,
        node_properties,
        relationship_properties,
        indexes,
        constraints,
    }))
}

/// Everything a loaded catalog is made from.
pub(super) struct Parts {
    pub nodes: Count,
    pub relationships: Count,
    pub labels: Vec<(String, Count)>,
    pub relationship_types: Vec<(String, Count)>,
    pub node_properties: BTreeMap<String, Vec<PropertyEntry>>,
    pub relationship_properties: BTreeMap<String, Vec<PropertyEntry>>,
    pub indexes: Vec<IndexEntry>,
    pub constraints: Vec<ConstraintEntry>,
}

pub(super) fn build(mut parts: Parts) -> Catalog {
    let mut labels: Vec<LabelEntry> = parts
        .labels
        .into_iter()
        .map(|(name, count)| LabelEntry {
            properties: parts.node_properties.remove(&name).unwrap_or_default(),
            name,
            count,
        })
        .collect();
    labels.sort_by(|a, b| a.name.cmp(&b.name));
    let mut relationship_types: Vec<RelationshipTypeEntry> = parts
        .relationship_types
        .into_iter()
        .map(|(name, count)| RelationshipTypeEntry {
            properties: parts
                .relationship_properties
                .remove(&name)
                .unwrap_or_default(),
            name,
            count,
        })
        .collect();
    relationship_types.sort_by(|a, b| a.name.cmp(&b.name));
    let mut constraints = parts.constraints;
    constraints.sort_by(|a, b| a.name.cmp(&b.name));
    Catalog {
        source: CatalogSource::Open,
        nodes: parts.nodes,
        relationships: parts.relationships,
        labels,
        relationship_types,
        indexes: parts.indexes,
        constraints,
    }
}

/// The index of `name` among the result's columns.
fn column(result: &ResultSet, statement: &str, name: &str) -> Result<usize, SessionError> {
    result
        .column_index(name)
        .ok_or_else(|| SessionError::Engine {
            message: format!("`{statement}` returned no `{name}` column"),
        })
}

fn text(value: &Value) -> Option<&str> {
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

fn cell(row: &[Value], at: usize) -> &Value {
    row.get(at).unwrap_or(&Value::Null)
}

/// The strings in one column, nulls left out.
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
pub(super) fn count(result: &ResultSet, statement: &str) -> Result<u64, SessionError> {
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
pub(super) fn relationship_properties(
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
pub(super) fn indexes(result: &ResultSet) -> Result<Vec<IndexEntry>, SessionError> {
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
pub(super) fn constraints(result: &ResultSet) -> Result<Vec<ConstraintEntry>, SessionError> {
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
