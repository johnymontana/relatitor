//! Loading a catalog through an open session.
//!
//! The statements and the columns read from them are what Relate 1.6.0
//! returns; `tests/catalog.rs` pins them, so an engine upgrade that changes
//! one fails a test (ADR-0045). No engine message text is read here.

use std::collections::BTreeMap;
use std::time::Duration;

pub(super) use super::reads::*;
use super::{
    Catalog, CatalogSource, ConstraintEntry, ConstraintKind, Count, EntityKind, IndexEntry,
    IndexKind, LabelEntry, PropertyEntry, RelationshipTypeEntry,
};
use crate::cypher::quote_name;
use crate::engine::EngineSession;
use crate::result::ResultSet;
use crate::session::{
    CancelToken, DEFAULT_TIMEOUT, Params, Pending, Rejection, RunOptions, Session, SessionError,
};

/// The timeout of each catalog statement when the caller's options have none:
/// the same as [`DEFAULT_TIMEOUT`]. The timeout is always on (ADR-0048).
pub const CATALOG_TIMEOUT: Duration = DEFAULT_TIMEOUT;

pub(super) const LABELS: &str = "CALL db.labels()";
pub(super) const RELATIONSHIP_TYPES: &str = "CALL db.relationshipTypes()";
pub(super) const ALL_NODES: &str = NODE_COUNT;
pub(super) const ALL_RELATIONSHIPS: &str = EDGE_COUNT;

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
