//! The catalog the cold read gives, without opening a store (ADR-0037).

use super::{Catalog, CatalogSource, ColdCatalog, Count, IndexKind};

/// A catalog from what an engine's cold read returned. `None`, a store with
/// no counts it can read cold, gives unknown totals and empty lists.
pub(super) fn from_cold(cold: Option<ColdCatalog>) -> Catalog {
    match cold {
        Some(cold) => {
            let mut indexes = cold.indexes;
            indexes.retain(|index| index.kind != IndexKind::Lookup);
            indexes.sort_by(|a, b| a.name.cmp(&b.name));
            let mut constraints = cold.constraints;
            constraints.sort_by(|a, b| a.name.cmp(&b.name));
            Catalog {
                source: CatalogSource::Cold,
                nodes: Count::Known(cold.nodes),
                relationships: Count::Known(cold.relationships),
                labels: Vec::new(),
                relationship_types: Vec::new(),
                indexes,
                constraints,
            }
        }
        None => Catalog {
            source: CatalogSource::Cold,
            nodes: Count::Unknown,
            relationships: Count::Unknown,
            labels: Vec::new(),
            relationship_types: Vec::new(),
            indexes: Vec::new(),
            constraints: Vec::new(),
        },
    }
}
