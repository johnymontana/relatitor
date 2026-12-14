//! One cancellable session job for the Vectors and Reader lenses.
use crate::shell::Shell;
use gpui::{Context, Task};
use relatitor_core::session::{CancelToken, Pending, SessionError};
use std::time::Duration;
/// A new property, filter, or selection retires its previous read, including
/// work queued behind another request on the same session.
pub(super) struct Job {
    pub(super) token: CancelToken,
    pub(super) _task: Task<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

impl Job {
    pub(super) fn start<T: Send + 'static>(
        mut pending: Pending<T>,
        cx: &mut Context<Shell>,
        done: impl FnOnce(&mut Shell, Result<T, SessionError>, &mut Context<Shell>) + 'static,
    ) -> Self {
        let token = pending.cancel_token();
        let task = cx.spawn(async move |this, cx| {
            loop {
                if let Some(result) = pending.try_take() {
                    this.update(cx, |shell, cx| {
                        done(shell, result, cx);
                        cx.notify();
                    })
                    .ok();
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        Self { token, _task: task }
    }
}
