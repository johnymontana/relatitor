//! Sessions: the one way the app opens a store and runs Cypher (issue #5).
//!
//! A [`Session`] holds one open store. Every store opens read-only by
//! default, as a [`SessionKind::Snapshot`]; a directory store can also follow
//! a writer live. Only edit mode takes the writer lease (ADR-0006).
//!
//! Statements run on the session's own thread, never on the caller's, so the
//! UI thread does not wait on the engine. [`Session::run`] and
//! [`Session::explain`] return a [`Pending`] at once; it can be polled,
//! waited on or cancelled. Statements on one session run one at a time, in
//! the order they were sent.
//!
//! A statement's values always travel as [`Params`]. No function here takes
//! a statement with values written into its text.
//!
//! ```
//! use relatitor_core::engine::RelateEngine;
//! use relatitor_core::result::Value;
//! use relatitor_core::session::{Location, Params, RunOptions, Session};
//!
//! let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
//! let params = Params::from([("n".to_owned(), Value::Integer(2))]);
//! let result = session
//!     .run("RETURN $n * 21 AS answer", params, RunOptions::default())
//!     .wait()
//!     .unwrap();
//! assert_eq!(result.rows, [[Value::Integer(42)]]);
//! ```

mod cancel;
mod error;
mod options;
mod store;

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

pub use cancel::CancelToken;
pub use error::{Rejection, SessionError};
pub use options::{Explained, Namespace, OpenConfig, Params, RunOptions, SessionKind};
pub use store::{Location, SnapshotFormat, Store, StoreForm};

use crate::engine::{Engine, EngineSession};
use crate::result::ResultSet;

/// One open store, and the thread its statements run on.
///
/// Dropping the session cancels the statement that is running, refuses the
/// ones still queued with [`SessionError::Closed`], and waits for the thread
/// to finish, so the store is released when `drop` returns.
pub struct Session {
    store: Store,
    kind: SessionKind,
    jobs: Option<Sender<Job>>,
    state: Arc<Mutex<WorkerState>>,
    worker: Option<JoinHandle<()>>,
}

impl Session {
    /// Opens a store read-only as a snapshot, the default (ADR-0006), with
    /// the ontology preview on (ADR-0035).
    pub fn open_snapshot(engine: &dyn Engine, location: &Location) -> Result<Self, SessionError> {
        Self::open(engine, location, OpenConfig::new(SessionKind::Snapshot))
    }

    /// Opens a store read-only, as a snapshot or following a writer live.
    ///
    /// The store is described first without a lock, so a store too new for
    /// the engine is reported with both versions before anything is loaded.
    /// Opening loads the store and can take a while for a large one; call it
    /// off the UI thread. A writer session is refused here: only edit mode
    /// opens one.
    pub fn open(
        engine: &dyn Engine,
        location: &Location,
        config: OpenConfig,
    ) -> Result<Self, SessionError> {
        if config.kind == SessionKind::Writer {
            return Err(SessionError::Unsupported {
                message: "only edit mode takes the writer lease (ADR-0006)".into(),
            });
        }
        Self::open_any(engine, location, config)
    }

    /// Opens a store holding its writer lease. For edit mode only (ADR-0006,
    /// ADR-0036), which comes in a later milestone.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn open_writer(
        engine: &dyn Engine,
        location: &Location,
        safe_mode: bool,
    ) -> Result<Self, SessionError> {
        let config = OpenConfig {
            safe_mode,
            ..OpenConfig::new(SessionKind::Writer)
        };
        Self::open_any(engine, location, config)
    }

    fn open_any(
        engine: &dyn Engine,
        location: &Location,
        config: OpenConfig,
    ) -> Result<Self, SessionError> {
        let store = engine.describe(location)?;
        let opened = engine.open(&store, config)?;
        let (jobs, inbox) = mpsc::channel();
        let state = Arc::new(Mutex::new(WorkerState::default()));
        let worker_state = Arc::clone(&state);
        let worker = std::thread::Builder::new()
            .name("relatitor-session".into())
            .spawn(move || work(opened, inbox, worker_state))
            .map_err(|err| SessionError::Engine {
                message: format!("the session thread could not start: {err}"),
            })?;
        Ok(Self {
            store,
            kind: config.kind,
            jobs: Some(jobs),
            state,
            worker: Some(worker),
        })
    }

    /// The store this session has open.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// How this session holds its store.
    pub fn kind(&self) -> SessionKind {
        self.kind
    }

    /// Runs `statement` with `params` on the session's thread and returns at
    /// once. The values in `params` are passed to the engine as parameters.
    pub fn run(
        &self,
        statement: impl Into<String>,
        params: Params,
        options: RunOptions,
    ) -> Pending<ResultSet> {
        let statement = statement.into();
        self.submit(move |engine, cancel| engine.run(&statement, &params, &options, cancel))
    }

    /// Plans `statement` on the session's thread without running it, and
    /// returns at once. The result holds the plan and the engine's
    /// notifications with their remedies. Safe mode is the session's current
    /// setting: the one the last statement ran with.
    pub fn explain(&self, statement: impl Into<String>, params: Params) -> Pending<Explained> {
        let statement = statement.into();
        self.submit(move |engine, _| engine.explain(&statement, &params))
    }

    fn submit<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut dyn EngineSession, &CancelToken) -> Result<T, SessionError>
        + Send
        + 'static,
    ) -> Pending<T> {
        let (reply, result) = mpsc::channel();
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let job = Job {
            cancel: cancel.clone(),
            work: Box::new(move |step| {
                let outcome = match step {
                    Step::Run(engine) => work(engine, &token),
                    Step::Skip(err) => Err(err),
                };
                // The caller may have dropped its `Pending`; that is fine.
                let _ = reply.send(outcome);
            }),
        };
        if let Some(jobs) = &self.jobs
            && let Err(mpsc::SendError(job)) = jobs.send(job)
        {
            (job.work)(Step::Skip(SessionError::Closed));
        }
        Pending {
            result,
            cancel,
            done: None,
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.closing = true;
            if let Some(running) = &state.running {
                running.cancel();
            }
        }
        self.jobs = None;
        if let Some(worker) = self.worker.take() {
            // A panic on the session thread has already been reported to the
            // statements it dropped, as `Closed`.
            let _ = worker.join();
        }
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("store", &self.store)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// A statement sent to a session: poll it, wait for it, or cancel it.
///
/// Dropping a `Pending` does not stop the statement; call
/// [`cancel`](Self::cancel) first if its result is no longer wanted.
#[derive(Debug)]
pub struct Pending<T> {
    result: Receiver<Result<T, SessionError>>,
    cancel: CancelToken,
    done: Option<Result<T, SessionError>>,
}

impl<T> Pending<T> {
    /// Asks the statement to stop. A statement still queued never runs; a
    /// running one stops where the engine next checks, and then its result is
    /// [`SessionError::Cancelled`].
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// A clone of the statement's cancel token, to keep beside a Stop button.
    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// Whether the result has arrived. Does not wait.
    pub fn is_done(&mut self) -> bool {
        self.poll(None);
        self.done.is_some()
    }

    /// The result if it has arrived, without waiting. Once taken, later
    /// calls return `None`.
    pub fn try_take(&mut self) -> Option<Result<T, SessionError>> {
        self.poll(None);
        self.done.take()
    }

    /// Waits up to `timeout` for the result. Returns `None` if it has not
    /// arrived by then.
    pub fn wait_timeout(&mut self, timeout: Duration) -> Option<Result<T, SessionError>> {
        self.poll(Some(timeout));
        self.done.take()
    }

    /// Waits for the result. Call it off the UI thread.
    pub fn wait(mut self) -> Result<T, SessionError> {
        if let Some(done) = self.done.take() {
            return done;
        }
        self.result.recv().unwrap_or(Err(SessionError::Closed))
    }

    fn poll(&mut self, timeout: Option<Duration>) {
        if self.done.is_some() {
            return;
        }
        let received = match timeout {
            None => match self.result.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(SessionError::Closed)),
            },
            Some(timeout) => match self.result.recv_timeout(timeout) {
                Ok(result) => Some(result),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(Err(SessionError::Closed)),
            },
        };
        self.done = received;
    }
}

/// What the session thread and the session share.
#[derive(Default)]
struct WorkerState {
    /// Set when the session is dropped: queued statements are refused.
    closing: bool,
    /// The cancel token of the statement that is running.
    running: Option<CancelToken>,
}

struct Job {
    cancel: CancelToken,
    work: Box<dyn FnOnce(Step<'_>) + Send>,
}

enum Step<'a> {
    Run(&'a mut dyn EngineSession),
    Skip(SessionError),
}

/// The session thread: runs each statement in turn until the session closes,
/// then drops the engine session, which releases the store.
fn work(mut engine: Box<dyn EngineSession>, inbox: Receiver<Job>, state: Arc<Mutex<WorkerState>>) {
    for job in inbox {
        {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            let skip = if state.closing {
                Some(SessionError::Closed)
            } else if job.cancel.is_cancelled() {
                Some(SessionError::Cancelled)
            } else {
                None
            };
            if let Some(err) = skip {
                drop(state);
                (job.work)(Step::Skip(err));
                continue;
            }
            state.running = Some(job.cancel.clone());
        }
        (job.work)(Step::Run(engine.as_mut()));
        state.lock().unwrap_or_else(PoisonError::into_inner).running = None;
    }
    drop(engine);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RelateEngine;
    use crate::result::Value;

    #[test]
    fn sessions_and_pending_results_can_move_between_threads() {
        fn send_sync<T: Send + Sync>() {}
        fn send<T: Send>() {}
        send_sync::<Session>();
        send_sync::<CancelToken>();
        send::<Pending<ResultSet>>();
        send::<Pending<Explained>>();
    }

    #[test]
    fn a_writer_is_refused_outside_edit_mode() {
        let err = Session::open(
            &RelateEngine,
            &Location::Memory,
            OpenConfig::new(SessionKind::Writer),
        )
        .unwrap_err();
        assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    }

    #[test]
    fn the_writer_kind_writes() {
        let session = Session::open_writer(&RelateEngine, &Location::Memory, false).unwrap();
        assert_eq!(session.kind(), SessionKind::Writer);
        session
            .run(
                "CREATE (:Thing {name: $name})",
                Params::from([("name".to_owned(), Value::String("a".into()))]),
                RunOptions::unguarded(),
            )
            .wait()
            .unwrap();
        let count = session
            .run(
                "MATCH (t:Thing) RETURN count(t) AS n",
                Params::new(),
                RunOptions::unguarded(),
            )
            .wait()
            .unwrap();
        assert_eq!(count.rows, [[Value::Integer(1)]]);
    }

    #[test]
    fn a_writer_cannot_change_safe_mode() {
        let session = Session::open_writer(&RelateEngine, &Location::Memory, true).unwrap();
        let err = session
            .run("RETURN 1 AS one", Params::new(), RunOptions::unguarded())
            .wait()
            .unwrap_err();
        assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    }
}
