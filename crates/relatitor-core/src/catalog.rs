//! The schema catalog: what a database holds (issue #133).
//!
//! Labels and relationship types with their counts and properties, indexes
//! and constraints, and the totals. Overview, the schema graph, completion,
//! label colours and the sidebar read it rather than each writing queries.
//!
//! There are two ways to get one:
//!
//! - [`Catalog::cold`] reads what the store says about itself without
//!   opening it and without a lock (ADR-0037). A Parquet store's manifest
//!   gives the totals, the indexes and the constraints; it names no labels.
//!   A JSON or Markdown codec store gives nothing until it is opened, so its
//!   counts are [`Count::Unknown`].
//! - [`Catalog::load`] asks an open session, in one job on the session's
//!   thread, so other statements wait and the result is consistent. It runs
//!   these statements in the data namespace, in turn, as Relate 1.6.0 offers
//!   them under safe mode (`tests/catalog.rs` pins them):
//!   `CALL db.labels()`, `CALL db.relationshipTypes()`,
//!   `CALL db.schema.nodeTypeProperties()`, `CALL db.schema.relTypeProperties()`,
//!   `SHOW INDEXES`, `SHOW CONSTRAINTS`, the two totals, and then one
//!   `count` per label and per relationship type. `db.stats.retrieve('GRAPH
//!   COUNTS')` exists but carries no counts in Relate 1.6.0, so it is not
//!   used.
//!
//! Label and type names go into the count statements quoted by
//! [`crate::cypher::quote_name`]; they cannot be parameters. Every list in a
//! catalog is sorted by name, so the same store gives the same catalog.
//!
//! Relate keeps a token lookup index for labels and one for relationship
//! types in every store. `SHOW INDEXES` lists them and the manifest does not;
//! the catalog leaves them out, as `relate info` does, so a cold and an open
//! catalog of the same store list the same indexes.

mod cold;
mod findings;
mod headline;
mod load;
mod model;
mod profile;
pub(crate) mod reads;
mod scan;
mod schema_graph;
mod state;

#[cfg(test)]
mod overview_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod tests;

pub(crate) use findings::declared_dimensions;
pub use findings::{
    EVIDENCE_ROWS, Evidence, Finding, FindingKind, FindingLimits, UNINDEXED_LABEL_NODES,
    VECTOR_INDEX_OPTIONS, VECTOR_SAMPLE, VectorDimensions, catalog_findings,
    catalog_findings_with_vectors, count_statement, vector_dimensions, vector_mismatch_statement,
    vector_sample_statement,
};
pub use headline::{Headline, format_size, headline, indexes_by_kind, size_on_disk};
pub use load::CATALOG_TIMEOUT;
pub(crate) use load::{ComparedCatalog, load_for_comparison};
pub use model::{
    CatalogSource, ColdCatalog, ConstraintEntry, ConstraintKind, Count, EntityKind, IndexEntry,
    IndexKind, LabelEntry, PropertyEntry, RelationshipTypeEntry,
};
pub use profile::{
    DISTINCT_CAP, Mark, Owner, PROFILE_SAMPLE, PROFILE_VECTOR_SAMPLE, Profile, PropertyRow,
    TEXT_SAMPLE, VectorProfile, base_type, base_types, filter_rows, marks_with, owners, profile,
    profile_details, profile_statements, property_rows, range_text, reads_as_date, share_text,
    vector_profile,
};
pub(crate) use reads::{NODE_PROPERTIES, node_properties};
pub use scan::{FINDINGS_BUDGET, FINDINGS_SAMPLE, FindingGroup, FindingsReport, scan_findings};
#[cfg(test)]
pub(crate) use schema_graph::OBSERVED;
pub(crate) use schema_graph::observed_patterns;
pub use schema_graph::{
    SCHEMA_VISUALIZATION, SchemaPattern, load_observed_patterns, load_schema_patterns,
    schema_patterns,
};
pub use state::CatalogState;

pub(crate) use load::{SchemaProperties, read_constraints, read_indexes, read_properties};
pub(crate) use model::split_manifest_property;
pub(crate) use profile::head as sample_head;

use crate::engine::Engine;
use crate::session::{Location, Pending, RunOptions, Session, SessionError};

/// What a database holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub source: CatalogSource,
    /// Every node.
    pub nodes: Count,
    /// Every relationship.
    pub relationships: Count,
    /// Sorted by name. Empty in a cold catalog: no cold read names labels.
    pub labels: Vec<LabelEntry>,
    /// Sorted by name. Empty in a cold catalog.
    pub relationship_types: Vec<RelationshipTypeEntry>,
    /// Sorted by name, without the built-in lookup indexes.
    pub indexes: Vec<IndexEntry>,
    /// Sorted by name.
    pub constraints: Vec<ConstraintEntry>,
}

impl Catalog {
    /// Everything, from an open session, in one job on the session's thread.
    /// Returns at once.
    ///
    /// `options` are the caller's guardrails, with two changes: no row limit,
    /// because a catalog must not be cut short, and a timeout of
    /// [`CATALOG_TIMEOUT`] for each statement when `options` has none
    /// (ADR-0048). Safe mode is kept as given: a read-only session asked for
    /// another setting opens its store again, which would refresh a snapshot.
    ///
    /// Cancelling the [`Pending`] stops the load at the next statement, or
    /// inside the running one; the result is then
    /// [`SessionError::Cancelled`]. A failed or cancelled load gives no
    /// catalog at all, never part of one.
    pub fn load(session: &Session, options: RunOptions) -> Pending<Catalog> {
        load::load_with(session, options, |_| {})
    }

    /// What the cold read knows, without opening the store and without a lock
    /// (ADR-0037). A Parquet store gives the totals, indexes and constraints.
    /// Any other store, and a store in memory, gives [`Count::Unknown`] totals
    /// and empty lists. Labels and relationship types are always empty.
    pub fn cold(engine: &dyn Engine, location: &Location) -> Result<Catalog, SessionError> {
        Ok(cold::from_cold(engine.describe_catalog(location)?))
    }

    /// The label named `name`, if the catalog has it.
    pub fn label(&self, name: &str) -> Option<&LabelEntry> {
        self.labels
            .binary_search_by(|entry| entry.name.as_str().cmp(name))
            .ok()
            .map(|at| &self.labels[at])
    }

    /// The relationship type named `name`, if the catalog has it.
    pub fn relationship_type(&self, name: &str) -> Option<&RelationshipTypeEntry> {
        self.relationship_types
            .binary_search_by(|entry| entry.name.as_str().cmp(name))
            .ok()
            .map(|at| &self.relationship_types[at])
    }
}

impl From<ColdCatalog> for Catalog {
    fn from(facts: ColdCatalog) -> Self {
        cold::from_cold(Some(facts))
    }
}
