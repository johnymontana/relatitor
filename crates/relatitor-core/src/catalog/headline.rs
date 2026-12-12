//! The Overview's headline numbers (issue #18), from a catalog and the store.

use std::path::Path;

use super::{Catalog, CatalogSource, Count, IndexEntry, IndexKind};
use crate::session::{Location, SnapshotFormat, Store, StoreForm};

/// The numbers at the top of the Overview: counts, size on disk, the store's
/// form and its snapshot format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Headline {
    pub nodes: Count,
    pub relationships: Count,
    /// Unknown until the catalog loads through the session: no cold read
    /// names labels.
    pub labels: Count,
    /// Unknown until the catalog loads through the session.
    pub relationship_types: Count,
    /// Unknown for a cold catalog that has no counts either: a JSON or
    /// Markdown codec store, whose cold read gives nothing (ADR-0037).
    pub indexes: Count,
    /// Unknown in the same case as [`Headline::indexes`].
    pub constraints: Count,
    /// Bytes on disk. `None` for a store in memory, or when the files could
    /// not be read.
    pub size_on_disk: Option<u64>,
    pub form: StoreForm,
    pub snapshot_format: Option<SnapshotFormat>,
}

/// The headline of `store` from `catalog`. `size_on_disk` comes from
/// [`size_on_disk`], read off the UI thread.
pub fn headline(store: &Store, catalog: &Catalog, size_on_disk: Option<u64>) -> Headline {
    let cold = catalog.source == CatalogSource::Cold;
    let listed = |n: usize| {
        if cold {
            Count::Unknown
        } else {
            Count::Known(n as u64)
        }
    };
    // A cold read with counts is a Parquet manifest, which also lists the
    // indexes and constraints; one without counts lists nothing at all.
    let cataloged = |n: usize| {
        if cold && catalog.nodes == Count::Unknown {
            Count::Unknown
        } else {
            Count::Known(n as u64)
        }
    };
    Headline {
        nodes: catalog.nodes,
        relationships: catalog.relationships,
        labels: listed(catalog.labels.len()),
        relationship_types: listed(catalog.relationship_types.len()),
        indexes: cataloged(catalog.indexes.len()),
        constraints: cataloged(catalog.constraints.len()),
        size_on_disk,
        form: store.form,
        snapshot_format: store.snapshot_format.clone(),
    }
}

/// How many bytes the store at `location` takes on disk: a file's length, or
/// the sum of the file lengths in a folder and its subfolders. Symbolic links
/// are not followed. It reads file metadata only and never opens the store.
/// `None` for a store in memory, or when the path cannot be read.
pub fn size_on_disk(location: &Location) -> Option<u64> {
    let path = location.as_path()?;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.is_dir() {
        folder_size(path)
    } else {
        Some(meta.len())
    }
}

fn folder_size(folder: &Path) -> Option<u64> {
    let mut total = 0u64;
    for entry in std::fs::read_dir(folder).ok()? {
        let entry = entry.ok()?;
        let meta = entry.metadata().ok()?;
        if meta.is_dir() {
            total = total.saturating_add(folder_size(&entry.path())?);
        } else if meta.is_file() {
            total = total.saturating_add(meta.len());
        }
    }
    Some(total)
}

/// Where an index kind sits in the Overview's catalog: range, point, vector,
/// fulltext, then the others by name.
fn kind_rank(kind: &IndexKind) -> (u8, String) {
    match kind {
        IndexKind::Range => (0, String::new()),
        IndexKind::Point => (1, String::new()),
        IndexKind::Vector => (2, String::new()),
        IndexKind::Fulltext => (3, String::new()),
        other => (4, other.to_string()),
    }
}

/// The catalog's indexes grouped by kind, in the order range, point, vector,
/// fulltext, then the other kinds by name. Kinds with no index are left out;
/// within a group the indexes keep the catalog's order, by name.
pub fn indexes_by_kind(catalog: &Catalog) -> Vec<(IndexKind, Vec<&IndexEntry>)> {
    let mut groups: Vec<(IndexKind, Vec<&IndexEntry>)> = Vec::new();
    for index in &catalog.indexes {
        match groups.iter_mut().find(|(kind, _)| *kind == index.kind) {
            Some((_, entries)) => entries.push(index),
            None => groups.push((index.kind.clone(), vec![index])),
        }
    }
    groups.sort_by_key(|(kind, _)| kind_rank(kind));
    groups
}

/// A size in bytes as the Overview shows it: `812 B`, `48.2 KB`, `3.1 GB`.
/// Units are powers of 1,000, as file managers on macOS show them.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.;
    let mut unit = 0;
    while value >= 999.95 && unit + 1 < UNITS.len() {
        value /= 1000.;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}
