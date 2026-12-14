//! Read-only transport for Relate 1.6.0 single-file snapshots (#89).
//!
//! Relate's native BundleVfs needs a std::fs::File and is absent on wasm32.
//! Decode only its v1 page map (relate-storage/src/vfs/bundle/catalog.rs).
//! Relate still reads the original snapshot, manifest and write-ahead log.

use std::collections::BTreeSet;

use relate_storage::{MemoryVfs, Vfs, VfsOpen};

use super::{ENGINE_VERSION, SessionError};

pub(super) const MAX_BYTES: usize = 32 << 20;
pub(super) const VERSION: u32 = 1;
const PAGE: usize = 4096;
type Result<T> = std::result::Result<T, SessionError>;

fn invalid() -> SessionError {
    SessionError::Io {
        message: "The .rl file is incomplete or damaged. Drop a complete Relate bundle.".into(),
    }
}

fn require(valid: bool) -> Result<()> {
    valid.then_some(()).ok_or_else(invalid)
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (data, tail) = self.0.split_at_checked(n).ok_or_else(invalid)?;
        self.0 = tail;
        Ok(data)
    }

    fn word(&mut self) -> Result<usize> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()) as usize)
    }

    fn long(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
}

struct Header {
    generation: u64,
    root: usize,
    len: usize,
    pages: usize,
    wal_id: usize,
    wal_len: u64,
}

fn header(file: &[u8]) -> Result<Header> {
    if file.len() > MAX_BYTES {
        return Err(SessionError::Unsupported {
            message:
                "This store is too large for the browser (32 MiB maximum). Open it on desktop."
                    .into(),
        });
    }
    require(file.len() >= 2 * PAGE)?;
    let mut current: Option<Header> = None;
    for block in file.as_chunks::<PAGE>().0.iter().take(2) {
        let mut data = Cursor(block);
        if data.take(8)? != b"MDBCLB01"
            || crc32fast::hash(&block[..48]) != Cursor(&block[48..]).word()? as u32
        {
            continue;
        }
        let version = data.word()?;
        if version != VERSION as usize {
            return Err(SessionError::Unsupported {
                message: format!(
                    "Relate {ENGINE_VERSION} cannot read .rl bundle version {version}."
                ),
            });
        }
        require(data.word()? == PAGE)?;
        let generation = data.long()?;
        if current
            .as_ref()
            .is_none_or(|old| generation > old.generation)
        {
            current = Some(Header {
                generation,
                root: data.word()?,
                len: data.word()?,
                pages: data.word()?,
                wal_id: data.word()?,
                wal_len: data.long()?,
            });
        }
    }
    let header = current.ok_or_else(invalid)?;
    require(header.pages <= file.len() / PAGE && header.pages >= 2)?;
    require((1..=16 << 20).contains(&header.len))?;
    Ok(header)
}

pub(super) fn check(file: &[u8]) -> Result<()> {
    header(file).map(|_| ())
}

/// A page can belong to one extent at most. This bounds all copies by the
/// actual input size, even with invalid lengths, counts and overlapping pages.
struct Pages<'a> {
    file: &'a [u8],
    used: Vec<bool>,
}

impl<'a> Pages<'a> {
    fn claim(&mut self, start: usize, count: usize) -> Result<&'a [u8]> {
        let end = start.checked_add(count).ok_or_else(invalid)?;
        require(start >= 2 && count > 0)?;
        let range = self.used.get_mut(start..end).ok_or_else(invalid)?;
        require(!range.contains(&true))?;
        range.fill(true);
        Ok(&self.file[start * PAGE..end * PAGE])
    }
}

struct Entry<'a> {
    name: &'a str,
    len: u64,
    pieces: Vec<&'a [u8]>,
}

pub(super) fn unpack(file: &[u8]) -> Result<MemoryVfs> {
    let h = header(file)?;
    let mut pages = Pages {
        file,
        used: vec![false; h.pages],
    };
    let catalog_pages = h.len.div_ceil(PAGE);
    let mut catalog = Cursor(&pages.claim(h.root, catalog_pages)?[..h.len]);
    let mut entries = Vec::new();
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut wal = None;
    let mut end = 2;
    let count = catalog.word()?;
    // A JSON snapshot has only a few files. Bound even zero-length entries.
    require(count <= 4096)?;
    for _ in 0..count {
        let len = catalog.word()?;
        let name = std::str::from_utf8(catalog.take(len)?).map_err(|_| invalid())?;
        require(
            !name.contains(['\0', '\\']) && name.split('/').all(|p| !matches!(p, "" | "." | "..")),
        )?;
        let id = catalog.word()?;
        require(id > 0 && ids.insert(id) && names.insert(name))?;
        let len = catalog.long()?;
        let mut pieces = Vec::new();
        for _ in 0..catalog.word()? {
            let start = catalog.word()?;
            let count = catalog.word()?;
            pieces.push(pages.claim(start, count)?);
            end = end.max(start + count);
        }
        if id == h.wal_id {
            require(name == "wal" || name.starts_with("wal/"))?;
            wal = Some(entries.len());
        }
        entries.push(Entry { name, len, pieces });
    }
    for _ in 0..catalog.word()? {
        let start = catalog.word()?;
        let count = catalog.word()?;
        pages.claim(start, count)?;
        end = end.max(start + count);
    }
    let next_id = catalog.word()?;
    let next_page = catalog.word()?;
    require(catalog.0.is_empty() && ids.last().is_none_or(|&id| id < next_id))?;
    require(end <= next_page && next_page <= h.pages)?;

    // A WAL append can advance the superblock without rewriting the catalog.
    // Honour its exact tail or fail, never silently load an earlier snapshot.
    if let Some(index) = wal {
        let entry = &mut entries[index];
        require(h.wal_len >= entry.len)?;
        entry.len = h.wal_len;
        // The native writer may allocate the catalog after serializing
        // next_page. Relate's load_catalog skips those pages before replay.
        let tail = next_page.max(h.root + catalog_pages);
        if tail < h.pages {
            entry.pieces.push(pages.claim(tail, h.pages - tail)?);
        }
    } else {
        require(h.wal_id == 0 && h.wal_len == 0)?;
    }

    if !names.contains("graph.json") {
        return Err(SessionError::Unsupported {
            message: "The browser needs a JSON snapshot. On desktop, use Back up and convert to make a JSON .rl copy.".into(),
        });
    }
    let vfs = MemoryVfs::new();
    for entry in entries {
        let mut output = vfs
            .open(entry.name, VfsOpen::create_new())
            .map_err(|_| invalid())?;
        let mut left = usize::try_from(entry.len).map_err(|_| invalid())?;
        for piece in entry.pieces {
            let bytes = &piece[..left.min(piece.len())];
            output.write_all(bytes).map_err(|_| invalid())?;
            left -= bytes.len();
        }
        require(left == 0)?;
    }
    Ok(vfs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate::{Database, OpenMode, OpenOptions, Value};
    use relate_storage::SnapshotCodecKind;
    use std::sync::Arc;

    fn json(mode: OpenMode) -> OpenOptions {
        OpenOptions {
            snapshot_codec: Some(SnapshotCodecKind::Json),
            ..OpenOptions::with_mode(mode)
        }
    }

    // Let the pinned native writer make the input, including its actual
    // catalog and A/B superblocks. Read it back through the browser path.
    fn file(close_writer: bool) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snapshot.rl");
        let db = Database::open_with(path.to_str().unwrap(), json(OpenMode::Writable)).unwrap();
        let mut conn = db.connect().unwrap();
        conn.query("CREATE (:Item)").unwrap();
        db.checkpoint().unwrap();
        conn.query("CREATE (:Item)").unwrap();
        // Capture an append after the last checkpoint. A dropped snapshot
        // can contain a WAL tail whose length is only in the superblock.
        // Windows denies a second file handle access to the writer's locked
        // bytes. Check the closed bundle there. Unix still exercises the live
        // WAL tail before the writer has a chance to checkpoint on close.
        if close_writer {
            drop(conn);
            drop(db);
        }
        std::fs::read(path).unwrap()
    }

    #[test]
    fn browser_unpacks_an_original_snapshot_and_its_log() {
        check_snapshot(file(true));
        #[cfg(unix)]
        check_snapshot(file(false));
    }

    fn check_snapshot(bytes: Vec<u8>) {
        check(&bytes).unwrap();
        let vfs = unpack(&bytes).unwrap();
        let db = Database::open_vfs(Arc::new(vfs), json(OpenMode::ReadOnly)).unwrap();
        assert!(db.is_read_only());
        let mut conn = db.connect().unwrap();
        let rows = conn.query("MATCH (i:Item) RETURN count(i)").unwrap().rows;
        assert_eq!(rows, [[Value::Int(2)]]);
        assert!(conn.query("CREATE (:Item)").is_err());
    }

    #[test]
    fn bad_lengths_checksums_and_overlapping_pages_fail_before_open() {
        let bytes = file(true);
        let h = header(&bytes).unwrap();
        for len in [0, 1, PAGE, 2 * PAGE, h.pages * PAGE - 1] {
            assert!(unpack(&bytes[..len]).is_err());
        }
        let mut broken = bytes.clone();
        broken[48] ^= 1;
        broken[PAGE + 48] ^= 1;
        assert!(unpack(&broken).is_err());
        let mut broken = bytes.clone();
        let catalog = h.root * PAGE;
        broken[catalog + 4..catalog + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(unpack(&broken).is_err());
        let mut pages = Pages {
            file: &bytes,
            used: vec![false; h.pages],
        };
        pages.claim(2, 2).unwrap();
        assert!(pages.claim(3, 1).is_err());
        assert!(pages.claim(1, 1).is_err());
        assert!(pages.claim(2, usize::MAX).is_err());
    }

    #[test]
    fn browser_reports_unsupported_versions_and_oversize_input() {
        let mut bytes = file(true);
        bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
        let sum = crc32fast::hash(&bytes[..48]);
        bytes[48..52].copy_from_slice(&sum.to_le_bytes());
        let error = check(&bytes).unwrap_err().to_string();
        assert!(error.contains(ENGINE_VERSION));
        assert!(error.contains("version 2"));
        let limit = check(&vec![0; MAX_BYTES + 1]).unwrap_err().to_string();
        assert!(limit.contains("32 MiB"));
    }
}
