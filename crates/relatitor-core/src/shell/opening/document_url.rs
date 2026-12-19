//! A document the system asks the app to open, sent as a `file:` URL: Finder on
//! macOS sends batches of them, including during launch. Which ones are stores
//! to open is decided here, with the same rule as for a path
//! ([`super::is_document_store`]).
//!
//! The URL is read as a Unix one: another host is refused and the path is
//! decoded exactly once. Windows reads `file://host/…` as a network path; no
//! Windows source sends documents yet.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use url::Url;

use super::is_document_store;

/// Why a document URL is not opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentRefusal {
    /// Not a well-formed URL of a file on this machine.
    NotLocalFile,
    /// A local path, but not a `.rl` file: a folder, or another kind of file.
    NotStoreFile,
}

/// The store to open for `raw`, a document URL the system sent, or why not.
/// `is_dir` says whether a path is a folder, as for
/// [`super::store_candidates`]; a URL ending in `/` names a folder too. A
/// missing or unreadable file is a store to open: the open itself reports it.
pub fn document_store(
    raw: &str,
    is_dir: impl Fn(&Path) -> bool,
) -> Result<PathBuf, DocumentRefusal> {
    let url = local_file_url(raw).ok_or(DocumentRefusal::NotLocalFile)?;
    let path = url
        .to_file_path()
        .map_err(|()| DocumentRefusal::NotLocalFile)?;
    let names_folder = url.path().ends_with('/');
    if is_document_store(&path, |path| names_folder || is_dir(path)) {
        Ok(path)
    } else {
        Err(DocumentRefusal::NotStoreFile)
    }
}

/// `raw` as a well-formed `file:` URL with no query or fragment. Input the
/// parser would repair is refused, including bad % escapes and
/// `file:relative.rl`: the system sends absolute URLs with escaped paths.
fn local_file_url(raw: &str) -> Option<Url> {
    let malformed = Cell::new(false);
    let url = Url::options()
        .syntax_violation_callback(Some(&|_| malformed.set(true)))
        .parse(raw)
        .ok()?;
    let local = !malformed.get()
        && url.scheme() == "file"
        && url.query().is_none()
        && url.fragment().is_none();
    local.then_some(url)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn no_folders(_: &Path) -> bool {
        false
    }

    #[test]
    fn local_file_urls_decode_once() {
        assert_eq!(
            document_store("file:///tmp/Caf%C3%A9%20%231%20+%2050%25.RL", no_folders),
            Ok(PathBuf::from("/tmp/Café #1 + 50%.RL"))
        );
        assert_eq!(
            document_store("file://localhost/tmp/keep%2520this.rl", no_folders),
            Ok(PathBuf::from("/tmp/keep%20this.rl"))
        );
    }

    #[test]
    fn only_well_formed_local_urls_are_local_files() {
        for raw in [
            "bad.rl",
            "file:relative.rl",
            "file:///tmp/bad%XX.rl",
            "file:///tmp/other.rl#fragment",
            "file:///tmp/other.rl?query",
            "file://server/tmp/other.rl",
            "https://localhost/tmp/other.rl",
        ] {
            assert_eq!(
                document_store(raw, no_folders),
                Err(DocumentRefusal::NotLocalFile),
                "{raw}"
            );
        }
    }

    #[test]
    fn a_local_path_that_is_not_a_rl_file_is_not_a_store() {
        for raw in [
            "file:///tmp/bad%00.rl",
            "file:///tmp/photo.jpg",
            "file:///tmp/folder.rl/",
        ] {
            assert_eq!(
                document_store(raw, no_folders),
                Err(DocumentRefusal::NotStoreFile),
                "{raw}"
            );
        }
        let folder = |path: &Path| path == Path::new("/tmp/folder.rl");
        assert_eq!(
            document_store("file:///tmp/folder.rl", folder),
            Err(DocumentRefusal::NotStoreFile)
        );
    }
}
