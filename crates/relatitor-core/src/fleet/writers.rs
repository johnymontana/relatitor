//! Observe a writer without probing with a lock. Relate leaves the writer
//! file behind on a clean close, so its existence is insufficient (#76).

use std::io;
use std::path::Path;

#[derive(Default)]
pub(super) struct Writers {
    #[cfg(target_os = "linux")]
    locks: Option<std::collections::HashSet<(u32, u32, u64)>>,
}

impl Writers {
    pub(super) fn read() -> Self {
        #[cfg(target_os = "linux")]
        {
            // Linux flock locks have their own namespace, separate from
            // fcntl locks. Read the kernel's list once for this whole scan.
            let locks = std::fs::read_to_string("/proc/locks")
                .ok()
                .map(|text| text.lines().filter_map(writer).collect());
            Self { locks }
        }
        #[cfg(not(target_os = "linux"))]
        Self::default()
    }

    pub(super) fn active(&self, path: &Path, bundle: bool) -> io::Result<bool> {
        if bundle {
            return self.locked(path);
        }
        for name in [".relate.writer", ".cypherlite.writer"] {
            let lease = path.join(name);
            match lease.symlink_metadata() {
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(err),
                Ok(meta) if !meta.is_file() => return Err(io::Error::other("invalid lease file")),
                Ok(_) => {}
            }
            if self.locked(&lease)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[cfg(target_os = "macos")]
    fn locked(&self, path: &Path) -> io::Result<bool> {
        use std::os::fd::AsRawFd;
        let file = std::fs::File::open(path)?;
        // Darwin reports flock conflicts through F_GETLK too, including
        // locks held in this process. A shared reader is not a writer.
        let mut query = libc::flock {
            l_start: 0,
            l_len: 0,
            l_pid: 0,
            l_type: libc::F_RDLCK,
            l_whence: libc::SEEK_SET as i16,
        };
        // SAFETY: the descriptor stays live and query is an initialized,
        // writable flock for the duration of this non-locking query.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut query) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(query.l_type == libc::F_WRLCK)
    }

    #[cfg(target_os = "linux")]
    fn locked(&self, path: &Path) -> io::Result<bool> {
        use std::os::unix::fs::MetadataExt;
        let locks = self
            .locks
            .as_ref()
            .ok_or_else(|| io::Error::other("cannot read /proc/locks"))?;
        let file = path.metadata()?;
        Ok(locks.contains(&(libc::major(file.dev()), libc::minor(file.dev()), file.ino())))
    }

    #[cfg(windows)]
    fn locked(&self, path: &Path) -> io::Result<bool> {
        use std::io::Read;
        // The exclusive LockFileEx range denies other handles even a
        // one-byte read. Shared readers permit it.
        match std::fs::File::open(path).and_then(|mut f| f.read(&mut [0])) {
            Ok(_) => Ok(false),
            Err(err) if matches!(err.raw_os_error(), Some(32 | 33)) => Ok(true),
            Err(err) => Err(err),
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    fn locked(&self, _: &Path) -> io::Result<bool> {
        Err(io::Error::other(
            "writer state unavailable on this platform",
        ))
    }
}

#[cfg(any(target_os = "linux", test))]
fn writer(line: &str) -> Option<(u32, u32, u64)> {
    let mut fields = line.split_ascii_whitespace();
    fields.next()?;
    if fields.next()? != "FLOCK" || fields.nth(1)? != "WRITE" {
        return None;
    }
    let mut file = fields.nth(1)?.split(':');
    Some((
        u32::from_str_radix(file.next()?, 16).ok()?,
        u32::from_str_radix(file.next()?, 16).ok()?,
        file.next()?.parse().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_granted_exclusive_flocks_are_writers() {
        let line = "4: FLOCK ADVISORY WRITE 1234 08:0a:18463 0 EOF";
        assert_eq!(writer(line), Some((8, 10, 18463)));
        assert_eq!(writer(&line.replace("WRITE", "READ")), None);
        assert_eq!(writer(&line.replace("FLOCK", "-> FLOCK")), None);
        assert_eq!(writer(&line.replace("FLOCK", "POSIX")), None);
    }
}
