//! Catalog-level findings for the Overview (issue #18, ADR-0041).
//!
//! The catalog checks also form the first part of the bounded value scan
//! in `scan`.
//!
//! - An index on a label (or relationship type) that has no data.
//! - A constraint on a label (or relationship type) that has no data.
//! - A label with at least [`FindingLimits::unindexed_label_nodes`] nodes and
//!   no index at all.
//! - A vector index whose declared dimension does not match the vectors
//!   stored under it. Relate 1.6.0 gives the declared dimension only in the
//!   `options` column of `SHOW INDEXES YIELD *`, not in the columns the
//!   catalog reads, so [`vector_dimensions`] reads it, and a sample of the
//!   stored vectors' sizes, in one job on the session's thread.
//!
//! A finding is a pointer, not a fix (ADR-0041): each carries an
//! [`Evidence`] statement that shows what was found, for the Query tab. Names
//! go into it quoted by [`quote_name`]; values go in as parameters. Every
//! evidence statement is a `count` or has a `LIMIT`, so it passes safe mode.

use super::{Catalog, CatalogSource, Count, EntityKind, IndexKind};
use crate::cypher::quote_name;
use crate::result::{ResultSet, Value};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};

/// What kind of thing a finding found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FindingKind {
    /// An index on a label or relationship type with no data.
    IndexOnEmptyLabel,
    /// A constraint on a label or relationship type with no data.
    ConstraintOnEmptyLabel,
    /// A vector index whose dimension does not match some stored vectors.
    VectorDimensionMismatch,
    /// A large label with no index at all.
    UnindexedLargeLabel,
    IndexWithoutValues,
    DuplicateName,
    NameVariant,
    OriginPoint,
    DistantPoint,
    OutlyingDate,
    TextDate,
    MissingProperty,
    SingletonLabel,
    SingletonType,
    Isolated,
    ZeroVector,
    SparseVector,
    IdenticalVectors,
}

/// A statement that shows a finding's evidence, with its parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    pub statement: String,
    pub params: Params,
}

impl Evidence {
    fn new(statement: String) -> Self {
        Self {
            statement,
            params: Params::new(),
        }
    }
}

/// One finding.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub kind: FindingKind,
    /// The index, constraint, label, type, or affected property names.
    pub subject: String,
    /// The label or relationship type concerned.
    pub label: String,
    /// Whether [`Finding::label`] is a node label or a relationship type.
    pub entity: EntityKind,
    /// How many: the nodes of an unindexed label, the stored vectors of
    /// another dimension in the sample, or zero for an empty label.
    pub count: Option<u64>,
    pub evidence: Evidence,
}

/// The node count at or above which a label with no index is a finding.
/// The owner confirmed 10,000 on 2026-12-12 (issue #156).
pub const UNINDEXED_LABEL_NODES: u64 = 10_000;

/// How many stored values [`vector_dimensions`] looks at per vector index.
pub const VECTOR_SAMPLE: i64 = 1_000;

/// How many rows an evidence statement that lists data returns.
pub const EVIDENCE_ROWS: i64 = 25;

/// The thresholds the findings use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindingLimits {
    /// A label with at least this many nodes and no index is a finding.
    pub unindexed_label_nodes: u64,
}

impl Default for FindingLimits {
    fn default() -> Self {
        Self {
            unindexed_label_nodes: UNINDEXED_LABEL_NODES,
        }
    }
}

/// The declared dimension of a vector index and the sizes of a sample of the
/// vectors stored under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorDimensions {
    /// The index name.
    pub index: String,
    pub entity: EntityKind,
    pub label: String,
    pub property: String,
    /// The dimension the index declares.
    pub declared: u32,
    /// Each size found in the sample, with how many sampled values have it,
    /// by size.
    pub found: Vec<(u32, u64)>,
}

impl VectorDimensions {
    /// How many sampled values have a size other than the declared one.
    pub fn mismatched(&self) -> u64 {
        self.found
            .iter()
            .filter(|(size, _)| *size != self.declared)
            .map(|(_, n)| n)
            .sum()
    }
}

/// The statement that counts the nodes with `label`, or the relationships of
/// type `label`.
pub fn count_statement(entity: EntityKind, label: &str) -> String {
    match entity {
        EntityKind::Node => format!("MATCH (n:{}) RETURN count(n) AS nodes", quote_name(label)),
        EntityKind::Relationship => format!(
            "MATCH ()-[r:{}]->() RETURN count(r) AS relationships",
            quote_name(label)
        ),
    }
}

/// The pattern that binds `x` to the nodes with `label` or the relationships
/// of type `label`.
pub(super) fn pattern(entity: EntityKind, label: &str) -> String {
    match entity {
        EntityKind::Node => format!("(x:{})", quote_name(label)),
        EntityKind::Relationship => format!("()-[x:{}]->()", quote_name(label)),
    }
}

/// `x.property` holds a vector or a list of floats.
fn is_vector(property: &str) -> String {
    let p = quote_name(property);
    format!("(x.{p} IS :: VECTOR OR x.{p} IS :: LIST<FLOAT>)")
}

/// The statement that samples the sizes of the vectors stored under a vector
/// index: `$sample` values at most, grouped by size.
pub fn vector_sample_statement(entity: EntityKind, label: &str, property: &str) -> String {
    format!(
        "MATCH {} WHERE {} WITH x LIMIT $sample \
         RETURN size(x.{}) AS dimensions, count(x) AS count ORDER BY dimensions",
        pattern(entity, label),
        is_vector(property),
        quote_name(property)
    )
}

/// The statement that lists stored vectors whose size is not `$dimensions`.
pub fn vector_mismatch_statement(entity: EntityKind, label: &str, property: &str) -> String {
    format!(
        "MATCH {} WHERE {} AND size(x.{}) <> $dimensions \
         RETURN x LIMIT {EVIDENCE_ROWS}",
        pattern(entity, label),
        is_vector(property),
        quote_name(property)
    )
}

/// The statement that reads every vector index's options, where Relate 1.6.0
/// gives the declared dimension.
pub const VECTOR_INDEX_OPTIONS: &str =
    "SHOW INDEXES YIELD name, type, options WHERE type = 'VECTOR' RETURN name, options";

/// The entries of `entity` named `label` in the catalog: its count, or
/// `Known(0)` when the catalog does not list it, since a loaded catalog lists
/// every label and type that has data.
pub(super) fn count_of(catalog: &Catalog, entity: EntityKind, label: &str) -> Count {
    let count = match entity {
        EntityKind::Node => catalog.label(label).map(|entry| entry.count),
        EntityKind::Relationship => catalog.relationship_type(label).map(|entry| entry.count),
    };
    count.unwrap_or(Count::Known(0))
}

fn empty_label_finding(
    kind: FindingKind,
    subject: &str,
    entity: EntityKind,
    label: &str,
) -> Finding {
    Finding {
        kind,
        subject: subject.to_owned(),
        label: label.to_owned(),
        entity,
        count: Some(0),
        evidence: Evidence::new(count_statement(entity, label)),
    }
}

/// The catalog-level findings of `catalog`, sorted by kind and then subject.
/// Pure: it reads only the catalog. A cold catalog names no labels, so it
/// gives no findings. The vector check needs the data: see
/// [`catalog_findings_with_vectors`].
pub fn catalog_findings(catalog: &Catalog, limits: &FindingLimits) -> Vec<Finding> {
    catalog_findings_with_vectors(catalog, limits, &[])
}

/// [`catalog_findings`], plus a finding for each vector index in `vectors`
/// with stored vectors of another size than it declares.
pub fn catalog_findings_with_vectors(
    catalog: &Catalog,
    limits: &FindingLimits,
    vectors: &[VectorDimensions],
) -> Vec<Finding> {
    if catalog.source == CatalogSource::Cold {
        return Vec::new();
    }
    let mut findings = Vec::new();
    let mut indexed_labels = std::collections::HashSet::new();
    for index in &catalog.indexes {
        for label in &index.labels_or_types {
            if index.entity == EntityKind::Node {
                indexed_labels.insert(label.as_str());
            }
            if count_of(catalog, index.entity, label) == Count::Known(0) {
                findings.push(empty_label_finding(
                    FindingKind::IndexOnEmptyLabel,
                    &index.name,
                    index.entity,
                    label,
                ));
            }
        }
    }
    for constraint in &catalog.constraints {
        let label = &constraint.label_or_type;
        if !label.is_empty() && count_of(catalog, constraint.entity, label) == Count::Known(0) {
            findings.push(empty_label_finding(
                FindingKind::ConstraintOnEmptyLabel,
                &constraint.name,
                constraint.entity,
                label,
            ));
        }
    }
    for label in &catalog.labels {
        let Count::Known(nodes) = label.count else {
            continue;
        };
        if nodes >= limits.unindexed_label_nodes && !indexed_labels.contains(label.name.as_str()) {
            findings.push(Finding {
                kind: FindingKind::UnindexedLargeLabel,
                subject: label.name.clone(),
                label: label.name.clone(),
                entity: EntityKind::Node,
                count: Some(nodes),
                evidence: Evidence::new(count_statement(EntityKind::Node, &label.name)),
            });
        }
    }
    for vector in vectors {
        let mismatched = vector.mismatched();
        if mismatched == 0 {
            continue;
        }
        findings.push(Finding {
            kind: FindingKind::VectorDimensionMismatch,
            subject: vector.index.clone(),
            label: vector.label.clone(),
            entity: vector.entity,
            count: Some(mismatched),
            evidence: Evidence {
                statement: vector_mismatch_statement(
                    vector.entity,
                    &vector.label,
                    &vector.property,
                ),
                params: Params::from([(
                    "dimensions".to_owned(),
                    Value::Integer(i64::from(vector.declared)),
                )]),
            },
        });
    }
    findings.sort_by(|a, b| (a.kind, &a.subject, &a.label).cmp(&(b.kind, &b.subject, &b.label)));
    findings
}

/// Reads each vector index's declared dimension and a sample of the sizes
/// stored under it, in one job on the session's thread. Returns at once.
///
/// `options` are the caller's guardrails, changed as for
/// [`Catalog::load`](super::Catalog::load): the caller's safe mode, no row
/// limit, a timeout always. A catalog with no vector index gives an empty
/// list without running anything but the job.
pub fn vector_dimensions(
    session: &Session,
    catalog: &Catalog,
    options: RunOptions,
) -> Pending<Vec<VectorDimensions>> {
    let options = options.as_background();
    let indexes: Vec<(String, EntityKind, String, String)> = catalog
        .indexes
        .iter()
        .filter(|index| index.kind == IndexKind::Vector)
        .filter_map(|index| {
            Some((
                index.name.clone(),
                index.entity,
                index.labels_or_types.first()?.clone(),
                index.properties.first()?.clone(),
            ))
        })
        .collect();
    session.submit(move |engine, cancel| {
        if indexes.is_empty() {
            return Ok(Vec::new());
        }
        let declared = engine.run(VECTOR_INDEX_OPTIONS, &Params::new(), &options, cancel)?;
        let declared = declared_dimensions(&declared)?;
        let mut out = Vec::new();
        for (index, entity, label, property) in indexes {
            if cancel.is_cancelled() {
                return Err(SessionError::Cancelled);
            }
            let Some(dimensions) = declared
                .iter()
                .find(|(name, _)| *name == index)
                .map(|(_, d)| *d)
            else {
                continue;
            };
            let statement = vector_sample_statement(entity, &label, &property);
            let params = Params::from([("sample".to_owned(), Value::Integer(VECTOR_SAMPLE))]);
            let sample = engine.run(&statement, &params, &options, cancel)?;
            out.push(VectorDimensions {
                index,
                entity,
                label,
                property,
                declared: dimensions,
                found: sizes(&sample, &statement)?,
            });
        }
        Ok(out)
    })
}

fn integer(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Integer(n)) => Some(*n),
        _ => None,
    }
}

/// The declared dimension of each vector index, from
/// [`VECTOR_INDEX_OPTIONS`]: `options.indexConfig["vector.dimensions"]`. An
/// index whose options do not say is left out.
pub(crate) fn declared_dimensions(result: &ResultSet) -> Result<Vec<(String, u32)>, SessionError> {
    let missing = |column: &str| SessionError::Engine {
        message: format!("`{VECTOR_INDEX_OPTIONS}` returned no `{column}` column"),
    };
    let name = result.column_index("name").ok_or_else(|| missing("name"))?;
    let options = result
        .column_index("options")
        .ok_or_else(|| missing("options"))?;
    Ok(result
        .rows
        .iter()
        .filter_map(|row| {
            let Some(Value::String(name)) = row.get(name) else {
                return None;
            };
            let Some(Value::Map(options)) = row.get(options) else {
                return None;
            };
            let Some(Value::Map(config)) = options.get("indexConfig") else {
                return None;
            };
            let dimensions = integer(config.get("vector.dimensions"))?;
            Some((name.clone(), u32::try_from(dimensions).ok()?))
        })
        .collect())
}

/// The `(dimensions, count)` rows of a vector sample statement.
pub(super) fn sizes(result: &ResultSet, statement: &str) -> Result<Vec<(u32, u64)>, SessionError> {
    let column = |name: &str| {
        result
            .column_index(name)
            .ok_or_else(|| SessionError::Engine {
                message: format!("`{statement}` returned no `{name}` column"),
            })
    };
    let (dimensions, count) = (column("dimensions")?, column("count")?);
    Ok(result
        .rows
        .iter()
        .filter_map(|row| {
            let size = u32::try_from(integer(row.get(dimensions))?).ok()?;
            let n = u64::try_from(integer(row.get(count))?).ok()?;
            Some((size, n))
        })
        .collect())
}
