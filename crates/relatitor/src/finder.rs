//! Finder delivers batches of absolute file URLs, including during launch. The
//! handler decodes them to paths and queues them as [`OpenRequests`] for the
//! main window; which paths are stores to open is the core's rule
//! ([`is_document_store`]).

use std::cell::Cell;
use std::path::{Path, PathBuf};

use gpui::Application;
use relatitor_core::shell::is_document_store;
use url::Url;

use crate::open_requests::{self, OpenRequests};

/// Registers for Finder's requests. AppKit can deliver documents before the
/// launch closure runs, so this is called before it.
pub(crate) fn register(app: &Application) -> OpenRequests {
    let (enqueue, requests) = channel();
    app.on_open_urls(enqueue);
    requests
}

/// The delegate can run while GPUI already borrows the app. Only decode and
/// enqueue here; a batch that comes after the window has closed has no one to
/// receive it and is dropped.
pub(crate) fn channel() -> (impl Fn(Vec<String>), OpenRequests) {
    let (sender, requests) = open_requests::channel();
    let enqueue = move |urls: Vec<String>| {
        let _ = sender.unbounded_send(accepted_paths(&urls));
    };
    (enqueue, requests)
}

/// Why Finder's entry is not opened.
#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    /// Not a well-formed URL of a file on this Mac.
    NotLocalFile,
    /// A local path, but not a `.rl` file: a folder, or another kind of file.
    NotStoreFile,
}

/// The paths of `urls` to open, in order. The refused entries are counted in
/// the log, without their paths, so a refused open leaves a trace.
fn accepted_paths(urls: &[String]) -> Vec<PathBuf> {
    let (mut not_local, mut not_store) = (0, 0);
    let paths = urls
        .iter()
        .filter_map(|url| match store_path(url, Path::is_dir) {
            Ok(path) => Some(path),
            Err(Refusal::NotLocalFile) => {
                not_local += 1;
                None
            }
            Err(Refusal::NotStoreFile) => {
                not_store += 1;
                None
            }
        })
        .collect();
    if not_local + not_store > 0 {
        crate::log_file::notice(&format!(
            "finder: ignored {not_local} entries that are not local file URLs \
             and {not_store} that are not .rl files"
        ));
    }
    paths
}

fn store_path(raw: &str, is_dir: impl Fn(&Path) -> bool) -> Result<PathBuf, Refusal> {
    let path = file_url_path(raw)?;
    if is_document_store(&path, is_dir) {
        Ok(path)
    } else {
        Err(Refusal::NotStoreFile)
    }
}

/// The local path of a well-formed `file:` URL, decoded once. A trailing slash
/// is how Finder names a folder, which is a local path but never a store file.
fn file_url_path(raw: &str) -> Result<PathBuf, Refusal> {
    // Reject inputs the URL parser would repair, including bad % escapes
    // and file:relative.rl. Finder sends absolute URLs with escaped paths.
    let malformed = Cell::new(false);
    let url = Url::options()
        .syntax_violation_callback(Some(&|_| malformed.set(true)))
        .parse(raw)
        .map_err(|_| Refusal::NotLocalFile)?;
    if malformed.get()
        || url.scheme() != "file"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Refusal::NotLocalFile);
    }
    // On macOS to_file_path rejects remote hosts and decodes exactly once.
    // A missing or unreadable file still belongs to the normal open flow.
    let path = url.to_file_path().map_err(|()| Refusal::NotLocalFile)?;
    if url.path().ends_with('/') {
        return Err(Refusal::NotStoreFile);
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_folders(_: &Path) -> bool {
        false
    }

    #[test]
    fn local_file_urls_decode_once() {
        assert_eq!(
            store_path("file:///tmp/Caf%C3%A9%20%231%20+%2050%25.RL", no_folders),
            Ok(PathBuf::from("/tmp/Café #1 + 50%.RL"))
        );
        assert_eq!(
            store_path("file://localhost/tmp/keep%2520this.rl", no_folders),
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
                store_path(raw, no_folders),
                Err(Refusal::NotLocalFile),
                "{raw}"
            );
        }
    }

    #[test]
    fn a_local_path_that_is_not_a_rl_file_is_refused() {
        for raw in [
            "file:///tmp/bad%00.rl",
            "file:///tmp/photo.jpg",
            "file:///tmp/folder.rl/",
        ] {
            assert_eq!(
                store_path(raw, no_folders),
                Err(Refusal::NotStoreFile),
                "{raw}"
            );
        }
        let folder = |path: &Path| path == Path::new("/tmp/folder.rl");
        assert_eq!(
            store_path("file:///tmp/folder.rl", folder),
            Err(Refusal::NotStoreFile)
        );
    }

    #[test]
    fn a_batch_keeps_its_accepted_paths_in_order() {
        let urls = [
            "file:///tmp/second.rl",
            "file://remote/skip.rl",
            "file:///tmp/skip.txt",
            "file:///tmp/third.rl",
        ]
        .map(String::from);
        assert_eq!(
            accepted_paths(&urls),
            [
                PathBuf::from("/tmp/second.rl"),
                PathBuf::from("/tmp/third.rl")
            ]
        );
    }
}
