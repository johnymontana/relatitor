//! Store fingerprints never open a database or take a lease. Fleet uses
//! metadata alone. Recovery also checks the writer’s WAL contents.

use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

pub(crate) type FileId = (u64, u64);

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

#[derive(Debug, PartialEq, Eq, Hash)]
struct FileStamp {
    path: PathBuf,
    id: FileId,
    bytes: u64,
    modified: SystemTime,
}

impl FileStamp {
    fn read(path: PathBuf, meta: fs::Metadata) -> io::Result<Self> {
        // An atomic replacement can preserve both size and modification time.
        #[cfg(unix)]
        let id = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        };
        #[cfg(not(unix))]
        let id = handle_id(&same_file::Handle::from_path(&path)?);
        Ok(Self {
            path,
            id,
            bytes: meta.len(),
            modified: meta.modified()?,
        })
    }
}

// Only a missing optional path can be omitted. A file already observed in a
// directory listing is required, even if it disappears before the stat.
fn optional(result: io::Result<fs::Metadata>) -> io::Result<Option<fs::Metadata>> {
    match result {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct Fingerprint {
    root: FileStamp,
    files: Vec<FileStamp>,
    wal_digest: Option<[u8; 32]>,
}

impl Fingerprint {
    pub fn file_id(&self) -> FileId {
        self.root.id
    }

    /// Exclude the directory itself from the bounded notes total.
    pub fn file_bytes(&self) -> u64 {
        self.files
            .iter()
            .fold(0_u64, |total, file| total.saturating_add(file.bytes))
    }

    pub fn single(path: &Path) -> io::Result<Self> {
        Self::with_files(path, [])
    }

    pub fn with_files(path: &Path, files: impl IntoIterator<Item = PathBuf>) -> io::Result<Self> {
        let mut stamps = Vec::new();
        for file in files {
            let meta = file.symlink_metadata()?;
            stamps.push(FileStamp::read(file, meta)?);
        }
        Self::ordered(path, stamps)
    }

    fn ordered(path: &Path, mut files: Vec<FileStamp>) -> io::Result<Self> {
        files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Ok(Self {
            root: FileStamp::read(path.to_owned(), path.symlink_metadata()?)?,
            files,
            wal_digest: None,
        })
    }

    /// Checkpoints replace manifests atomically. A growing WAL can
    /// change the store between checkpoints.
    pub fn directory(path: &Path) -> io::Result<Self> {
        Self::directory_with(path, |dir| fs::read_dir(dir))
    }

    /// Only recovery reads WAL bytes. An in-place rewrite can leave both
    /// length and mtime unchanged. The sorted stamps delimit each segment.
    pub fn recovery_source(path: &Path) -> io::Result<Self> {
        use sha2::{Digest, Sha256};
        use std::io::Read;

        let mut source = Self::directory(path)?;
        let mut hash = Sha256::new();
        let mut buf = [0; 8192];
        for file in &source.files {
            if !file
                .path
                .parent()
                .is_some_and(|dir| dir != path && dir.ends_with("wal"))
                || matches!(
                    file.path.extension().and_then(|s| s.to_str()),
                    Some("writer" | "lock")
                )
            {
                continue;
            }
            let mut segment = fs::File::open(&file.path)?;
            let mut bytes = 0;
            loop {
                let n = segment.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
                bytes += n as u64;
            }
            if bytes != file.bytes {
                return Err(io::Error::other("WAL size changed during verification."));
            }
        }
        source.wal_digest = Some(hash.finalize().into());
        Ok(source)
    }

    fn directory_with<I>(path: &Path, read_dir: impl Fn(&Path) -> io::Result<I>) -> io::Result<Self>
    where
        I: IntoIterator<Item = io::Result<fs::DirEntry>>,
    {
        let mut files = Vec::new();
        for name in [
            "manifest.json",
            ".relate/manifest.json",
            ".cypherlite/manifest.json",
            "graph.json",
            "ontology.yaml",
            "ontology.json",
            "relate.yaml",
        ] {
            let file = path.join(name);
            if let Some(meta) = optional(file.symlink_metadata())? {
                files.push(FileStamp::read(file, meta)?);
            }
        }
        for name in ["wal", ".relate/wal", ".cypherlite/wal"] {
            let wal = path.join(name);
            let Some(meta) = optional(wal.symlink_metadata())? else {
                continue;
            };
            if !meta.is_dir() {
                return Err(io::Error::other("Invalid WAL directory."));
            }
            for entry in read_dir(&wal)? {
                let file = entry?.path();
                let meta = file.symlink_metadata()?;
                if !meta.is_file() {
                    return Err(io::Error::other("Invalid WAL file."));
                }
                files.push(FileStamp::read(file, meta)?);
            }
        }
        Self::ordered(path, files)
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

    let before = Fingerprint::directory(root).unwrap();
    assert_eq!(before, Fingerprint::directory(root).unwrap());
    assert!(before.files.is_sorted_by(|a, b| a.path < b.path));
    let handle = same_file::Handle::from_path(root).unwrap();
    assert_eq!(before.file_id(), handle_id(&handle));

    fs::write(manifest, r#"{"checkpoint":1}"#).unwrap();
    let checkpoint = Fingerprint::directory(root).unwrap();
    assert_ne!(before, checkpoint);
    fs::write(wal.join("002"), "two more").unwrap();
    assert_ne!(checkpoint, Fingerprint::directory(root).unwrap());
}

#[test]
fn recovery_copy_requires_the_root_and_listed_files_but_allows_missing_optional_paths() {
    use io::ErrorKind::{NotFound, PermissionDenied};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let missing = root.join("missing.rl");
    assert_eq!(Fingerprint::single(&missing).unwrap_err().kind(), NotFound);
    assert_eq!(
        Fingerprint::with_files(root, [missing]).unwrap_err().kind(),
        NotFound
    );
    assert_eq!(
        optional(Err(PermissionDenied.into())).unwrap_err().kind(),
        PermissionDenied
    );
    let empty = Fingerprint::directory(root).unwrap();
    assert_eq!(empty, Fingerprint::single(root).unwrap());
    assert_eq!(empty.file_bytes(), 0);
}

#[test]
fn recovery_copy_refuses_unreadable_and_partially_enumerated_wal() {
    use io::ErrorKind::{NotFound, PermissionDenied};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let wal = root.join("wal");
    fs::create_dir(&wal).unwrap();
    fs::write(wal.join("001"), "one").unwrap();
    // NotFound after the directory was observed is a failed read too.
    for reason in [PermissionDenied, NotFound] {
        let failed = Fingerprint::directory_with(root, |_| Err::<fs::ReadDir, _>(reason.into()));
        assert_eq!(failed.unwrap_err().kind(), reason);
    }
    let partial = Fingerprint::directory_with(root, |dir| {
        Ok(fs::read_dir(dir)?.chain([Err(PermissionDenied.into())]))
    });
    assert_eq!(partial.unwrap_err().kind(), PermissionDenied);
}

#[test]
fn recovery_copy_detects_a_wal_rewrite_with_matching_size_and_mtime() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join("wal")).unwrap();
    let path = root.join("wal/001.log");
    fs::write(&path, "one").unwrap();
    let modified = path.metadata().unwrap().modified().unwrap();
    let before = Fingerprint::recovery_source(root).unwrap();
    let cold = Fingerprint::directory(root).unwrap();
    fs::write(&path, "two").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(cold, Fingerprint::directory(root).unwrap());
    assert_ne!(before, Fingerprint::recovery_source(root).unwrap());
}
