//! A bounded set of short-lived read-only sessions. Each worker owns its
//! session and publishes one result before taking the next queued target.
//! Dropping the owner requests cancellation without joining on a UI thread.

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::thread;

use super::{
    Row, Status, context,
    discover::{canonical, is_settings},
    writers::Writers,
};
use crate::across::MAX_READERS;
use crate::engine::RelateEngine;
use crate::session::{CancelToken, Location, Pending, Session, SessionError};
use crate::store::{FileId, Fingerprint, handle_id};

/// Test-only seam: every canonical path a Fleet read opened a snapshot of
/// in this process, so a test can check that a store is read once.
#[cfg(test)]
pub(super) static OPENED: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());

/// Capture this from the reviewed row, never from a fresh lookup by path.
#[derive(Clone, Debug)]
pub(super) struct Source {
    pub path: PathBuf,
    pub file_id: Option<FileId>,
}

impl From<&Row> for Source {
    fn from(row: &Row) -> Self {
        Self {
            path: row.path.clone(),
            file_id: row.context.file_id(),
        }
    }
}

impl Source {
    /// Only the root file or directory matters here. A new checkpoint on
    /// the same store is valid for Compare and Query across.
    pub(super) fn verify(&self) -> Result<(), SessionError> {
        let expected = self.file_id.ok_or_else(context::changed)?;
        let current = Fingerprint::single(&self.path).map_err(|_| context::changed())?;
        if current.file_id() != expected {
            return Err(context::changed());
        }
        Ok(())
    }
}

fn selected((i, row): (usize, &Row)) -> (usize, Source, bool) {
    (i, Source::from(row), row.status == Status::WriterActive)
}

pub(super) enum Event<T> {
    Started(usize),
    Done(usize, Result<T, SessionError>),
}

pub(super) struct Reads<T> {
    cancel: CancelToken,
    updates: mpsc::Receiver<Event<T>>,
}

impl<T> Drop for Reads<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[cfg(test)]
impl<T> Reads<T> {
    pub(super) fn from_updates(updates: mpsc::Receiver<Event<T>>) -> Self {
        Self {
            cancel: CancelToken::new(),
            updates,
        }
    }
}

impl<T: Send + 'static> Reads<T> {
    pub fn start(
        rows: &[Row],
        settings: Option<&Path>,
        run: impl Fn(&Session) -> Pending<T> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::reviewed_jobs(rows, settings, move |_, session, cancel| {
            wait(run(session), cancel)
        })
    }

    /// Verify each selected file before opening it and again before
    /// publishing its result. A worker may run several jobs in one snapshot.
    pub fn reviewed_jobs(
        rows: &[Row],
        settings: Option<&Path>,
        run: impl Fn(usize, &Session, &CancelToken) -> Result<T, SessionError> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::reviewed_rows(rows.iter().enumerate(), settings, run)
    }

    /// Preserve the original index when the caller skips duplicate sources.
    pub(super) fn reviewed_rows<'a>(
        rows: impl IntoIterator<Item = (usize, &'a Row)>,
        settings: Option<&Path>,
        run: impl Fn(usize, &Session, &CancelToken) -> Result<T, SessionError> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::launch(
            rows.into_iter().map(selected),
            settings,
            |_, source| source.verify(),
            run,
        )
    }

    /// Explicit retries and reviewed mappings check the current lease on the worker.
    pub fn fresh(
        sources: impl IntoIterator<Item = (usize, Source)>,
        settings: Option<&Path>,
        run: impl Fn(usize, &Session) -> Pending<T> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::launch(
            sources.into_iter().map(|(i, source)| (i, source, false)),
            settings,
            |_, source| source.verify(),
            move |index, session, cancel| wait(run(index, session), cancel),
        )
    }

    /// Check the frozen observation on the worker, including time spent
    /// waiting in the queue. Recheck after closing the snapshot.
    pub fn start_verified(
        rows: &[Row],
        settings: Option<&Path>,
        verify: impl Fn(usize) -> Result<(), SessionError> + Send + Sync + 'static,
        run: impl Fn(usize, &Session) -> Pending<T> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::start_jobs(rows, settings, verify, move |index, session, cancel| {
            wait(run(index, session), cancel)
        })
    }

    /// A worker can chain several pending reads in its own snapshot.
    pub fn start_jobs(
        rows: &[Row],
        settings: Option<&Path>,
        verify: impl Fn(usize) -> Result<(), SessionError> + Send + Sync + 'static,
        run: impl Fn(usize, &Session, &CancelToken) -> Result<T, SessionError> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::start_rows(rows.iter().enumerate(), settings, verify, run)
    }

    pub(super) fn start_rows<'a>(
        rows: impl IntoIterator<Item = (usize, &'a Row)>,
        settings: Option<&Path>,
        verify: impl Fn(usize) -> Result<(), SessionError> + Send + Sync + 'static,
        run: impl Fn(usize, &Session, &CancelToken) -> Result<T, SessionError> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::launch(
            rows.into_iter().map(selected),
            settings,
            move |index, _| verify(index),
            run,
        )
    }

    fn launch(
        sources: impl IntoIterator<Item = (usize, Source, bool)>,
        settings: Option<&Path>,
        verify: impl Fn(usize, &Source) -> Result<(), SessionError> + Send + Sync + 'static,
        run: impl Fn(usize, &Session, &CancelToken) -> Result<T, SessionError> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let (tx, updates) = mpsc::channel();
        let pool = Self {
            cancel: CancelToken::new(),
            updates,
        };
        let settings = settings.map(Path::to_owned);
        let mut queue = Vec::new();
        for (index, source, locked) in sources {
            if locked {
                let _ = tx.send(Event::Done(
                    index,
                    Err(SessionError::Locked { path: source.path }),
                ));
            } else {
                queue.push((index, source));
            }
        }
        let queue = Arc::new(queue);
        let next = Arc::new(AtomicUsize::new(0));
        let run = Arc::new(run);
        let verify = Arc::new(verify);
        for _ in 0..MAX_READERS.min(queue.len()) {
            let (queue, next, run, tx, cancel, settings) = (
                queue.clone(),
                next.clone(),
                run.clone(),
                tx.clone(),
                pool.cancel.clone(),
                settings.clone(),
            );
            let verify = verify.clone();
            thread::Builder::new()
                .name("relatitor-fleet-read".into())
                .spawn(move || {
                    while let Some((index, source)) =
                        queue.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        if cancel.is_cancelled() || tx.send(Event::Started(*index)).is_err() {
                            break;
                        }
                        let result = verify(*index, source).and_then(|()| {
                            let result = read(source, settings.as_deref(), &cancel, &|session| {
                                run(*index, session, &cancel)
                            })?;
                            verify(*index, source)?;
                            Ok(result)
                        });
                        if tx.send(Event::Done(*index, result)).is_err() {
                            break;
                        }
                    }
                })?;
        }
        Ok(pool)
    }

    /// Wait for the next store from a background task. Cancellation
    /// during a long snapshot open also returns control to the caller.
    pub fn wait(&self, cancel: &CancelToken) -> Result<Option<Event<T>>, SessionError> {
        use mpsc::RecvTimeoutError;
        loop {
            if cancel.is_cancelled() {
                return Err(SessionError::Cancelled);
            }
            match self
                .updates
                .recv_timeout(std::time::Duration::from_millis(25))
            {
                Ok(event) => return Ok(Some(event)),
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    pub fn take(&self) -> Result<Event<T>, mpsc::TryRecvError> {
        self.updates.try_recv()
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

fn read<T>(
    source: &Source,
    settings: Option<&Path>,
    cancel: &CancelToken,
    run: &impl Fn(&Session) -> Result<T, SessionError>,
) -> Result<T, SessionError> {
    // Registry rows are canonical. A symlink may have replaced a target
    // after selection. Never follow a changed path or read app settings.
    let path = source.path.as_path();
    let current = canonical(path);
    if !path.is_absolute() || current != path || is_settings(&current, settings) {
        return Err(SessionError::Unsupported {
            message: "This path is unavailable for fleet reads.".into(),
        });
    }
    if cancel.is_cancelled() {
        return Err(SessionError::Cancelled);
    }
    // A writer may have started while this store was in the queue.
    let active = Writers::read()
        .active(&current, current.is_file())
        .map_err(|err| SessionError::Io {
            message: format!("Could not check {} for a writer: {err}", current.display()),
        })?;
    if active {
        return Err(SessionError::Locked { path: current });
    }
    #[cfg(test)]
    OPENED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(current.clone());
    let session = Session::open_snapshot(&RelateEngine, &Location::Path(current))?;
    if cancel.is_cancelled() {
        return Err(SessionError::Cancelled);
    }
    // The session retained the file seen during open. A swap between the
    // preflight check and open must not run work against a different file.
    if !session.store().unbootstrapped_vault()
        && session
            .original_file()
            .is_none_or(|handle| Some(handle_id(&handle)) != source.file_id)
    {
        return Err(context::changed());
    }
    run(&session)
}

pub(super) fn wait<T>(pending: Pending<T>, cancel: &CancelToken) -> Result<T, SessionError> {
    let stop = pending.cancel_token();
    cancel.on_cancel(move || stop.cancel());
    pending.wait()
}
