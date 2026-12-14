//! A byte-bounded cache of validated image data, separate from preferences.
//! Only regular, generated entries can be read or removed. Never traverse a
//! symlink in the cache folder or remove another application's files.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::MAX_BYTES;

pub(super) struct Cache {
    dir: PathBuf,
    limit: u64,
}

impl Cache {
    pub(super) fn new(root: &Path, limit: u64) -> Self {
        Self {
            dir: root.join("image-cache"),
            limit,
        }
    }

    fn exists(&self) -> io::Result<bool> {
        match self.dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => Ok(true),
            Ok(_) => Err(io::Error::other("Invalid cache directory")),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        }
    }

    pub(super) fn read(&self, name: &str) -> Option<Vec<u8>> {
        if !self.exists().ok()? {
            return None;
        }
        let path = self.dir.join(name);
        let metadata = path.symlink_metadata().ok()?;
        if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
            return None;
        }
        let mut bytes = Vec::new();
        File::open(path)
            .ok()?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    fn entries(&self) -> io::Result<Vec<(SystemTime, u64, PathBuf)>> {
        let mut entries = Vec::new();
        if self.exists()? {
            for file in fs::read_dir(&self.dir)? {
                let file = file?;
                let path = file.path();
                let name = file.file_name();
                let Some(hash) = name.to_str().and_then(|s| s.strip_suffix(".rimg")) else {
                    continue;
                };
                if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                let metadata = path.symlink_metadata()?;
                if metadata.is_file() {
                    entries.push((
                        metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                        metadata.len(),
                        path,
                    ));
                }
            }
        }
        Ok(entries)
    }

    pub(super) fn clear(&self) -> io::Result<()> {
        for (_, _, path) in self.entries()? {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub(super) fn write(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() as u64 > self.limit {
            return Ok(());
        }
        if !self.exists()? {
            fs::create_dir(&self.dir)?;
        }
        let path = self.dir.join(name);
        let mut entries = self.entries()?;
        let mut total = bytes.len() as u64;
        // Newest first. Discard a corrupt copy on refetch.
        entries.sort_unstable_by(|a, b| b.cmp(a));
        for (_, size, entry) in entries {
            if path == entry || size > self.limit - total {
                fs::remove_file(entry)?;
            } else {
                total += size;
            }
        }
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        if let Err(err) = file.write_all(bytes) {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(err);
        }
        Ok(())
    }
}
