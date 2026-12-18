//! Filesystem identity and metadata for local stores. Neither fingerprint
//! opens the database or takes a lease.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) type FileId = (u64, u64);
pub(crate) type FileStamp = (PathBuf, u64, Option<SystemTime>);

/// The same identity as a path fingerprint, from an open session handle.
pub(crate) fn handle_id(handle: &same_file::Handle) -> FileId {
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    pub file_id: Option<FileId>,
    pub files: Vec<FileStamp>,
}

impl Fingerprint {
    /// A bundle, or the root of a folder before adding its files.
    pub fn single(path: &Path) -> Self {
        // A replacement can have the same size and modification time.
        let meta = path.symlink_metadata().ok();
        #[cfg(unix)]
        let file_id = meta.as_ref().map(|meta| {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        });
        #[cfg(not(unix))]
        let file_id = same_file::Handle::from_path(path)
            .ok()
            .as_ref()
            .map(handle_id);
        let mut files = Vec::new();
        if let Some(meta) = meta {
            files.push((path.to_owned(), meta.len(), meta.modified().ok()));
        }
        Self { file_id, files }
    }

    pub fn add(&mut self, file: PathBuf) {
        if let Ok(meta) = file.symlink_metadata() {
            self.files.push((file, meta.len(), meta.modified().ok()));
        }
    }

    /// Checkpoints replace manifests atomically. A growing WAL can
    /// change the store between checkpoints.
    pub fn directory(path: &Path) -> Self {
        let mut fingerprint = Self::single(path);
        for name in [
            "manifest.json",
            ".relate/manifest.json",
            ".cypherlite/manifest.json",
            "graph.json",
            "ontology.yaml",
            "ontology.json",
            "relate.yaml",
        ] {
            fingerprint.add(path.join(name));
        }
        for name in ["wal", ".relate/wal", ".cypherlite/wal"] {
            let wal = path.join(name);
            if wal.symlink_metadata().is_ok_and(|m| m.is_dir())
                && let Ok(entries) = fs::read_dir(&wal)
            {
                for entry in entries.flatten() {
                    fingerprint.add(entry.path());
                }
            }
        }
        fingerprint.files.sort();
        fingerprint
    }
}

#[test]
fn recovery_copy_tracks_manifest_and_wal_changes_in_a_stable_order() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let manifest = root.join(".relate/manifest.json");
    let wal = root.join(".relate/wal");
    fs::create_dir_all(&wal).unwrap();
    fs::write(&manifest, "{}").unwrap();
    fs::write(wal.join("002"), "two").unwrap();
    fs::write(wal.join("001"), "one").unwrap();

    let before = Fingerprint::directory(root);
    assert_eq!(before, Fingerprint::directory(root));
    assert!(before.files.is_sorted());
    let handle = same_file::Handle::from_path(root).unwrap();
    assert_eq!(before.file_id, Some(handle_id(&handle)));

    fs::write(manifest, r#"{"checkpoint":1}"#).unwrap();
    let checkpoint = Fingerprint::directory(root);
    assert_ne!(before, checkpoint);
    fs::write(wal.join("002"), "two more").unwrap();
    assert_ne!(checkpoint, Fingerprint::directory(root));
}
