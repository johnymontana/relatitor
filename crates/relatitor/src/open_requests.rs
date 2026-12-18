//! Stores the system asks the running app to open, in batches, including during
//! launch: Finder on macOS ([`crate::finder`]). Other platforms send none yet.
//! [`OpenRequests::from_system`] is where each platform's source is chosen.

use std::path::PathBuf;

use futures::{StreamExt as _, channel::mpsc};
use gpui::{Application, Context, Window};

use crate::shell::Shell;

/// Where a platform sends each batch of paths to open.
pub(crate) type Sender = mpsc::UnboundedSender<Vec<PathBuf>>;

/// The batches of paths the system asks the main window to open.
pub(crate) struct OpenRequests(mpsc::UnboundedReceiver<Vec<PathBuf>>);

/// A sender for the platform's handler and the requests for the main window.
pub(crate) fn channel() -> (Sender, OpenRequests) {
    let (sender, requests) = mpsc::unbounded();
    (sender, OpenRequests(requests))
}

/// Whether the main window still takes requests after one batch.
#[derive(Debug, PartialEq, Eq)]
enum Delivery {
    Opened,
    WindowGone,
}

impl OpenRequests {
    /// Finder's requests. Registered before the launch closure runs, because
    /// AppKit can deliver documents before it.
    #[cfg(target_os = "macos")]
    pub(crate) fn from_system(app: &Application) -> Self {
        crate::finder::register(app)
    }

    /// No requests: no other platform sends any yet.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn from_system(_app: &Application) -> Self {
        Self::none()
    }

    /// Requests that never come, for a platform that sends none.
    pub(crate) fn none() -> Self {
        channel().1
    }

    /// One foreground task drains the launch requests and receives later ones,
    /// bringing the app and the window forward for each batch.
    pub(crate) fn listen(self, window: &Window, cx: &mut Context<Shell>) {
        let task = cx.spawn_in(window, async move |this, cx| {
            self.dispatch(|paths| {
                match this.update_in(cx, |shell, window, cx| {
                    cx.activate(true);
                    window.activate_window();
                    shell.open_paths(paths, cx);
                }) {
                    Ok(()) => Delivery::Opened,
                    Err(_) => Delivery::WindowGone,
                }
            })
            .await;
        });
        cx.on_release(move |_, _| drop(task)).detach();
    }

    /// Hands each non-empty batch to `open`, in order, until the requests end
    /// or the window has gone.
    async fn dispatch(mut self, mut open: impl FnMut(Vec<PathBuf>) -> Delivery) {
        while let Some(paths) = self.0.next().await {
            if !paths.is_empty() && open(paths) == Delivery::WindowGone {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::FutureExt as _;

    use super::*;

    #[test]
    fn launch_batches_and_a_later_batch_dispatch_once_in_order() {
        let (sender, requests) = channel();
        let batch = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        sender.unbounded_send(batch(&["/tmp/first.rl"])).unwrap();
        sender.unbounded_send(Vec::new()).unwrap();
        sender
            .unbounded_send(batch(&["/tmp/second.rl", "/tmp/third.rl"]))
            .unwrap();

        let mut opened = Vec::new();
        let mut ready = Box::pin(requests.dispatch(|paths| {
            opened.push(paths);
            Delivery::Opened
        }));
        assert!(ready.as_mut().now_or_never().is_none());
        sender.unbounded_send(batch(&["/tmp/last.rl"])).unwrap();
        drop(sender);
        assert_eq!(ready.now_or_never(), Some(()));
        assert_eq!(
            opened,
            [
                batch(&["/tmp/first.rl"]),
                batch(&["/tmp/second.rl", "/tmp/third.rl"]),
                batch(&["/tmp/last.rl"]),
            ]
        );
    }

    #[test]
    fn a_gone_window_stops_the_requests() {
        let (sender, requests) = channel();
        sender
            .unbounded_send(vec![PathBuf::from("/tmp/a.rl")])
            .unwrap();
        sender
            .unbounded_send(vec![PathBuf::from("/tmp/b.rl")])
            .unwrap();
        let mut calls = 0;
        let done = requests.dispatch(|_| {
            calls += 1;
            Delivery::WindowGone
        });
        assert_eq!(done.now_or_never(), Some(()));
        assert_eq!(calls, 1);
    }

    #[test]
    fn no_requests_end_at_once() {
        let done = OpenRequests::none().dispatch(|_| unreachable!());
        assert_eq!(done.now_or_never(), Some(()));
    }
}
