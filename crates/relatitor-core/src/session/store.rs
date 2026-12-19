//! Where a store is and what it is, read without opening it.

use std::fmt;
use std::path::{Path, PathBuf};

/// Where a store lives.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Location {
    /// A directory store, a Markdown vault, or a `.rl` file.
    Path(PathBuf),
    /// A store that lives only in memory and is gone when its session closes.
    Memory,
}

impl Location {
    /// A store on disk.
    pub fn path(path: impl Into<PathBuf>) -> Self {
        Self::Path(path.into())
    }

    /// The path on disk, or `None` for a store in memory.
    pub fn as_path(&self) -> Option<&Path> {
        match self {
            Self::Path(path) => Some(path),
            Self::Memory => None,
        }
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(path) => write!(f, "{}", path.display()),
            Self::Memory => f.write_str(":memory:"),
        }
    }
}

/// Whether the engine reads `path` as a single-file bundle: its last part
/// ends in `.rl`, or the legacy `.cl`, in any case, trailing separators
/// aside. The engine's own rule (`relate_storage::is_bundle_path`), which a
/// test compares with this one.
pub fn is_bundle_path(path: &Path) -> bool {
    let raw = path.as_os_str().to_string_lossy();
    let trimmed = raw.trim_end_matches(['/', '\\']);
    Path::new(trimmed)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("rl") || e.eq_ignore_ascii_case("cl"))
}

/// The physical shape of a store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoreForm {
    /// A directory with a snapshot and a write-ahead log.
    Directory,
    /// A single `.rl` file. It cannot be read while a writer holds it.
    Bundle,
    /// A store in memory.
    Memory,
    /// A folder of Markdown notes the engine reads as a graph.
    MarkdownVault,
    /// Served through HTTP. No local files are opened.
    Remote,
}

/// How a store's snapshot is encoded on disk.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SnapshotFormat {
    Parquet,
    Json,
    Markdown,
    /// A codec this build does not name, such as an experimental one.
    Other(String),
}

impl fmt::Display for SnapshotFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parquet => f.write_str("Parquet"),
            Self::Json => f.write_str("JSON"),
            Self::Markdown => f.write_str("Markdown"),
            Self::Other(name) => f.write_str(name),
        }
    }
}

/// A store as the engine describes it without opening it, the way
/// `relate info` does: no lock is taken, so this works beside a writer
/// (ADR-0006).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    pub location: Location,
    pub form: StoreForm,
    /// `None` for a store in memory, and for a store that has not been
    /// checkpointed yet, which has no snapshot.
    pub snapshot_format: Option<SnapshotFormat>,
    /// The snapshot format version from a Parquet store's manifest. Other
    /// codecs do not record one where a cold read can see it.
    pub format_version: Option<u32>,
    /// The container version from a `.rl` file's superblock.
    pub bundle_version: Option<u32>,
    /// The version of the engine that described the store, which is the
    /// engine that will open it.
    pub engine_version: String,
}

impl Store {
    pub const VAULT_READ_ONLY: &str = "This unbootstrapped Markdown vault has no Relate snapshot. It opens read-only in memory to keep the notes folder unchanged.";

    /// A folder loaded directly from its notes, without a Relate snapshot.
    pub fn unbootstrapped_vault(&self) -> bool {
        self.form == StoreForm::MarkdownVault && self.snapshot_format.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_capability_depends_on_both_the_form_and_the_snapshot() {
        let mut store = Store {
            location: Location::path("notes"),
            form: StoreForm::MarkdownVault,
            snapshot_format: None,
            format_version: None,
            bundle_version: None,
            engine_version: crate::engine::ENGINE_VERSION.into(),
        };
        assert!(store.unbootstrapped_vault());
        store.snapshot_format = Some(SnapshotFormat::Markdown);
        assert!(!store.unbootstrapped_vault());
        store.snapshot_format = None;
        store.form = StoreForm::Bundle;
        assert!(
            !store.unbootstrapped_vault(),
            "a bundle can have no checkpoint"
        );
    }
}
