//! Record the actual statements and options received by the in-memory
//! engine, so a loader that skips its guardrails fails its own test.

use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::session::{DEFAULT_TIMEOUT, Session, SessionKind};

pub(crate) fn assert_background_reads(statements: &[&str], read: impl Fn(&Session, RunOptions)) {
    for (timeout, safe) in [(None, false), (Some(Duration::from_secs(5)), true)] {
        let (tx, calls) = mpsc::channel();
        let config = OpenConfig::new(SessionKind::Snapshot).with_safe_mode(safe);
        let session = Session::open(&RecordingEngine(tx, None), &Location::Memory, config).unwrap();
        let given = RunOptions {
            timeout,
            safe_mode: Some(safe),
            row_limit: Some(10),
            namespace: Namespace::System,
        };
        read(&session, given);
        let expected = RunOptions {
            timeout: Some(timeout.unwrap_or(DEFAULT_TIMEOUT)),
            row_limit: None,
            namespace: Namespace::Data,
            safe_mode: Some(safe),
        };
        let calls: Vec<_> = calls.try_iter().collect();
        assert_eq!(calls.len(), statements.len());
        for ((statement, options), wanted) in calls.iter().zip(statements) {
            assert_eq!(statement, wanted);
            assert_eq!(*options, expected, "{statement}");
        }
    }
}

type Calls = mpsc::Sender<(String, RunOptions)>;
pub(crate) struct RecordingEngine(pub(crate) Calls, pub(crate) Option<&'static str>);

impl Engine for RecordingEngine {
    fn version(&self) -> &str {
        RelateEngine.version()
    }

    fn describe(&self, location: &Location) -> Result<Store, SessionError> {
        RelateEngine.describe(location)
    }

    fn open(
        &self,
        store: &Store,
        config: OpenConfig,
    ) -> Result<Box<dyn EngineSession>, SessionError> {
        Ok(Box::new(RecordingSession {
            inner: RelateEngine.open(store, config)?,
            calls: self.0.clone(),
            failed_statement: self.1,
        }))
    }
}

struct RecordingSession {
    inner: Box<dyn EngineSession>,
    calls: Calls,
    failed_statement: Option<&'static str>,
}

impl EngineSession for RecordingSession {
    fn safe_mode(&self) -> bool {
        self.inner.safe_mode()
    }

    fn loaded_at(&self) -> SystemTime {
        self.inner.loaded_at()
    }

    fn reopen(&mut self, safe_mode: bool) -> Result<(), SessionError> {
        self.inner.reopen(safe_mode)
    }

    fn run(
        &mut self,
        statement: &str,
        params: &Params,
        options: &RunOptions,
        cancel: &CancelToken,
    ) -> Result<ResultSet, SessionError> {
        self.calls.send((statement.to_owned(), *options)).unwrap();
        if self.failed_statement == Some(statement) {
            return Err(SessionError::Engine {
                message: format!("Failed read: {statement}"),
            });
        }
        self.inner.run(statement, params, options, cancel)
    }

    fn explain(
        &mut self,
        statement: &str,
        params: &Params,
        namespace: Namespace,
    ) -> Result<Explained, SessionError> {
        self.inner.explain(statement, params, namespace)
    }

    fn run_in_transaction(
        &mut self,
        statements: &[(String, Params)],
        options: &RunOptions,
    ) -> Result<(), SessionError> {
        self.inner.run_in_transaction(statements, options)
    }
}
