//! Which paths the shell tries to open as a store, and the path it records
//! (issue #17).
//!
//! A path from the open dialog, a drop or the command line is a store when it is
//! a folder (a directory store or a Markdown vault) or a file ending in `.rl` (a
//! single-file store). Anything else is turned away before an open is tried, so
//! a dropped picture or text file gets a plain message rather than an engine
//! error. Whether a folder really is a store is for the engine to say when it
//! opens it.
//!
//! A document the system asks the app to open (a Finder double-click or Open
//! With) is held to a narrower rule, [`is_document_store`]: only a `.rl` file.
//! The system sends it as a URL, read by [`document_store`].
//!
//! Nothing here opens a store or reads one: deciding needs only whether a path is
//! a folder (ADR-0037).

use std::path::{Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
mod document_url;
#[cfg(not(target_arch = "wasm32"))]
pub use document_url::{DocumentRefusal, document_store};

/// The extension of a single-file store.
pub const STORE_FILE_EXTENSION: &str = "rl";

/// Splits `paths` into the ones to open, a folder or a `.rl` file, and the ones
/// turned away, each in the order given. `is_dir` says whether a path is a
/// folder; the app passes [`Path::is_dir`], and tests pass their own.
pub fn store_candidates(
    paths: &[PathBuf],
    is_dir: impl Fn(&Path) -> bool,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    paths
        .iter()
        .cloned()
        .partition(|path| is_dir(path) || is_store_file(path))
}

/// Whether `path`, a document the system asks the app to open (a Finder
/// double-click or Open With), is a store to open. The app registers only the
/// single-file `.rl` type, so unlike [`store_candidates`] a folder is not one,
/// even one whose name ends in `.rl`. Nor is a path holding a NUL byte, which
/// no file can have. `is_dir` is as for [`store_candidates`].
pub fn is_document_store(path: &Path, is_dir: impl Fn(&Path) -> bool) -> bool {
    is_store_file(path) && !path.as_os_str().as_encoded_bytes().contains(&0) && !is_dir(path)
}

/// Whether `path` names a single-file store: it ends in `.rl`, in any case.
pub fn is_store_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(STORE_FILE_EXTENSION))
}

/// `path` made absolute against the current folder, without touching the disk
/// beyond reading the current folder: symbolic links are kept as they are, so
/// the recents show the path the user chose. A path that cannot be made absolute
/// is returned as given.
pub fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn folders_and_rl_files_are_candidates_and_the_rest_are_turned_away() {
        let given = paths(&[
            "/data/movies",
            "/data/movies.rl",
            "/data/photo.png",
            "/data/LOUD.RL",
            "/data/notes.txt",
            "/data/rl",
        ]);
        let is_dir = |p: &Path| p == Path::new("/data/movies");
        let (open, rejected) = store_candidates(&given, is_dir);
        assert_eq!(
            open,
            paths(&["/data/movies", "/data/movies.rl", "/data/LOUD.RL"])
        );
        assert_eq!(
            rejected,
            paths(&["/data/photo.png", "/data/notes.txt", "/data/rl"])
        );
    }

    #[test]
    fn a_folder_with_any_name_is_a_candidate() {
        let given = paths(&["/data/vault.md", "/data/store"]);
        let (open, rejected) = store_candidates(&given, |_| true);
        assert_eq!(open, given);
        assert!(rejected.is_empty());
    }

    #[test]
    fn nothing_given_gives_nothing() {
        let (open, rejected) = store_candidates(&[], |_| true);
        assert!(open.is_empty() && rejected.is_empty());
    }

    #[test]
    fn a_document_store_is_a_rl_file_and_never_a_folder() {
        let folder = Path::new("/data/folder.rl");
        let is_dir = |p: &Path| p == folder;
        for store in ["/data/movies.rl", "/data/LOUD.RL", "/data/Café #1 + 50%.rl"] {
            assert!(is_document_store(Path::new(store), is_dir), "{store}");
        }
        for refused in [
            "/data/folder.rl",
            "/data/photo.png",
            "/data/movies",
            "/data/bad\0.rl",
        ] {
            assert!(!is_document_store(Path::new(refused), is_dir), "{refused}");
        }
        // The folder a drop or the open dialog would accept.
        let (open, _) = store_candidates(&[folder.to_path_buf()], is_dir);
        assert_eq!(open, [folder]);
    }

    #[test]
    fn a_relative_path_is_made_absolute_against_the_current_folder() {
        let made = absolute(Path::new("fixtures/out/basic"));
        assert!(made.is_absolute());
        assert!(made.ends_with(Path::new("fixtures").join("out").join("basic")));
        let cwd = std::env::current_dir().expect("a current folder");
        assert!(made.starts_with(cwd));
    }

    #[test]
    fn an_absolute_path_is_kept() {
        let path = std::env::temp_dir().join("store.rl");
        assert_eq!(absolute(&path), path);
    }
}
