//! Local fleet registry (#76, ADR-0037). Discovery opens only settings.
//! The scan itself reads file metadata, checkpoint metadata and writer state.
//! The caller can take a one-time snapshot or watch the same sources.

pub mod across;
pub mod clarification;
pub mod compare;
pub mod compose;
pub mod content;
pub mod context;
pub mod context_search;
pub mod demo_workspace;
mod discover;
pub mod evidence;
pub mod handoff;
pub mod impact;
pub mod maintenance;
pub mod meaning;
mod read;
pub mod references;
pub mod retrievals;
pub mod review;
pub mod table;
mod watch;
mod writers;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::catalog::EntityKind;
use crate::engine::{StoreMetadata, store_metadata};
use crate::session::{Location, SessionError, Store, StoreForm};
use crate::settings::{SettingsError, SettingsStore, StoreIdentity};
use discover::{Discovery, Kind, Stamp, canonical};
use writers::Writers;

pub use discover::MAX_DEPTH;
#[doc(hidden)]
pub use watch::Watcher;

/// Refresh these inputs after a settings edit. The scanner has no settings
/// handle, so file watching cannot take a writer lease even on settings.
#[derive(Clone, Debug, Default)]
pub struct Sources {
    pub watched_folders: Vec<PathBuf>,
    pub recents: Vec<PathBuf>,
    pub settings_path: Option<PathBuf>,
    pub tags: HashMap<StoreIdentity, Vec<String>>,
    /// Ports of running servers known to the caller (e.g. Serve). Listing
    /// never starts a process, connects to a port or searches the network.
    pub served: BTreeMap<PathBuf, Vec<u16>>,
}

impl Sources {
    /// Read the app's own settings once, off the UI thread.
    pub fn load(settings: &SettingsStore) -> Result<Self, SettingsError> {
        let app = settings.load_app();
        Ok(Self {
            watched_folders: app.watched_folders,
            recents: app.recents,
            settings_path: Some(settings.store_path()),
            tags: settings.fleet_tags()?,
            served: BTreeMap::new(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    WriterActive,
    Served {
        ports: Vec<u16>,
    },
    UnbootstrappedVault,
    /// Writer state cannot be observed on this platform or path.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub path: PathBuf,
    pub form: StoreForm,
    pub group: String,
    pub context: context::Context,
    pub status: Status,
    pub tags: Vec<String>,
    /// Windows may deny even a cold read of a writer-held bundle. In that
    /// case use the last known checkpoint if available, otherwise None.
    pub metadata: Option<Arc<StoreMetadata>>,
    pub cached_while_locked: bool,
}

impl Row {
    /// Only labels explicitly named in the index and constraint catalog.
    /// Relate 1.6.0 exposes no complete label list or per-label counts cold.
    pub fn catalog_labels(&self) -> BTreeSet<&str> {
        let Some(catalog) = self.metadata.as_ref().and_then(|m| m.catalog.as_ref()) else {
            return BTreeSet::new();
        };
        catalog
            .indexes
            .iter()
            .filter(|i| i.entity == EntityKind::Node)
            .flat_map(|i| i.labels_or_types.iter().map(String::as_str))
            .chain(
                catalog
                    .constraints
                    .iter()
                    .filter(|c| c.entity == EntityKind::Node)
                    .map(|c| c.label_or_type.as_str()),
            )
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderIssue {
    pub path: PathBuf,
    pub message: String,
}

impl FolderIssue {
    fn new(path: PathBuf, err: impl ToString) -> Self {
        Self {
            path,
            message: err.to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// One row per canonical path, in path order.
    pub rows: Vec<Row>,
    pub issues: Vec<FolderIssue>,
}

struct Cached {
    stamp: Stamp,
    // Windows can lock the checkpoint bytes while the file ID is still visible.
    metadata: Option<Arc<StoreMetadata>>,
    locked: bool,
    // Keep a writer interval visible even if it ended during debounce.
    writer_seen: Option<SystemTime>,
    writer_active: bool,
    // A disappearance and return can both fall inside one watch debounce.
    arrived: Option<SystemTime>,
}

#[derive(Default)]
pub struct Registry {
    cache: BTreeMap<PathBuf, Cached>,
    scanned: bool,
}

impl Registry {
    /// Blocking. Locks and Serve state are checked even on a cache hit.
    pub fn scan(&mut self, sources: &Sources) -> Snapshot {
        let Discovery {
            paths, mut issues, ..
        } = Discovery::scan(sources);
        self.cache.retain(|path, _| paths.contains_key(path));
        // Linux reads /proc/locks once. Other hosts check each file separately.
        #[cfg(target_os = "linux")]
        let observed_at = SystemTime::now();
        let writers = Writers::read();
        let served: BTreeMap<_, _> = sources
            .served
            .iter()
            .map(|(p, ports)| (canonical(p), ports))
            .collect();
        let mut rows = Vec::new();
        for (path, kind) in paths {
            let cached = match self.observe(&path, kind) {
                Ok(cached) => cached,
                Err(err) => {
                    self.cache.remove(&path);
                    issues.push(FolderIssue::new(path, err));
                    continue;
                }
            };
            let metadata = cached.metadata.clone();
            let form = metadata
                .as_ref()
                .map_or(StoreForm::Bundle, |m| m.store.form);
            #[cfg(not(target_os = "linux"))]
            let observed_at = SystemTime::now();
            let status = if let Some(&ports) = served.get(&path).filter(|p| !p.is_empty()) {
                Status::Served {
                    ports: ports.clone(),
                }
            } else if cached.locked {
                Status::WriterActive
            } else if kind.unbootstrapped() {
                Status::UnbootstrappedVault
            } else {
                match writers.active(&path, kind == Kind::Bundle) {
                    Ok(true) => Status::WriterActive,
                    Ok(false) => Status::Idle,
                    Err(err) => {
                        issues.push(FolderIssue::new(path.clone(), err));
                        Status::Unknown
                    }
                }
            };
            let tags = sources
                .tags
                .get(&StoreIdentity::new(&path, None))
                .cloned()
                .unwrap_or_default();
            let active = match status {
                Status::WriterActive | Status::Unknown => true,
                Status::Served { .. } => {
                    writers.active(&path, kind == Kind::Bundle).unwrap_or(true)
                }
                _ => false,
            };
            if active && !cached.writer_active {
                cached.writer_seen = Some(observed_at);
            }
            cached.writer_active = active;
            // A cached checkpoint is for display only. A cold scan of a locked
            // Windows bundle has the same file stamp but no checkpoint bytes.
            let facts = if cached.locked || (cfg!(windows) && active && kind == Kind::Bundle) {
                None
            } else {
                metadata.as_deref()
            };
            let mut context = context::Context::observed(
                &cached.stamp,
                facts,
                cached.writer_seen,
                cached.arrived,
            );
            context.status(&status);
            rows.push(Row {
                context,
                group: group_key(&path),
                path,
                form,
                tags,
                status,
                cached_while_locked: cached.locked && metadata.is_some(),
                metadata,
            });
        }
        self.scanned = true;
        issues.sort_by(|a, b| a.path.cmp(&b.path));
        Snapshot { rows, issues }
    }

    fn observe(&mut self, path: &Path, kind: Kind) -> Result<&mut Cached, SessionError> {
        use std::collections::btree_map::Entry;

        let stamp = Stamp::read(path, kind).map_err(|err| SessionError::Io {
            message: err.to_string(),
        })?;
        let cached = match self.cache.entry(path.to_owned()) {
            Entry::Occupied(entry) => {
                let old = entry.into_mut();
                if !old.locked && old.stamp == stamp {
                    return Ok(old);
                }
                // Never show another file's checkpoint when a replacement is locked.
                if stamp.fingerprint.file_id() != old.stamp.fingerprint.file_id() {
                    old.metadata = None;
                }
                old.stamp = stamp;
                old
            }
            Entry::Vacant(entry) => entry.insert(Cached {
                stamp,
                metadata: None,
                locked: false,
                writer_seen: None,
                writer_active: false,
                arrived: self.scanned.then(SystemTime::now),
            }),
        };
        let facts = if kind.unbootstrapped() {
            Ok(StoreMetadata {
                store: Store {
                    location: Location::path(path),
                    form: StoreForm::MarkdownVault,
                    snapshot_format: None,
                    format_version: None,
                    bundle_version: None,
                    engine_version: crate::engine::ENGINE_VERSION.into(),
                },
                total_bytes: cached.stamp.fingerprint.file_bytes(),
                wal_segments: 0,
                checkpoint_lsn: None,
                commit_ts: None,
                catalog: None,
            })
        } else {
            store_metadata(path)
        };
        match facts {
            Ok(facts) => {
                if cached.metadata.as_deref() != Some(&facts) {
                    cached.metadata = Some(Arc::new(facts));
                }
                cached.locked = false;
            }
            // Keep the file stamp and retry the checkpoint on the next scan,
            // even when unlocking the file leaves its size and mtime intact.
            Err(SessionError::Locked { .. }) if kind == Kind::Bundle => cached.locked = true,
            Err(err) => return Err(err),
        }
        Ok(cached)
    }
}

/// Remove known export, backup and temporary suffixes. Keep genuine name
/// components, including hyphens and dotted version numbers.
pub fn group_key(path: &Path) -> String {
    let original = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mut key = original.as_str();
    loop {
        let simpler = [
            ".rl",
            ".tmp",
            ".bak",
            "-copy",
            "-backup",
            "-parquet",
            "-json",
            "-markdown",
            "-openai",
            "-anthropic",
            "-bolt",
            "-fixed",
            "-free",
            "-extracted",
            "-custom",
            "-inferred",
        ]
        .iter()
        .find_map(|suffix| key.strip_suffix(suffix))
        .or_else(|| {
            let (name, suffix) = key.rsplit_once("-backup-")?;
            (suffix.len() == 15
                && chrono::NaiveDateTime::parse_from_str(suffix, "%Y-%m-%d-%H%M").is_ok())
            .then_some(name)
        });
        match simpler {
            Some(name) if !name.is_empty() => key = name,
            _ => break,
        }
    }
    key.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_group_format_and_generated_copies_without_losing_the_basename() {
        for name in [
            "My-Graph",
            "my-graph.rl",
            "my-graph-json.rl",
            "my-graph-bolt-free.rl",
            "my-graph-openai.tmp.rl",
            "my-graph-backup-2026-12-12-1530.rl",
        ] {
            assert_eq!(group_key(Path::new(name)), "my-graph");
        }
        assert_eq!(
            group_key(Path::new("series-2.0-custom-extracted.rl")),
            "series-2.0"
        );
        assert_eq!(
            group_key(Path::new("data-backup-project.rl")),
            "data-backup-project"
        );
    }
}
