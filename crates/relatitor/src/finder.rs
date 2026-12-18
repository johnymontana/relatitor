//! Finder delivers batches of absolute file URLs, including during launch. The
//! handler keeps the ones the core says are stores to open
//! ([`document_store`]) and queues them as [`OpenRequests`] for the main window.

use std::path::{Path, PathBuf};

use gpui::Application;
use relatitor_core::shell::{DocumentRefusal, document_store};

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

/// The paths of `urls` to open, in order. The refused entries are counted in
/// the log, without their paths, so a refused open leaves a trace.
fn accepted_paths(urls: &[String]) -> Vec<PathBuf> {
    let (paths, refused): (Vec<_>, Vec<_>) = urls
        .iter()
        .map(|url| document_store(url, Path::is_dir))
        .partition(Result::is_ok);
    if !refused.is_empty() {
        let not_local = refused
            .iter()
            .filter(|refusal| matches!(refusal, Err(DocumentRefusal::NotLocalFile)))
            .count();
        let not_store = refused.len() - not_local;
        crate::log_file::notice(&format!(
            "finder: ignored {not_local} entries that are not local file URLs \
             and {not_store} that are not .rl files"
        ));
    }
    paths.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
