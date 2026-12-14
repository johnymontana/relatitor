//! Overview checks share one session job, deadline, and per-label sample (#98).
//! A skipped check is never interpreted as a clean result.
mod values;

use std::time::{Duration, Instant};

use super::findings::{declared_dimensions, pattern, sizes};
use super::{
    Catalog, Count, EntityKind, Evidence, Finding, FindingKind, FindingLimits, IndexEntry,
    IndexKind, VECTOR_INDEX_OPTIONS, VECTOR_SAMPLE, VectorDimensions,
    catalog_findings_with_vectors, vector_sample_statement,
};
use crate::cypher::quote_name;
use crate::engine::EngineSession;
use crate::result::{ResultSet, Value};
use crate::session::{CancelToken, Params, Pending, RunOptions, Session, SessionError};

/// Total wall-clock allowance after the job reaches the front of the queue.
pub const FINDINGS_BUDGET: Duration = Duration::from_secs(2);
/// One bounded sample per node label, shared by all value checks.
pub const FINDINGS_SAMPLE: i64 = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FindingGroup {
    Duplicates,
    Data,
    Health,
    Structure,
}

impl FindingKind {
    /// Stable even when the wording or UI order changes.
    pub fn rule(self) -> (&'static str, FindingGroup) {
        use FindingGroup::*;
        match self {
            Self::IndexOnEmptyLabel => ("empty_index_label", Health),
            Self::ConstraintOnEmptyLabel => ("empty_constraint_label", Health),
            Self::VectorDimensionMismatch => ("vector_dimension", Health),
            Self::UnindexedLargeLabel => ("no_index", Health),
            Self::IndexWithoutValues => ("unused_index", Health),
            Self::DuplicateName => ("duplicate_name", Duplicates),
            Self::NameVariant => ("name_variant", Duplicates),
            Self::OriginPoint => ("zero_location", Data),
            Self::DistantPoint => ("distant_location", Data),
            Self::OutlyingDate => ("outlier_date", Data),
            Self::TextDate => ("text_date", Data),
            Self::MissingProperty => ("missing_property", Data),
            Self::SingletonLabel => ("one_node", Structure),
            Self::SingletonType => ("one_relationship", Structure),
            Self::Isolated => ("isolated", Structure),
            Self::ZeroVector => ("zero_vector", Structure),
            Self::SparseVector => ("sparse_vector", Structure),
            Self::IdenticalVectors => ("identical_vectors", Structure),
        }
    }
}

impl Finding {
    /// Length-prefix each name so punctuation in a label cannot collide
    /// with punctuation in a property. No sample data enters preferences.
    pub fn dismissal_id(&self) -> String {
        let entity = match self.entity {
            EntityKind::Node => "node",
            EntityKind::Relationship => "relationship",
        };
        format!(
            "{}:{entity}:{}:{}{}",
            self.kind.rule().0,
            self.label.len(),
            self.label,
            self.subject
        )
    }

    /// Up to three example node ids. Catalog findings instead name the
    /// exact index, constraint, label or type in their text.
    pub fn examples(&self) -> impl Iterator<Item = i64> + '_ {
        let ids = match self.evidence.params.get("ids") {
            Some(Value::List(ids)) => ids.as_slice(),
            _ => &[],
        };
        ids.iter()
            .filter_map(|v| match v {
                Value::Integer(id) => Some(*id),
                _ => None,
            })
            .take(3)
    }
}

#[derive(Default, Debug, Clone)]
pub struct FindingsReport {
    pub findings: Vec<Finding>,
    pub skipped: Vec<String>,
}

/// Run in the data namespace under the session's safe mode. Every statement
/// gets the smaller of its normal timeout and the time left for all checks.
pub fn scan_findings(
    session: &Session,
    catalog: &Catalog,
    options: RunOptions,
    budget: Duration,
) -> Pending<FindingsReport> {
    let catalog = catalog.clone();
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let mut scan = Scan {
            engine,
            cancel,
            options,
            started: Instant::now(),
            budget,
            report: FindingsReport::default(),
        };
        scan.run(&catalog)?;
        Ok(scan.report)
    })
}

struct Scan<'a> {
    engine: &'a mut dyn EngineSession,
    cancel: &'a CancelToken,
    options: RunOptions,
    started: Instant,
    budget: Duration,
    report: FindingsReport,
}

impl Scan<'_> {
    fn remaining(&self) -> Duration {
        self.budget.saturating_sub(self.started.elapsed())
    }

    fn check(&self) -> Result<(), SessionError> {
        if self.cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        if self.remaining().is_zero() {
            return Err(SessionError::TimedOut { limit: self.budget });
        }
        Ok(())
    }

    fn read(&mut self, statement: &str, params: &Params) -> Result<ResultSet, SessionError> {
        self.check()?;
        let mut options = self.options;
        let remaining = self.remaining();
        if remaining.is_zero() {
            return Err(SessionError::TimedOut { limit: self.budget });
        }
        options.timeout = Some(options.timeout.unwrap_or(remaining).min(remaining));
        let result = self.engine.run(statement, params, &options, self.cancel)?;
        self.check()?;
        Ok(result)
    }

    fn record<T>(
        &mut self,
        name: String,
        result: Result<T, SessionError>,
    ) -> Result<Option<T>, SessionError> {
        let reason = match result {
            Ok(value) => return Ok(Some(value)),
            Err(SessionError::Cancelled) => return Err(SessionError::Cancelled),
            Err(SessionError::TimedOut { .. }) => "time limit",
            Err(_) => "read failed",
        };
        self.report.skipped.push(format!("{name} ({reason})"));
        Ok(None)
    }

    fn run(&mut self, catalog: &Catalog) -> Result<(), SessionError> {
        let mut vectors = Vec::new();
        if catalog
            .indexes
            .iter()
            .any(|index| index.kind == IndexKind::Vector)
        {
            let result = self
                .read(VECTOR_INDEX_OPTIONS, &Params::new())
                .and_then(|rows| declared_dimensions(&rows));
            if let Some(declared) = self.record("Vector dimensions".into(), result)? {
                let declared: std::collections::HashMap<_, _> = declared.into_iter().collect();
                for index in catalog
                    .indexes
                    .iter()
                    .filter(|i| i.kind == IndexKind::Vector)
                {
                    let Some(size) = declared.get(&index.name) else {
                        self.report
                            .skipped
                            .push(format!("{} (dimension unavailable)", index.name));
                        continue;
                    };
                    let result = self.dimensions(index, *size);
                    if let Some(sample) =
                        self.record(format!("Dimensions of {}", index.name), result)?
                    {
                        vectors.push(sample);
                    }
                }
            }
        }
        self.report.findings =
            catalog_findings_with_vectors(catalog, &FindingLimits::default(), &vectors);
        for index in &catalog.indexes {
            for label in &index.labels_or_types {
                if !index.properties.is_empty()
                    && super::findings::count_of(catalog, index.entity, label) != Count::Known(0)
                {
                    let result = self.check_index(index, label);
                    self.record(format!("Index {} on {label}", index.name), result)?;
                }
            }
        }

        for rel in &catalog.relationship_types {
            if rel.count == Count::Known(1) {
                self.singleton(
                    EntityKind::Relationship,
                    &rel.name,
                    FindingKind::SingletonType,
                );
            }
        }
        for (at, label) in catalog.labels.iter().enumerate() {
            if self.remaining().is_zero() {
                if self.cancel.is_cancelled() {
                    return Err(SessionError::Cancelled);
                }
                let rest = &catalog.labels[at..];
                let mut names = rest
                    .iter()
                    .take(10)
                    .map(|item| item.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                if rest.len() > 10 {
                    names.push_str(&format!(" and {} more labels", rest.len() - 10));
                }
                self.report.skipped.push(format!(
                    "Singletons, values and connections on {names} (time limit)"
                ));
                break;
            }
            if label.count == Count::Known(1) {
                self.singleton(EntityKind::Node, &label.name, FindingKind::SingletonLabel);
            }
            if label.count == Count::Known(0) {
                continue;
            }
            let result = self.sample(&label.name);
            if let Some(items) =
                self.record(format!("Values and connections on {}", label.name), result)?
            {
                self.report.findings.extend(items);
            }
        }
        Ok(())
    }

    fn singleton(&mut self, entity: EntityKind, name: &str, kind: FindingKind) {
        self.report.findings.push(Finding {
            kind,
            subject: name.into(),
            label: name.into(),
            entity,
            count: Some(1),
            evidence: Evidence {
                statement: format!("MATCH {} RETURN x LIMIT 1", pattern(entity, name)),
                params: Params::new(),
            },
        });
    }

    fn check_index(&mut self, index: &IndexEntry, label: &str) -> Result<(), SessionError> {
        self.check()?;
        // Prove absence with a timed existence check. An empty sample alone
        // cannot establish that an index has no matching data.
        let join = if index.kind == IndexKind::Fulltext {
            " OR "
        } else {
            " AND "
        };
        let predicate = index
            .properties
            .iter()
            .map(|property| {
                let field = format!("x.{}", quote_name(property));
                match index.kind {
                    IndexKind::Point => format!("{field} IS :: POINT NOT NULL"),
                    IndexKind::Vector => format!(
                        "({field} IS :: VECTOR NOT NULL OR {field} IS :: LIST<FLOAT> NOT NULL)"
                    ),
                    IndexKind::Fulltext | IndexKind::Text => {
                        format!("{field} IS :: STRING NOT NULL")
                    }
                    _ => format!("{field} IS NOT NULL"),
                }
            })
            .collect::<Vec<_>>()
            .join(join);
        let statement = format!(
            "MATCH {} WHERE {predicate} RETURN id(x) AS id LIMIT 1",
            pattern(index.entity, label)
        );
        if self.read(&statement, &Params::new())?.rows.is_empty() {
            self.report.findings.push(Finding {
                kind: FindingKind::IndexWithoutValues,
                subject: index.name.clone(),
                label: label.into(),
                entity: index.entity,
                count: Some(0),
                evidence: Evidence {
                    statement,
                    params: Params::new(),
                },
            });
        }
        Ok(())
    }

    fn dimensions(
        &mut self,
        index: &IndexEntry,
        declared: u32,
    ) -> Result<VectorDimensions, SessionError> {
        self.check()?;
        let (Some(label), Some(property)) =
            (index.labels_or_types.first(), index.properties.first())
        else {
            return Err(SessionError::Engine {
                message: "Incomplete vector index".into(),
            });
        };
        let statement = vector_sample_statement(index.entity, label, property);
        let params = Params::from([("sample".to_owned(), Value::Integer(VECTOR_SAMPLE))]);
        let sample = self.read(&statement, &params)?;
        Ok(VectorDimensions {
            index: index.name.clone(),
            entity: index.entity,
            label: label.clone(),
            property: property.clone(),
            declared,
            found: sizes(&sample, &statement)?,
        })
    }

    fn sample(&mut self, label: &str) -> Result<Vec<Finding>, SessionError> {
        self.check()?;
        let statement = format!(
            "MATCH (x:{}) WITH x LIMIT $sample RETURN x, EXISTS {{ MATCH (x)--() }} AS connected, \
             COLLECT {{ MATCH (x)-->(p) RETURN id(p) LIMIT 3 }} AS parents LIMIT $sample",
            quote_name(label)
        );
        let params = Params::from([("sample".into(), Value::Integer(FINDINGS_SAMPLE))]);
        let sample = self.read(&statement, &params)?;
        values::check(label, &sample, || self.check())
    }
}
