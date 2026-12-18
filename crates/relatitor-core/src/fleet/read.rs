//! A bounded set of short-lived read-only sessions. Each worker owns its
//! session and publishes one result before taking the next queued target.
//! Dropping the owner requests cancellation without joining on a UI thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::thread;

use super::{
    Row, Status,
    discover::{canonical, is_settings},
    writers::Writers,
};
use crate::engine::RelateEngine;
use crate::session::{CancelToken, Location, Pending, Session, SessionError};

const MAX_READERS: usize = 3;

/// Snapshots opened per canonical path by Fleet reads in this process.
static OPENED: Mutex<Option<HashMap<PathBuf, usize>>> = Mutex::new(None);

/// How many Fleet reads have opened a snapshot of `path` (canonical) in this
/// process: lets a test check that a store is read once.
#[doc(hidden)]
pub fn snapshots_opened(path: &Path) -> usize {
    let opened = OPENED.lock().unwrap_or_else(PoisonError::into_inner);
    opened
        .as_ref()
        .and_then(|o| o.get(path))
        .copied()
        .unwrap_or(0)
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
        Self::start_rows(
            rows.iter().enumerate(),
            settings,
            |_| Ok(()),
            move |_, session, cancel| wait(run(session), cancel),
        )
    }

    /// Explicit retries and reviewed mappings check the current lease on the worker.
    pub fn fresh<'a>(
        paths: impl IntoIterator<Item = (usize, &'a Path)>,
        settings: Option<&Path>,
        run: impl Fn(usize, &Session) -> Pending<T> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::launch(
            paths.into_iter().map(|(i, p)| (i, p, false)),
            settings,
            |_| Ok(()),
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
            rows.into_iter()
                .map(|(i, r)| (i, r.path.as_path(), r.status == Status::WriterActive)),
            settings,
            verify,
            run,
        )
    }

    fn launch<'a>(
        paths: impl IntoIterator<Item = (usize, &'a Path, bool)>,
        settings: Option<&Path>,
        verify: impl Fn(usize) -> Result<(), SessionError> + Send + Sync + 'static,
        run: impl Fn(usize, &Session, &CancelToken) -> Result<T, SessionError> + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let (tx, updates) = mpsc::channel();
        let pool = Self {
            cancel: CancelToken::new(),
            updates,
        };
        let settings = settings.map(Path::to_owned);
        let mut queue = Vec::new();
        for (index, path, locked) in paths {
            if locked {
                let _ = tx.send(Event::Done(
                    index,
                    Err(SessionError::Locked {
                        path: path.to_owned(),
                    }),
                ));
            } else {
                queue.push((index, path.to_owned()));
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
                    while let Some((index, path)) = queue.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        if cancel.is_cancelled() || tx.send(Event::Started(*index)).is_err() {
                            break;
                        }
                        let result = verify(*index).and_then(|()| {
                            let result = read(path, settings.as_deref(), &cancel, &|session| {
                                run(*index, session, &cancel)
                            })?;
                            verify(*index)?;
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
    path: &Path,
    settings: Option<&Path>,
    cancel: &CancelToken,
    run: &impl Fn(&Session) -> Result<T, SessionError>,
) -> Result<T, SessionError> {
    // Registry rows are canonical. A symlink may have replaced a target
    // after selection. Never follow a changed path or read app settings.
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
    if Writers::read()
        .active(&current, current.is_file())
        .unwrap_or(false)
    {
        return Err(SessionError::Locked { path: current });
    }
    *OPENED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_default()
        .entry(current.clone())
        .or_default() += 1;
    let session = Session::open_snapshot(&RelateEngine, &Location::Path(current))?;
    if cancel.is_cancelled() {
        return Err(SessionError::Cancelled);
    }
    run(&session)
}

pub(super) fn wait<T>(pending: Pending<T>, cancel: &CancelToken) -> Result<T, SessionError> {
    let stop = pending.cancel_token();
    cancel.on_cancel(move || stop.cancel());
    pending.wait()
}
