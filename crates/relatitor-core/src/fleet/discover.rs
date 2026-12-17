//! Bounded candidate discovery. Do not descend through links, inside
//! stores, or from a recent path into its siblings.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{FolderIssue, Sources};
use crate::vault;

/// A watched root is depth zero. Add another folder to include deeper stores.
pub const MAX_DEPTH: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Directory,
    Bundle,
    Vault,
    Notes,
}

impl Kind {
    pub fn unbootstrapped(self) -> bool {
        matches!(self, Self::Vault | Self::Notes)
    }
}

pub(super) struct Discovery {
    pub paths: BTreeMap<PathBuf, Kind>,
    pub issues: Vec<FolderIssue>,
    excluded: Option<PathBuf>,
}

impl Discovery {
    pub fn scan(sources: &Sources) -> Self {
        let mut scan = Self {
            paths: BTreeMap::new(),
            issues: Vec::new(),
            excluded: sources.settings_path.as_ref().map(|p| canonical(p)),
        };
        for path in &sources.watched_folders {
            scan.visit(canonical(path), 0, true);
        }
        for path in &sources.recents {
            scan.visit(canonical(path), 0, false);
        }
        scan
    }

    fn visit(&mut self, path: PathBuf, depth: usize, descend: bool) {
        if self.excluded.as_ref() == Some(&path) || self.paths.contains_key(&path) {
            return;
        }
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => {
                self.issues.push(FolderIssue::new(path, err));
                return;
            }
        };
        if meta.is_file() {
            if bundle(&path) && !is_settings(&path, self.excluded.as_deref()) {
                self.paths.insert(path, Kind::Bundle);
            }
            return;
        }
        if !meta.is_dir() {
            return;
        }

        // Fresh databases have no checkpoint yet. The engine creates its
        // lease markers even before the first manifest.
        if [
            ".relate/manifest.json",
            ".cypherlite/manifest.json",
            ".relate.lock",
            ".cypherlite.lock",
        ]
        .iter()
        .any(|name| regular(&path.join(name)))
            || (regular(&path.join("manifest.json"))
                && ["graph.json", "nodes", "relationships", "wal"]
                    .iter()
                    .any(|name| path.join(name).exists()))
        {
            self.paths.insert(path, Kind::Directory);
            return;
        }
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(err) => {
                self.issues.push(FolderIssue::new(path, err));
                return;
            }
        };
        let mut markdown = false;
        let mut marked = false;
        let mut children = Vec::new();
        for item in entries {
            let entry = match item {
                Ok(entry) => entry,
                Err(err) => {
                    self.issues.push(FolderIssue::new(path.clone(), err));
                    continue;
                }
            };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_file() {
                marked |= vault::ontology(&name, &entry.path());
                markdown |= vault::note(&name);
            }
            if descend && depth < MAX_DEPTH && (kind.is_dir() || bundle(&entry.path())) {
                children.push(entry.path());
            }
        }
        if !descend && !marked && !markdown {
            markdown = vault::has_source(&path, MAX_DEPTH);
        }
        for child in children {
            self.visit(child, depth + 1, true);
        }
        // A notes folder may also contain label subfolders. Prefer its
        // outer boundary. A README beside real stores must not hide them.
        if markdown || marked {
            let mut below = self
                .paths
                .range(path.clone()..)
                .take_while(|(p, _)| p.starts_with(&path));
            if below.all(|(_, kind)| *kind == Kind::Notes) {
                self.paths.retain(|p, _| !p.starts_with(&path));
                self.paths
                    .insert(path, if marked { Kind::Vault } else { Kind::Notes });
            }
        }
    }
}

fn bundle(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rl"))
}

fn regular(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

pub(super) fn is_settings(path: &Path, settings: Option<&Path>) -> bool {
    settings.is_some_and(|settings| {
        path == settings || same_file::is_same_file(settings, path).unwrap_or(false)
    })
}

pub(super) fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// Same identity as a registry stamp, from an already open session handle.
pub(super) fn handle_id(handle: &same_file::Handle) -> (u64, u64) {
    #[cfg(unix)]
    {
        (handle.dev(), handle.ino())
    }
    #[cfg(not(unix))]
    {
        // The Windows handle hashes the volume and file index.
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        handle.hash(&mut hash);
        (0, hash.finish())
    }
}

/// Cheap change triggers for the checkpoint cache. Checkpoint metadata is
/// replaced atomically. A growing WAL can change the size between checkpoints.
#[derive(PartialEq, Eq, Hash)]
pub(crate) struct Stamp {
    pub file_id: Option<(u64, u64)>,
    kind: Kind,
    files: Vec<(PathBuf, u64, Option<SystemTime>)>,
}

impl Stamp {
    /// An unbootstrapped notes folder may be an ordinary project directory.
    /// Its size only includes files in the bounded walk, never an unbounded
    /// recursive scan of what happens to live under it.
    pub fn note_bytes(&self, root: &Path) -> u64 {
        self.files
            .iter()
            .filter(|(path, _, _)| path != root)
            .fold(0_u64, |total, (_, bytes, _)| total.saturating_add(*bytes))
    }

    pub fn read(path: &Path, kind: Kind) -> Self {
        // A replacement can have the same size and modification time.
        #[cfg(unix)]
        let file_id = path.symlink_metadata().ok().map(|meta| {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        });
        #[cfg(not(unix))]
        let file_id = same_file::Handle::from_path(path)
            .ok()
            .as_ref()
            .map(handle_id);
        let mut files = Vec::new();
        let mut add = |file: PathBuf| {
            if let Ok(meta) = file.symlink_metadata() {
                files.push((file, meta.len(), meta.modified().ok()));
            }
        };
        add(path.to_owned());
        if kind.unbootstrapped() {
            // In-place note edits do not update the parent mtime.
            let mut pending = vec![(path.to_owned(), 0)];
            while let Some((dir, depth)) = pending.pop() {
                let Ok(entries) = fs::read_dir(dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let Ok(ty) = entry.file_type() else { continue };
                    if ty.is_file() {
                        add(entry.path());
                    } else if ty.is_dir() && depth < MAX_DEPTH {
                        pending.push((entry.path(), depth + 1));
                    }
                }
            }
            files.sort();
        } else if kind == Kind::Directory {
            for name in [
                "manifest.json",
                ".relate/manifest.json",
                ".cypherlite/manifest.json",
                "graph.json",
                "ontology.yaml",
                "ontology.json",
                "relate.yaml",
            ] {
                add(path.join(name));
            }
            for name in ["wal", ".relate/wal", ".cypherlite/wal"] {
                let wal = path.join(name);
                if wal.symlink_metadata().is_ok_and(|m| m.is_dir())
                    && let Ok(entries) = fs::read_dir(&wal)
                {
                    for entry in entries.flatten() {
                        add(entry.path());
                    }
                }
            }
            files.sort();
        }
        Self {
            kind,
            files,
            file_id,
        }
    }
}
