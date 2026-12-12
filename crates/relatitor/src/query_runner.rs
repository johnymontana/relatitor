//! The query runner: one pending statement as a GPUI task (issue #131).
//!
//! [`Session::run`] and [`Session::explain`] return a [`Pending`] at once and
//! run the statement on the session's own thread. A [`QueryRunner`] entity
//! takes that `Pending`, polls it with a GPUI timer on the foreground, and
//! notifies its observers while it runs, so the toolbar's elapsed time moves,
//! and again when it ends. The UI thread never waits on the engine.
//!
//! One runner holds at most one statement: a second [`QueryRunner::start`]
//! while one runs is refused with [`RunRefused::Busy`]. Different runners can
//! share one session, for example the Overview catalog and the Query tab; the
//! session itself queues their statements and runs them one at a time, in the
//! order they were sent.
//!
//! The runner never holds a [`Session`]: the workspace owns sessions. It holds
//! the `Pending` (inside its task) and the statement's [`CancelToken`].
//!
//! - [`QueryRunner::stop`] cancels through that token and shows
//!   [`RunState::Stopping`] until the engine returns. Cancellation is
//!   cooperative (ADR-0045): the engine stops where it next checks.
//! - Dropping the runner, with the view that holds it, cancels the statement.
//! - Closing the database drops its session, which cancels the running
//!   statement; the runner then ends as [`RunState::Cancelled`], or as
//!   [`RunState::Failed`] with [`SessionError::Closed`] if the statement had
//!   not started.
//! - The timeout is always on (ADR-0048): [`run_statement`] passes its options
//!   through [`guarded`], which turns a missing timeout into
//!   [`DEFAULT_TIMEOUT`].
//!
//! No UI of its own: the toolbar (issue #23) draws [`RunState`].
//
// Nothing calls the runner outside its tests until the Query tab (#23) and the
// Overview catalog (#18) do.
#![cfg_attr(not(test), allow(dead_code))]

use std::time::{Duration, Instant};

use gpui::{Context, EventEmitter, Task};
use relatitor_core::query::{self, QueryOutput, QueryRequest};
use relatitor_core::result::ResultSet;
use relatitor_core::session::{
    CancelToken, Explained, Params, Pending, RunOptions, Session, SessionError,
};

/// How often the runner looks for the statement's result.
pub const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// How often the runner notifies while a statement runs, so a drawn elapsed
/// time moves.
pub const ELAPSED_TICK: Duration = Duration::from_millis(100);

/// The timeout a statement gets when none is set: the default of ADR-0048,
/// the core's one constant (issue #196).
pub use relatitor_core::session::DEFAULT_TIMEOUT;

/// Where a runner's statement is.
#[derive(Debug, Clone, PartialEq)]
pub enum RunState {
    /// Nothing has run yet.
    Idle,
    /// The statement was sent at `started` and has not returned.
    Running { started: Instant },
    /// Stop was asked for; the engine has not returned yet.
    Stopping { started: Instant },
    /// The statement completed; its result is waiting in the runner.
    Finished { took: Duration },
    /// The statement failed. [`SessionError::Closed`] means the database was
    /// closed before the statement ran.
    Failed(SessionError),
    /// The statement was stopped, by Stop, by dropping the runner, or by
    /// closing the database while it ran.
    Cancelled,
    /// The statement ran past its timeout and the engine stopped it.
    TimedOut { limit: Duration },
}

impl RunState {
    /// Whether a statement is running or stopping.
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Running { .. } | Self::Stopping { .. })
    }
}

/// Why [`QueryRunner::start`] did not start a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunRefused {
    /// The runner's statement is still running or stopping.
    Busy,
}

/// What a runner tells its subscribers.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEvent {
    /// The state changed: a statement started, or Stop was asked for.
    Changed,
    /// The statement ended, in any way. On [`RunState::Finished`] the result
    /// is ready for [`QueryRunner::take_result`].
    Done,
}

/// Runs one statement at a time off the UI thread and reports its state.
pub struct QueryRunner<T: 'static> {
    state: RunState,
    result: Option<T>,
    /// The running statement's cancel token, for Stop and for drop.
    cancel: Option<CancelToken>,
    /// The task polling the statement. Dropping it stops the polling.
    task: Option<Task<()>>,
}

impl<T: Send + 'static> Default for QueryRunner<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Send + 'static> QueryRunner<T> {
    pub fn new() -> Self {
        Self {
            state: RunState::Idle,
            result: None,
            cancel: None,
            task: None,
        }
    }

    /// Sends a statement by calling `begin`, and polls its result. `begin` is
    /// called only when the runner is not busy; while a statement runs or
    /// stops, the call is refused with [`RunRefused::Busy`] and `begin` is not
    /// called. A result not yet taken from an earlier statement is dropped.
    pub fn start(
        &mut self,
        cx: &mut Context<Self>,
        begin: impl FnOnce() -> Pending<T>,
    ) -> Result<(), RunRefused> {
        if self.is_busy() {
            return Err(RunRefused::Busy);
        }
        let mut pending = begin();
        let started = Instant::now();
        self.cancel = Some(pending.cancel_token());
        self.result = None;
        self.state = RunState::Running { started };
        self.task = Some(cx.spawn(async move |this, cx| {
            let mut last_tick = Instant::now();
            loop {
                if let Some(outcome) = pending.try_take() {
                    // If the runner is gone there is no one to tell.
                    this.update(cx, |runner, cx| runner.finish(outcome, cx))
                        .ok();
                    break;
                }
                cx.background_executor().timer(POLL_INTERVAL).await;
                if last_tick.elapsed() >= ELAPSED_TICK {
                    last_tick = Instant::now();
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        // The runner was dropped: its drop has cancelled the
                        // token already, and this makes sure.
                        pending.cancel();
                        break;
                    }
                }
            }
        }));
        cx.emit(RunEvent::Changed);
        cx.notify();
        Ok(())
    }

    /// Asks the running statement to stop. The state is
    /// [`RunState::Stopping`] until the engine returns, then usually
    /// [`RunState::Cancelled`]. Does nothing when no statement runs.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        let RunState::Running { started } = self.state else {
            return;
        };
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
        self.state = RunState::Stopping { started };
        cx.emit(RunEvent::Changed);
        cx.notify();
    }

    pub fn state(&self) -> &RunState {
        &self.state
    }

    /// Whether a statement is running or stopping.
    pub fn is_busy(&self) -> bool {
        self.state.is_busy()
    }

    /// How long the statement has run, or took. `None` when nothing has
    /// finished and nothing runs.
    pub fn elapsed(&self) -> Option<Duration> {
        match &self.state {
            RunState::Running { started } | RunState::Stopping { started } => {
                Some(started.elapsed())
            }
            RunState::Finished { took } => Some(*took),
            _ => None,
        }
    }

    /// The finished statement's result, once. Later calls return `None`.
    pub fn take_result(&mut self) -> Option<T> {
        self.result.take()
    }

    fn finish(&mut self, outcome: Result<T, SessionError>, cx: &mut Context<Self>) {
        let started = match self.state {
            RunState::Running { started } | RunState::Stopping { started } => started,
            _ => Instant::now(),
        };
        // The task that calls this ends right after; it is not dropped here,
        // from inside itself, but replaced by the next `start`.
        self.cancel = None;
        self.state = match outcome {
            Ok(result) => {
                self.result = Some(result);
                RunState::Finished {
                    took: started.elapsed(),
                }
            }
            Err(err) => ended_by(err),
        };
        cx.emit(RunEvent::Done);
        cx.notify();
    }
}

/// The state a statement that returned `err` ends in.
fn ended_by(err: SessionError) -> RunState {
    match err {
        SessionError::TimedOut { limit } => RunState::TimedOut { limit },
        SessionError::Cancelled => RunState::Cancelled,
        other => RunState::Failed(other),
    }
}

impl<T: 'static> EventEmitter<RunEvent> for QueryRunner<T> {}

impl<T: 'static> Drop for QueryRunner<T> {
    /// Dropping the runner, with the view that holds it, cancels its
    /// statement. Dropping a `Pending` alone would not.
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }
}

/// The options with a timeout always on (ADR-0048): a missing timeout becomes
/// [`DEFAULT_TIMEOUT`]; a set one is kept.
pub fn guarded(options: RunOptions) -> RunOptions {
    RunOptions {
        timeout: Some(options.timeout.unwrap_or(DEFAULT_TIMEOUT)),
        ..options
    }
}

/// Runs `statement` with `params` on `session` through `runner`, with a
/// timeout always on (see [`guarded`]). Values go in as parameters only.
pub fn run_statement(
    runner: &mut QueryRunner<ResultSet>,
    session: &Session,
    statement: impl Into<String>,
    params: Params,
    options: RunOptions,
    cx: &mut Context<QueryRunner<ResultSet>>,
) -> Result<(), RunRefused> {
    runner.start(cx, || session.run(statement, params, guarded(options)))
}

/// Plans `statement` with `params` on `session` through `runner`, without
/// running it.
pub fn explain_statement(
    runner: &mut QueryRunner<Explained>,
    session: &Session,
    statement: impl Into<String>,
    params: Params,
    cx: &mut Context<QueryRunner<Explained>>,
) -> Result<(), RunRefused> {
    runner.start(cx, || session.explain(statement, params))
}

/// Sends the Query tab's `request` to `session` through `runner`: Run,
/// Explain or Profile ([`query::start`]), with a timeout always on (see
/// [`guarded`]). Values go in as parameters only.
pub fn run_query(
    runner: &mut QueryRunner<QueryOutput>,
    session: &Session,
    request: QueryRequest,
    cx: &mut Context<QueryRunner<QueryOutput>>,
) -> Result<(), RunRefused> {
    let request = QueryRequest {
        options: guarded(request.options),
        ..request
    };
    runner.start(cx, || query::start(session, &request))
}

#[cfg(test)]
mod tests;
