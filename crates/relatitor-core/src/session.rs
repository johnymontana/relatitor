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
//! Safe mode is fixed when a store is opened (ADR-0048). The app leaves
//! [`RunOptions::safe_mode`] unset so a statement follows the session when
//! it runs, even if a change finished since the options were built (issue
//! #433). Only [`Session::set_safe_mode`] reopens the store in the app, and
//! the user is told the snapshot was refreshed. [`Session::snapshot_time`]
//! says when the store was last loaded.
//!
//! An explicit setting that differs from the session's reopens the store
//! first, unless the statement was sent while a `set_safe_mode` was queued
//! or running. Then it follows the session too (issue #419).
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
#[cfg(not(target_arch = "wasm32"))]
mod edit;
mod error;
mod options;
mod store;

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

pub use cancel::CancelToken;
#[cfg(not(target_arch = "wasm32"))]
pub use edit::EditRefusal;
pub use error::{Rejection, SessionError};
pub use options::{
    DEFAULT_TIMEOUT, Explained, LimitChoices, Namespace, OpenConfig, OpenLimit, OpenLimits, Params,
    RunOptions, SessionKind,
};
pub use store::{Location, SnapshotFormat, Store, StoreForm, is_bundle_path};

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
    /// Only an interactive editor has a reader to return to.
    #[cfg(not(target_arch = "wasm32"))]
    reader_kind: Option<SessionKind>,
    /// An open handle keeps the original file id from being recycled while
    /// switching a local reader to edit mode, including across symlinks.
    #[cfg(not(target_arch = "wasm32"))]
    reader_file: Option<Arc<same_file::Handle>>,
    ontology_preview: bool,
    jobs: Option<Sender<Job>>,
    state: Arc<Mutex<WorkerState>>,
    /// Opening limits, safe mode and load time as the session thread last saw them.
    info: Arc<Mutex<SessionInfo>>,
    /// How many [`Session::set_safe_mode`] calls the session thread has not
    /// finished. While it is above zero, statements sent follow the session's
    /// safe mode (issue #419).
    changes: Arc<Mutex<usize>>,
    worker: Option<JoinHandle<()>>,
    #[cfg(target_arch = "wasm32")]
    on_worker: Mutex<Box<dyn EngineSession>>,
}

/// What the session thread last saw of its store: refreshed after every
/// statement, so an implicit reopen shows here too.
#[derive(Debug, Clone, Copy)]
struct SessionInfo {
    limits: Option<OpenLimits>,
    safe_mode: bool,
    loaded_at: SystemTime,
}

impl SessionInfo {
    fn of(engine: &dyn EngineSession) -> Self {
        Self {
            limits: engine.open_limits(),
            safe_mode: engine.safe_mode(),
            loaded_at: engine.loaded_at(),
        }
    }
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
        log::trace!(target: "relatitor_core::session::open", "Opening {:?} session", config.kind);
        Self::open_any(engine, location, config)
    }

    /// Opens an existing store for an internal write (settings, ontology).
    /// The interactive editor instead takes a restricted grant via
    /// [`Self::enter_edit`].
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn open_writer(
        engine: &dyn Engine,
        location: &Location,
        safe_mode: bool,
    ) -> Result<Self, SessionError> {
        let config = OpenConfig::granted_writer().with_safe_mode(safe_mode);
        Self::open_existing_writer(engine, location, config)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_existing_writer(
        engine: &dyn Engine,
        location: &Location,
        config: OpenConfig,
    ) -> Result<Self, SessionError> {
        let store = engine.describe(location)?;
        if store.unbootstrapped_vault() {
            return Err(SessionError::Unsupported {
                message: Store::VAULT_READ_ONLY.into(),
            });
        }
        // The engine can describe an ordinary folder or a collection of
        // Markdown notes without a manifest. Opening either as a writer
        // bootstraps a new database. Only edit an existing one. A bundle
        // already has its own header even before its first snapshot.
        if let Location::Path(path) = location
            && store.form != StoreForm::Bundle
            && store.snapshot_format.is_none()
        {
            return Err(SessionError::NotFound { path: path.clone() });
        }
        Self::start(engine, store, config)
    }

    /// Creates a store that does not exist yet and opens it holding its
    /// writer lease: a single `.rl` file, or a directory for any other path.
    /// [`Session::open_writer`] describes the store first, which fails for a
    /// missing path; the engine creates it when it opens it for writing. For
    /// a composed graph and new test stores. Fails when something is already
    /// at `path`: see [`Session::open_or_create_writer`].
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn create_writer(
        engine: &dyn Engine,
        path: &std::path::Path,
        safe_mode: bool,
    ) -> Result<Self, SessionError> {
        if path.exists() {
            return Err(SessionError::Io {
                message: format!("{} already exists.", path.display()),
            });
        }
        let store = Store {
            location: Location::path(path),
            form: if store::is_bundle_path(path) {
                StoreForm::Bundle
            } else {
                StoreForm::Directory
            },
            snapshot_format: None,
            format_version: None,
            bundle_version: None,
            engine_version: engine.version().to_owned(),
        };
        let config = OpenConfig::granted_writer().with_safe_mode(safe_mode);
        Self::start(engine, store, config)
    }

    /// The store at `path` with its writer lease, created when it is missing:
    /// for the settings store (ADR-0051).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn open_or_create_writer(
        engine: &dyn Engine,
        path: &std::path::Path,
        safe_mode: bool,
    ) -> Result<Self, SessionError> {
        if path.exists() {
            Self::open_writer(engine, &Location::path(path), safe_mode)
        } else {
            Self::create_writer(engine, path, safe_mode)
        }
    }

    fn open_any(
        engine: &dyn Engine,
        location: &Location,
        config: OpenConfig,
    ) -> Result<Self, SessionError> {
        let store = engine.describe(location)?;
        Self::start(engine, store, config)
    }

    fn start(engine: &dyn Engine, store: Store, config: OpenConfig) -> Result<Self, SessionError> {
        #[cfg(not(target_arch = "wasm32"))]
        let reader_file = store
            .location
            .as_path()
            .filter(|_| {
                config.kind.is_read_only()
                    && !store.unbootstrapped_vault()
                    && matches!(
                        store.form,
                        StoreForm::Directory | StoreForm::Bundle | StoreForm::MarkdownVault
                    )
            })
            .and_then(|path| same_file::Handle::from_path(path).ok())
            .map(Arc::new);
        let opened = engine.open(&store, config)?;
        let info = Arc::new(Mutex::new(SessionInfo::of(opened.as_ref())));
        #[cfg(not(target_arch = "wasm32"))]
        let (jobs, inbox) = mpsc::channel();
        let state = Arc::new(Mutex::new(WorkerState::default()));
        #[cfg(not(target_arch = "wasm32"))]
        let worker_state = Arc::clone(&state);
        #[cfg(not(target_arch = "wasm32"))]
        let worker = std::thread::Builder::new()
            .name("relatitor-session".into())
            .spawn(move || work(opened, inbox, worker_state))
            .map_err(|err| SessionError::Engine {
                message: format!("the session thread could not start: {err}"),
            })?;
        Ok(Self {
            store,
            kind: config.kind,
            #[cfg(not(target_arch = "wasm32"))]
            reader_kind: None,
            #[cfg(not(target_arch = "wasm32"))]
            reader_file,
            ontology_preview: config.ontology_preview,
            #[cfg(not(target_arch = "wasm32"))]
            jobs: Some(jobs),
            #[cfg(target_arch = "wasm32")]
            jobs: None,
            state,
            info,
            changes: Arc::new(Mutex::new(0)),
            #[cfg(not(target_arch = "wasm32"))]
            worker: Some(worker),
            #[cfg(target_arch = "wasm32")]
            worker: None,
            #[cfg(target_arch = "wasm32")]
            on_worker: Mutex::new(opened),
        })
    }

    /// Stable for this session only. A multi-step job such as Ask can tell
    /// if the workspace replaced its session between calls, even in memory.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn worker_id(&self) -> std::thread::ThreadId {
        self.worker
            .as_ref()
            .expect("a live session has a worker")
            .thread()
            .id()
    }

    /// The store this session has open.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// How this session holds its store.
    pub fn kind(&self) -> SessionKind {
        self.kind
    }

    /// Whether the app requested the ontology preview. The engine may
    /// additionally enable features from the store or its environment.
    pub fn ontology_preview(&self) -> bool {
        self.ontology_preview
    }

    /// The current handle's limits, refreshed on a successful reopen.
    pub fn open_limits(&self) -> Option<OpenLimits> {
        self.info().limits
    }

    /// The values to carry across mode switches, without freezing inherited limits.
    pub fn limit_choices(&self) -> LimitChoices {
        self.open_limits().map(|v| v.choices).unwrap_or_default()
    }

    /// Reopen on the session thread, preserving the old reader if opening fails.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_limits(&self, limits: LimitChoices) -> Pending<SystemTime> {
        self.submit(move |engine, _| {
            engine.set_limits(limits)?;
            Ok(engine.loaded_at())
        })
    }

    /// Whether safe mode is on for the store as it is open now. Leave
    /// [`RunOptions::safe_mode`] unset to follow the session at execution.
    pub fn safe_mode(&self) -> bool {
        self.info().safe_mode
    }

    /// When the store was last loaded: when the session opened it, or opened
    /// it again for a change of safe mode. A snapshot holds the store as it
    /// was then.
    pub fn snapshot_time(&self) -> SystemTime {
        self.info().loaded_at
    }

    /// Turns safe mode on or off by opening the store again on the session's
    /// thread, and returns at once. For a snapshot this loads the store as it
    /// is now; the result is the new load time. It runs after the statements
    /// already sent. A store in memory and a writer refuse it with
    /// [`SessionError::Unsupported`] (ADR-0048).
    ///
    /// Statements sent after it, until it has finished, run with the safe
    /// mode the session has when they run, not the one in their options (see
    /// the module notes).
    pub fn set_safe_mode(&self, on: bool) -> Pending<SystemTime> {
        let change = ChangeInFlight::new(Arc::clone(&self.changes));
        let info = Arc::clone(&self.info);
        self.submit(move |engine, _| {
            let outcome = engine.reopen(on).map(|()| engine.loaded_at());
            // Before the change counts as finished, so that a caller that
            // sees no change in flight also sees the new safe mode.
            *info.lock().unwrap_or_else(PoisonError::into_inner) = SessionInfo::of(engine);
            drop(change);
            outcome
        })
    }

    /// Whether a [`Session::set_safe_mode`] is queued or running.
    fn changing_safe_mode(&self) -> bool {
        *self.changes.lock().unwrap_or_else(PoisonError::into_inner) > 0
    }

    fn info(&self) -> SessionInfo {
        *self.info.lock().unwrap_or_else(PoisonError::into_inner)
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
    /// setting: the one the last statement ran with. The statement is
    /// planned in the data namespace; [`explain_in`](Self::explain_in) names
    /// another.
    pub fn explain(&self, statement: impl Into<String>, params: Params) -> Pending<Explained> {
        self.explain_in(statement, params, Namespace::Data)
    }

    /// Plans `statement` as [`explain`](Self::explain) does, in `namespace`:
    /// the namespace a run with the same options would use, so Run and
    /// Explain agree on which labels exist.
    pub fn explain_in(
        &self,
        statement: impl Into<String>,
        params: Params,
        namespace: Namespace,
    ) -> Pending<Explained> {
        let statement = statement.into();
        self.submit(move |engine, _| engine.explain(&statement, &params, namespace))
    }

    /// Runs `statements` in one transaction on the session's thread and
    /// returns at once: all are committed, or none is. A read-only session
    /// refuses it with [`SessionError::Unsupported`]. Crate-private: only the
    /// settings store writes outside edit mode (ADR-0051).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn run_in_transaction(
        &self,
        statements: Vec<(String, Params)>,
        options: RunOptions,
    ) -> Pending<()> {
        if self.kind.is_read_only() {
            let (reply, result) = mpsc::channel();
            let _ = reply.send(Err(SessionError::Unsupported {
                message: "a transaction that writes needs a writer session".into(),
            }));
            return Pending {
                result,
                cancel: CancelToken::new(),
                done: None,
            };
        }
        self.submit(move |engine, _| engine.run_in_transaction(&statements, &options))
    }

    pub(crate) fn submit<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut dyn EngineSession, &CancelToken) -> Result<T, SessionError>
        + Send
        + 'static,
    ) -> Pending<T> {
        let (reply, result) = mpsc::channel();
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let info = Arc::clone(&self.info);
        // Sent behind a change of safe mode: the safe mode in its options was
        // read before the change, so it runs with the session's (issue #419).
        let follow = self.changing_safe_mode();
        let job = Job {
            cancel: cancel.clone(),
            work: Box::new(move |step| {
                let outcome = match step {
                    Step::Run(engine) => {
                        let outcome = if follow {
                            work(&mut FollowSafeMode(&mut *engine), &token)
                        } else {
                            work(&mut *engine, &token)
                        };
                        // Before the reply, so a caller that waited sees the
                        // store as the statement left it.
                        *info.lock().unwrap_or_else(PoisonError::into_inner) =
                            SessionInfo::of(engine);
                        outcome
                    }
                    Step::Skip(err) => {
                        // Before the reply, so what the work held (a change
                        // of safe mode in flight) is over when the caller
                        // sees it.
                        drop(work);
                        Err(err)
                    }
                };
                // The caller may have dropped its `Pending`; that is fine.
                let _ = reply.send(outcome);
            }),
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(jobs) = &self.jobs
            && let Err(mpsc::SendError(job)) = jobs.send(job)
        {
            (job.work)(Step::Skip(SessionError::Closed));
        }
        // The browser already queues requests on one dedicated worker.
        // Run here so Pending has its reply before a caller can block.
        #[cfg(target_arch = "wasm32")]
        {
            let mut engine = self
                .on_worker
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if job.cancel.is_cancelled() {
                (job.work)(Step::Skip(SessionError::Cancelled));
            } else {
                (job.work)(Step::Run(engine.as_mut()));
            }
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

/// One [`Session::set_safe_mode`] the session thread has not finished:
/// counted while it lives. It is dropped when the change has run, or with
/// the job when the job is skipped or never sent.
struct ChangeInFlight(Arc<Mutex<usize>>);

impl ChangeInFlight {
    fn new(changes: Arc<Mutex<usize>>) -> Self {
        *changes.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Self(changes)
    }
}

impl Drop for ChangeInFlight {
    fn drop(&mut self) {
        let mut changes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *changes = changes.saturating_sub(1);
    }
}

/// The engine session as a statement sent behind a change of safe mode sees
/// it: every option's safe mode is replaced by the one the store is open with
/// now, so the statement never opens the store again (issue #419).
struct FollowSafeMode<'a>(&'a mut dyn EngineSession);

impl FollowSafeMode<'_> {
    fn options(&self, options: &RunOptions) -> RunOptions {
        RunOptions {
            safe_mode: Some(self.0.safe_mode()),
            ..*options
        }
    }
}

impl EngineSession for FollowSafeMode<'_> {
    fn open_limits(&self) -> Option<OpenLimits> {
        self.0.open_limits()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn set_limits(&mut self, limits: LimitChoices) -> Result<(), SessionError> {
        self.0.set_limits(limits)
    }

    fn safe_mode(&self) -> bool {
        self.0.safe_mode()
    }

    fn loaded_at(&self) -> SystemTime {
        self.0.loaded_at()
    }

    fn reopen(&mut self, safe_mode: bool) -> Result<(), SessionError> {
        self.0.reopen(safe_mode)
    }

    fn run(
        &mut self,
        statement: &str,
        params: &Params,
        options: &RunOptions,
        cancel: &CancelToken,
    ) -> Result<ResultSet, SessionError> {
        let options = self.options(options);
        self.0.run(statement, params, &options, cancel)
    }

    fn explain(
        &mut self,
        statement: &str,
        params: &Params,
        namespace: Namespace,
    ) -> Result<Explained, SessionError> {
        self.0.explain(statement, params, namespace)
    }

    fn begin_write(
        &mut self,
        options: &RunOptions,
        checkpoint: bool,
        cancel: &CancelToken,
    ) -> Result<Box<dyn crate::engine::WriteTransaction + '_>, SessionError> {
        let options = self.options(options);
        self.0.begin_write(&options, checkpoint, cancel)
    }

    fn run_in_transaction(
        &mut self,
        statements: &[(String, Params)],
        options: &RunOptions,
    ) -> Result<(), SessionError> {
        let options = self.options(options);
        self.0.run_in_transaction(statements, &options)
    }

    fn begin_read(&mut self, options: &RunOptions) -> Result<bool, SessionError> {
        let options = self.options(options);
        self.0.begin_read(&options)
    }

    fn end_read(&mut self) {
        self.0.end_read();
    }
}

/// The session thread: runs each statement in turn until the session closes,
/// then drops the engine session, which releases the store.
#[cfg(not(target_arch = "wasm32"))]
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

    fn count_things(session: &Session) -> Value {
        session
            .run(
                "MATCH (t:Thing) RETURN count(t) AS n",
                Params::new(),
                RunOptions::unguarded(),
            )
            .wait()
            .unwrap()
            .rows[0][0]
            .clone()
    }

    #[test]
    fn an_editor_sees_committed_changes_but_queries_cannot_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.rl");
        drop(Session::create_writer(&RelateEngine, &path, false).unwrap());
        let reader = Session::open(
            &RelateEngine,
            &Location::path(&path),
            OpenConfig::new(SessionKind::Snapshot).with_safe_mode(false),
        )
        .unwrap();
        let editor = reader.enter_edit().unwrap();
        assert!(!editor.safe_mode());
        let create = "CREATE (:Thing)";
        editor.explain(create, Params::new()).wait().unwrap();
        for expected in 0..=1 {
            assert!(matches!(
                editor
                    .run(create, Params::new(), RunOptions::background())
                    .wait(),
                Err(SessionError::Rejected {
                    reason: Rejection::ReadOnly,
                    ..
                })
            ));
            assert_eq!(count_things(&editor), Value::Integer(expected));
            if expected == 0 {
                editor
                    .run_in_transaction(
                        vec![(create.into(), Params::new())],
                        RunOptions::background(),
                    )
                    .wait()
                    .unwrap();
            }
        }
        let reader = editor.leave_edit().unwrap();
        assert!(!reader.safe_mode());
        assert_eq!(count_things(&reader), Value::Integer(1));
    }

    #[test]
    fn a_transaction_commits_every_statement_or_none() {
        let session = Session::open_writer(&RelateEngine, &Location::Memory, false).unwrap();
        let create = |name: &str| {
            (
                "CREATE (:Thing {name: $name})".to_owned(),
                Params::from([("name".to_owned(), Value::String(name.into()))]),
            )
        };
        session
            .run_in_transaction(vec![create("a"), create("b")], RunOptions::unguarded())
            .wait()
            .unwrap();
        assert_eq!(count_things(&session), Value::Integer(2));

        let failing = ("RETURN 1 / 0 AS boom".to_owned(), Params::new());
        let err = session
            .run_in_transaction(vec![create("c"), failing], RunOptions::unguarded())
            .wait()
            .unwrap_err();
        assert!(!matches!(err, SessionError::Unsupported { .. }), "{err:?}");
        assert_eq!(count_things(&session), Value::Integer(2), "rolled back");
    }

    #[test]
    fn a_read_only_session_refuses_a_transaction() {
        let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
        let err = session
            .run_in_transaction(
                vec![("CREATE (:Thing)".to_owned(), Params::new())],
                RunOptions::unguarded(),
            )
            .wait()
            .unwrap_err();
        assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    }

    #[test]
    fn a_missing_bundle_is_created_by_its_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.rl");
        assert!(matches!(
            Session::open_writer(&RelateEngine, &Location::path(&path), false),
            Err(SessionError::NotFound { .. })
        ));
        let session = Session::create_writer(&RelateEngine, &path, false).unwrap();
        assert_eq!(session.kind(), SessionKind::Writer);
        session
            .run_in_transaction(
                vec![("CREATE (:Thing)".to_owned(), Params::new())],
                RunOptions::unguarded(),
            )
            .wait()
            .unwrap();
        drop(session);
        assert!(path.is_file());
        let snapshot = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
        assert_eq!(snapshot.store().form, StoreForm::Bundle);
        assert_eq!(count_things(&snapshot), Value::Integer(1));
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

    /// Holds the session thread until the returned sender is dropped or
    /// sent to, so that the jobs sent meanwhile queue behind it in a known
    /// order.
    fn hold(session: &Session) -> (mpsc::Sender<()>, Pending<()>) {
        let (release, gate) = mpsc::channel::<()>();
        let held = session.submit(move |_, _| {
            let _ = gate.recv();
            Ok(())
        });
        (release, held)
    }

    #[test]
    fn fleet_verifies_the_open_snapshot_and_editor_after_submission() {
        use crate::catalog::Owner;
        use crate::explore::lines::PathStep;
        use crate::fleet::clarification::{Draft, Mapping};
        use crate::fleet::references::{Issue, Origin};
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("selected.rl");
        let parked = dir.path().join("parked.rl");
        let source = dir.path().join("source.rl");
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect().unwrap().query(
            "CREATE (:Note {text:'Old', citation:'Other', excerpt:'Old'})-[:ABOUT]->(:Task {id:'T-42', title:'Keep'})",
        ).unwrap();
        drop(db);
        fs::copy(&path, &source).unwrap();
        let open = |path| Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
        let read = |session: &Session| {
            let result = session
                .run(
                    "MATCH (t:Task) RETURN t LIMIT 1",
                    Params::new(),
                    RunOptions::background(),
                )
                .wait()
                .unwrap();
            Origin::capture(session, None)
                .unwrap()
                .record(
                    Owner::Label("Task".into()),
                    result.rows[0][0].clone(),
                    &["id".into()],
                )
                .unwrap()
        };
        let session = open(&path);
        let draft = Draft {
            task: read(&session),
            citation: read(&open(&source))
                .citation("Source", "title", 0..4)
                .unwrap(),
            wording: "Keep the endpoint".into(),
        };
        let mapping = Mapping::new(
            PathStep {
                rel_type: "ABOUT".into(),
                forward: false,
                to: "Note".into(),
            },
            "text".into(),
            "citation".into(),
            "excerpt".into(),
        );

        // Only the caller sees a missing path. The worker sees the same
        // file again, so checking even once before submission would fail.
        let (release, held) = hold(&session);
        fs::rename(&path, &parked).unwrap();
        let resolved = draft.task.resolve(&session);
        let preview = draft.preview(&session, mapping);
        fs::rename(&parked, &path).unwrap();
        drop(release);
        held.wait().unwrap();
        assert_eq!(resolved.wait().unwrap(), Ok(()));
        let preview = preview.wait().unwrap().unwrap();

        let editor = session.enter_edit().unwrap();
        let (release, held) = hold(&editor);
        fs::rename(&path, &parked).unwrap();
        let checked = preview.target().recheck(&editor);
        let staged = preview.stage(&editor);
        fs::rename(&parked, &path).unwrap();
        drop(release);
        held.wait().unwrap();
        checked.wait().unwrap().unwrap();
        assert_eq!(staged.wait().unwrap().unwrap().len(), 2);

        // This time the worker sees an identical copy at the selected path.
        let (release, held) = hold(&editor);
        let staged = preview.stage(&editor);
        let cancelled = preview.stage(&editor);
        cancelled.cancel();
        fs::rename(&path, &parked).unwrap();
        fs::copy(&source, &path).unwrap();
        drop(release);
        held.wait().unwrap();
        assert_eq!(staged.wait().unwrap().unwrap_err(), Issue::Unverifiable);
        assert_eq!(cancelled.wait().unwrap_err(), SessionError::Cancelled);
    }

    fn with_safe_mode(safe_mode: bool) -> RunOptions {
        RunOptions {
            safe_mode: Some(safe_mode),
            ..RunOptions::background()
        }
    }

    /// A small snapshot on disk, which can be opened again.
    fn people(dir: &std::path::Path) -> Session {
        let path = dir.join("people");
        let db = relate::Database::open(path.to_str().expect("a UTF-8 path")).unwrap();
        let mut conn = db.connect().unwrap();
        conn.query("UNWIND range(1, 5) AS i CREATE (:Person {id: i})")
            .unwrap();
        db.checkpoint().unwrap();
        drop(conn);
        drop(db);
        Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap()
    }

    const UNBOUNDED: &str = "MATCH (p:Person) RETURN p.id AS id";

    /// Issue #419: a reader that read the safe mode before a change and sent
    /// its statement after it (the Overview's follow-up reads did) used to
    /// open the store again with the old safe mode, undoing the change. It
    /// now runs with the session's safe mode and opens nothing.
    #[test]
    fn a_statement_sent_behind_a_change_of_safe_mode_does_not_undo_it() {
        let dir = tempfile::tempdir().unwrap();
        let session = people(dir.path());
        assert!(session.safe_mode(), "a snapshot opens with safe mode on");
        let stale = with_safe_mode(session.safe_mode());

        let (release, held) = hold(&session);
        let change = session.set_safe_mode(false);
        let behind = session.run(UNBOUNDED, Params::new(), stale);
        release.send(()).unwrap();
        held.wait().unwrap();
        let loaded = change.wait().expect("safe mode changes");

        let rows = behind
            .wait()
            .expect("runs with safe mode off, as the session");
        assert_eq!(rows.rows.len(), 5);
        assert!(!session.safe_mode(), "the change stays");
        assert_eq!(session.snapshot_time(), loaded, "nothing opened it again");

        // Once the change is done, a statement asks for another safe mode as
        // before, and opens the store again for it.
        let err = session
            .run(UNBOUNDED, Params::new(), with_safe_mode(true))
            .wait()
            .unwrap_err();
        assert!(
            matches!(
                err,
                SessionError::Rejected {
                    reason: Rejection::SafeMode,
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(session.safe_mode());
    }

    /// A change that fails leaves safe mode as it was, and the statements
    /// sent behind it run with that, not with the safe mode asked for.
    #[test]
    fn a_statement_behind_a_failed_change_runs_with_the_safe_mode_kept() {
        let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
        assert!(session.safe_mode());
        let (release, held) = hold(&session);
        let change = session.set_safe_mode(false);
        let behind = session.run("RETURN 1 AS one", Params::new(), with_safe_mode(false));
        release.send(()).unwrap();
        held.wait().unwrap();
        let err = change.wait().unwrap_err();
        assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
        behind
            .wait()
            .expect("runs with safe mode on, as the session still is");
        assert!(session.safe_mode());

        // The change is over: a store in memory refuses another safe mode
        // again.
        let err = session
            .run("RETURN 1 AS one", Params::new(), with_safe_mode(false))
            .wait()
            .unwrap_err();
        assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    }

    /// A change cancelled before it runs is over too: it never runs, and the
    /// statements after it are not held to the session's safe mode.
    #[test]
    fn a_cancelled_change_of_safe_mode_ends() {
        let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
        let (release, held) = hold(&session);
        let change = session.set_safe_mode(false);
        change.cancel();
        release.send(()).unwrap();
        held.wait().unwrap();
        assert_eq!(change.wait().unwrap_err(), SessionError::Cancelled);
        assert!(!session.changing_safe_mode());
        let err = session
            .run("RETURN 1 AS one", Params::new(), with_safe_mode(false))
            .wait()
            .unwrap_err();
        assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    }
}
