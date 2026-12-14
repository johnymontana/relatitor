//! A read-only HTTP Query API v2 session for a locked database (#78).
//! The caller explicitly chooses a loopback port. There is no port scan,
//! proxy, redirect, ambient credential or local database fallback.

mod http;
mod values;
mod wire;

use std::num::NonZeroU16;
use std::time::{Duration, SystemTime};

use super::{ENGINE_VERSION, Engine, EngineSession, RelateEngine};
use crate::result::{QueryKind, ResultSet, Value};
use crate::session::{
    CancelToken, DEFAULT_TIMEOUT, Explained, Location, Namespace, OpenConfig, Params, Rejection,
    RunOptions, Session, SessionError, SessionKind, Store, StoreForm,
};
use crate::settings::SecretValue;

/// A port is the only user-controlled part of the URL.
pub struct RemoteEngine {
    port: NonZeroU16,
    credential: Option<SecretValue>,
}

impl RemoteEngine {
    pub fn new(port: NonZeroU16, credential: Option<SecretValue>) -> Self {
        Self { port, credential }
    }

    /// Checks the endpoint before publishing a session. Call off the UI thread.
    pub fn connect(&self, safe_mode: bool) -> Result<Session, SessionError> {
        Session::open(
            self,
            &Location::Memory,
            OpenConfig::new(SessionKind::Remote).with_safe_mode(safe_mode),
        )
    }
}

fn unsupported(message: &str) -> SessionError {
    SessionError::Unsupported {
        message: message.into(),
    }
}

fn malformed() -> SessionError {
    SessionError::Engine { message: "Expected typed Query API v2 results from Relate. Check the HTTP port and server version.".into() }
}

impl Engine for RemoteEngine {
    fn version(&self) -> &str {
        ENGINE_VERSION
    }

    fn describe(&self, location: &Location) -> Result<Store, SessionError> {
        if *location != Location::Memory {
            return Err(unsupported(
                "A served connection has no local storage path.",
            ));
        }
        Ok(Store {
            location: Location::Memory,
            form: StoreForm::Remote,
            snapshot_format: None,
            format_version: None,
            bundle_version: None,
            engine_version: ENGINE_VERSION.into(),
        })
    }

    fn open(
        &self,
        store: &Store,
        config: OpenConfig,
    ) -> Result<Box<dyn EngineSession>, SessionError> {
        if store.form != StoreForm::Remote
            || store.location != Location::Memory
            || config.kind != SessionKind::Remote
        {
            return Err(unsupported(
                "A remote session can only open read-only over HTTP.",
            ));
        }
        let http = http::Connection::new(self.port, self.credential.clone())?;
        let mut remote = Remote {
            http,
            planner: planner(config.safe_mode)?,
            loaded: SystemTime::now(),
        };
        remote.check()?;
        Ok(Box::new(remote))
    }
}

struct Remote {
    http: http::Connection,
    // The embedded engine classifies the parameterized statement but
    // never executes it. It has no handle on the locked store.
    planner: Box<dyn EngineSession>,
    loaded: SystemTime,
}

fn planner(safe_mode: bool) -> Result<Box<dyn EngineSession>, SessionError> {
    RelateEngine.open(
        &RelateEngine.describe(&Location::Memory)?,
        OpenConfig::new(SessionKind::Snapshot).with_safe_mode(safe_mode),
    )
}

fn read_only() -> SessionError {
    SessionError::Rejected {
        reason: Rejection::ReadOnly,
        code: Some("Neo.ClientError.Statement.AccessMode".into()),
        message: "The served connection is read-only.".into(),
        span: None,
    }
}

impl Remote {
    fn check(&mut self) -> Result<(), SessionError> {
        let response = self.http.query(
            "RETURN 1 AS ready",
            &Params::new(),
            Duration::from_secs(5),
            &CancelToken::new(),
        )?;
        let result = wire::result(response, "", None)?;
        if result.rows != [[Value::Integer(1)]] {
            return Err(malformed());
        }
        self.loaded = SystemTime::now();
        Ok(())
    }

    fn classify(
        &mut self,
        statement: &str,
        params: &Params,
        namespace: Namespace,
    ) -> Result<Explained, SessionError> {
        if namespace != Namespace::Data {
            return Err(unsupported(
                "The served HTTP connection supports the data namespace only.",
            ));
        }
        let classified = self.planner.explain(statement, params, namespace)?;
        if classified.query_kind.writes() {
            return Err(read_only());
        }
        Ok(classified)
    }
}

impl EngineSession for Remote {
    fn safe_mode(&self) -> bool {
        self.planner.safe_mode()
    }
    fn loaded_at(&self) -> SystemTime {
        self.loaded
    }

    fn reopen(&mut self, safe_mode: bool) -> Result<(), SessionError> {
        self.check()?;
        self.planner = planner(safe_mode)?;
        Ok(())
    }

    fn run(
        &mut self,
        statement: &str,
        params: &Params,
        options: &RunOptions,
        cancel: &CancelToken,
    ) -> Result<ResultSet, SessionError> {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        if let Some(safe) = options.safe_mode
            && safe != self.safe_mode()
        {
            self.planner = planner(safe)?;
        }
        let classified = self.classify(statement, params, options.namespace)?;
        let reply = self.http.query(
            statement,
            params,
            options.timeout.unwrap_or(DEFAULT_TIMEOUT),
            cancel,
        )?;
        wire::result(reply, &classified.plan.statement, options.row_limit)
    }

    fn explain(
        &mut self,
        statement: &str,
        params: &Params,
        namespace: Namespace,
    ) -> Result<Explained, SessionError> {
        // Use the remote plan and its notifications. The local planner has
        // no data, index definitions or label counts from the served store.
        let classified = self.classify(statement, params, namespace)?;
        let source = classified.plan.statement;
        let reply = self.http.query(
            &format!("EXPLAIN {source}"),
            params,
            DEFAULT_TIMEOUT,
            &CancelToken::new(),
        )?;
        let result = wire::result(reply, &source, None)?;
        Ok(Explained {
            plan: result.plan.ok_or_else(malformed)?,
            query_kind: QueryKind::Read,
            notifications: result.notifications,
        })
    }

    fn run_in_transaction(
        &mut self,
        _: &[(String, Params)],
        _: &RunOptions,
    ) -> Result<(), SessionError> {
        Err(read_only())
    }
}

#[cfg(test)]
mod tests;
