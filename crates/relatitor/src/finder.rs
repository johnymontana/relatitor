//! Finder delivers batches of absolute file URLs, including during launch.

use std::cell::Cell;
use std::path::PathBuf;

use futures::{StreamExt as _, channel::mpsc};
use gpui::{Context, Window};
use relatitor_core::shell::is_store_file;
use url::Url;

use crate::shell::Shell;

pub(crate) type Requests = mpsc::UnboundedReceiver<Vec<String>>;

/// The delegate can run while GPUI already borrows the app. Only enqueue
/// here, ignoring delivery after the window has closed.
pub(crate) fn channel() -> (impl Fn(Vec<String>), Requests) {
    let (sender, requests) = mpsc::unbounded();
    let enqueue = move |urls| {
        let _ = sender.unbounded_send(urls);
    };
    (enqueue, requests)
}

/// One foreground task drains the launch requests and receives later ones.
pub(crate) fn listen(requests: Requests, window: &Window, cx: &mut Context<Shell>) {
    let task = cx.spawn_in(window, async move |this, cx| {
        dispatch(requests, |paths| {
            this.update_in(cx, |shell, window, cx| {
                cx.activate(true);
                window.activate_window();
                shell.open_paths(paths, cx);
            })
            .is_ok()
        })
        .await;
    });
    cx.on_release(move |_, _| drop(task)).detach();
}

async fn dispatch(mut requests: Requests, mut open: impl FnMut(Vec<PathBuf>) -> bool) {
    while let Some(urls) = requests.next().await {
        let paths: Vec<_> = urls.iter().filter_map(|url| store_path(url)).collect();
        if !paths.is_empty() && !open(paths) {
            break;
        }
    }
}

fn store_path(raw: &str) -> Option<PathBuf> {
    // Reject inputs the URL parser would repair, including bad % escapes
    // and file:relative.rl. Finder sends absolute URLs with escaped paths.
    let malformed = Cell::new(false);
    let url = Url::options()
        .syntax_violation_callback(Some(&|_| malformed.set(true)))
        .parse(raw)
        .ok()?;
    if malformed.get()
        || url.scheme() != "file"
        || url.path().ends_with('/')
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    // On macOS to_file_path rejects remote hosts and decodes exactly once.
    // A missing or unreadable file still belongs to the normal open flow.
    let path = url.to_file_path().ok()?;
    (is_store_file(&path) && !path.as_os_str().as_encoded_bytes().contains(&0) && !path.is_dir())
        .then_some(path)
}

#[cfg(test)]
mod tests {
    use futures::FutureExt as _;

    use super::*;

    #[test]
    fn local_file_urls_decode_once() {
        assert_eq!(
            store_path("file:///tmp/Caf%C3%A9%20%231%20+%2050%25.RL"),
            Some(PathBuf::from("/tmp/Café #1 + 50%.RL"))
        );
        assert_eq!(
            store_path("file://localhost/tmp/keep%2520this.rl"),
            Some(PathBuf::from("/tmp/keep%20this.rl"))
        );
    }

    #[test]
    fn only_well_formed_local_database_urls_are_accepted() {
        for raw in [
            "bad.rl",
            "file:relative.rl",
            "file:///tmp/bad%XX.rl",
            "file:///tmp/bad%00.rl",
            "file:///tmp/other.rl#fragment",
            "file:///tmp/other.rl?query",
            "file://server/tmp/other.rl",
            "https://localhost/tmp/other.rl",
            "file:///tmp/folder.rl/",
            "file:///tmp/photo.jpg",
        ] {
            assert_eq!(store_path(raw), None, "{raw}");
        }
    }

    #[test]
    fn two_launch_batches_and_one_later_batch_dispatch_once_in_order() {
        let (enqueue, requests) = channel();
        enqueue(vec!["file:///tmp/first.rl".into()]);
        enqueue(vec![
            "file:///tmp/second.rl".into(),
            "file://remote/skip.rl".into(),
            "file:///tmp/third.rl".into(),
        ]);

        let mut opened = Vec::new();
        let mut ready = Box::pin(dispatch(requests, |paths| {
            opened.push(paths);
            true
        }));
        assert!(ready.as_mut().now_or_never().is_none());
        enqueue(vec!["file:///tmp/last.rl".into()]);
        drop(enqueue);
        assert_eq!(ready.now_or_never(), Some(()));
        assert_eq!(
            opened,
            [
                vec![PathBuf::from("/tmp/first.rl")],
                vec![
                    PathBuf::from("/tmp/second.rl"),
                    PathBuf::from("/tmp/third.rl")
                ],
                vec![PathBuf::from("/tmp/last.rl")],
            ]
        );
    }
}
