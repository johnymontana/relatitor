//! Bounded candidate discovery. Do not descend through links, inside
//! stores, or from a recent path into its siblings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use super::{FolderIssue, Sources};
use crate::store::Fingerprint;
use crate::vault;

/// A watched root is depth zero. Add another folder to include deeper stores.
pub const MAX_DEPTH: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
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

/// Keep the discovery kind in the checkpoint cache key.
#[derive(PartialEq, Eq, Hash)]
pub(super) struct Stamp {
    kind: Kind,
    pub fingerprint: Fingerprint,
}

impl Stamp {
    pub fn read(path: &Path, kind: Kind) -> io::Result<Self> {
        let fingerprint = match kind {
            Kind::Directory => Fingerprint::directory(path)?,
            Kind::Bundle => Fingerprint::single(path)?,
            Kind::Vault | Kind::Notes => {
                Fingerprint::with_files(path, note_files(path, |dir| fs::read_dir(dir))?)?
            }
        };
        Ok(Self { kind, fingerprint })
    }
}

/// In-place edits do not update the parent mtime. A notes folder may be an
/// ordinary project directory, so never descend beyond the discovery limit.
fn note_files<I>(path: &Path, read_dir: impl Fn(&Path) -> io::Result<I>) -> io::Result<Vec<PathBuf>>
where
    I: IntoIterator<Item = io::Result<fs::DirEntry>>,
{
    let mut files = Vec::new();
    let mut pending = vec![(path.to_owned(), 0)];
    while let Some((dir, depth)) = pending.pop() {
        for entry in read_dir(&dir)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            if ty.is_file() {
                files.push(entry.path());
            } else if ty.is_dir() && depth < MAX_DEPTH {
                pending.push((entry.path(), depth + 1));
            }
        }
    }
    Ok(files)
}

#[test]
fn recovery_copy_note_stamps_require_complete_scans_and_have_stable_identity() {
    use io::ErrorKind::PermissionDenied;
    use std::hash::{BuildHasher, RandomState};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let a = root.join("a.md");
    let b = root.join("b.md");
    fs::write(&a, "a").unwrap();
    fs::write(&b, "bb").unwrap();
    let stamp = Stamp::read(root, Kind::Notes).unwrap();
    let reversed = Stamp {
        kind: Kind::Notes,
        fingerprint: Fingerprint::with_files(root, [b, a]).unwrap(),
    };
    assert_eq!(stamp.fingerprint.file_bytes(), 3);
    assert!(stamp == reversed);
    let hasher = RandomState::new();
    assert_eq!(hasher.hash_one(&stamp), hasher.hash_one(&reversed));
    assert!(stamp != Stamp::read(root, Kind::Vault).unwrap());

    let partial = note_files(root, |dir| {
        Ok(fs::read_dir(dir)?.chain([Err(PermissionDenied.into())]))
    });
    assert_eq!(partial.unwrap_err().kind(), PermissionDenied);
    fs::create_dir(root.join("nested")).unwrap();
    let denied = note_files(root, |dir| {
        if dir == root {
            fs::read_dir(dir)
        } else {
            Err(PermissionDenied.into())
        }
    });
    assert_eq!(denied.unwrap_err().kind(), PermissionDenied);
}
