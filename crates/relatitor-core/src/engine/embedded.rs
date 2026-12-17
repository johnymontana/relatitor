//! Relate embedded in process: the desktop engine (ADR-0005).
//!
//! What the engine offers for each guardrail, as of Relate 1.6.0:
//!
//! - **Timeout.** `Connection::set_statement_timeout`. Past it the engine
//!   cancels the statement and returns a typed timeout.
//! - **Cancel.** `Connection::query_with_params_cancellable` takes a
//!   `relate::CancelToken`. The engine checks it while producing rows and in
//!   its long loops, so a running statement stops at its next check and the
//!   connection stays usable.
//! - **Row limit.** The engine has none (`--max-rows` is a CLI flag). The
//!   engine produces every row; [`convert::result_set`] keeps at most the
//!   limit and records how many there were.
//! - **Safe mode.** `OpenOptions::safe_mode`, fixed when a store is opened.
//!   When a statement asks for the other setting, or the session is asked to
//!   reopen ([`EngineSession::reopen`]), a read-only session on disk opens the
//!   store again with it, which for a snapshot loads the store as it is now.
//!   A store in memory, and a writer, cannot be reopened without losing data
//!   or the lease, so they refuse the change. Each (re)open records when the
//!   store was loaded ([`EngineSession::loaded_at`]).
//! - **Namespace.** `Connection::set_namespace`, between statements.
//! - **Read-only.** A read-only open refuses writes, and the session also
//!   sets the connection's access mode to read, so a write is refused before
//!   any work with a typed code. Safe mode checks a statement's shape first,
//!   so a write it refuses on a read-only session is classified and reported
//!   as the read-only refusal it also is.
//! - **One state.** `Connection::begin` pins the store as it is then, also on
//!   a session that follows its writer live, until `rollback`
//!   ([`EngineSession::begin_read`], issue #308). While a pin is held the
//!   follower cannot reload across a checkpoint gap, and after about 5 s it
//!   reports a snapshot-pin error, so a read is held only for a few short
//!   statements.

#[cfg(target_arch = "wasm32")]
mod browser;
mod options;
#[cfg(target_arch = "wasm32")]
pub use browser::BrowserEngine;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[cfg(not(target_arch = "wasm32"))]
use relate::CloneOptions;
use relate::{AccessMode, Database, OpenMode};
#[cfg(not(target_arch = "wasm32"))]
use relate_storage::{SnapshotCodecKind, StoreLayout, StoreSnapshot};

use super::{ENGINE_VERSION, Engine, EngineSession, WriteTransaction, convert};
#[cfg(not(target_arch = "wasm32"))]
use crate::catalog::{
    ColdCatalog, ConstraintEntry, ConstraintKind, EntityKind, IndexEntry, IndexKind,
    split_manifest_property,
};
use crate::result::ResultSet;
use crate::session::{
    CancelToken, Explained, Location, Namespace, OpenConfig, OpenLimits, Params, Rejection,
    RunOptions, SessionError, SessionKind, SnapshotFormat, Store, StoreForm,
};

/// The Relate engine compiled into this build.
#[derive(Debug, Clone, Copy, Default)]
#[cfg(not(target_arch = "wasm32"))]
pub struct RelateEngine;

#[cfg(not(target_arch = "wasm32"))]
fn describe_info(location: &Location, info: &relate_storage::StoreInfo) -> Store {
    let bundle_version = match info.layout {
        StoreLayout::Bundle { superblock_version } => Some(superblock_version),
        StoreLayout::NativeDir => None,
    };
    let (snapshot_format, format_version) = match &info.snapshot {
        StoreSnapshot::Parquet(manifest) => {
            (Some(SnapshotFormat::Parquet), Some(manifest.format_version))
        }
        StoreSnapshot::Envelope { codec, .. } => (Some(snapshot_format(*codec)), None),
        StoreSnapshot::None => (None, None),
    };
    let form = match (info.layout, &snapshot_format) {
        (StoreLayout::Bundle { .. }, _) => StoreForm::Bundle,
        (StoreLayout::NativeDir, Some(SnapshotFormat::Markdown)) => StoreForm::MarkdownVault,
        (StoreLayout::NativeDir, _) => StoreForm::Directory,
    };
    Store {
        location: location.clone(),
        form,
        snapshot_format,
        format_version,
        bundle_version,
        engine_version: ENGINE_VERSION.to_owned(),
    }
}

/// One lock-free projection for the fleet. Read layout, counts and checkpoint
/// together so the fields cannot describe different checkpoints.
#[cfg(not(target_arch = "wasm32"))]
pub fn store_metadata(path: &Path) -> Result<super::StoreMetadata, SessionError> {
    let info = relate_storage::store_info(path).map_err(|err| session_error(&err, Some(path)))?;
    let (checkpoint_lsn, commit_ts, catalog) = match &info.snapshot {
        StoreSnapshot::Parquet(manifest) => (
            Some(manifest.checkpoint_lsn),
            Some(manifest.commit_ts),
            Some(cold_catalog(manifest)),
        ),
        StoreSnapshot::Envelope {
            checkpoint_lsn,
            commit_ts,
            ..
        } => (Some(*checkpoint_lsn), Some(*commit_ts), None),
        StoreSnapshot::None => (None, None, None),
    };
    Ok(super::StoreMetadata {
        store: describe_info(&Location::path(path), &info),
        total_bytes: info.total_bytes,
        wal_segments: info.wal_segments,
        checkpoint_lsn,
        commit_ts,
        catalog,
    })
}

#[cfg(not(target_arch = "wasm32"))]
impl Engine for RelateEngine {
    fn version(&self) -> &str {
        ENGINE_VERSION
    }

    fn describe(&self, location: &Location) -> Result<Store, SessionError> {
        let Location::Path(path) = location else {
            return Ok(Store {
                location: Location::Memory,
                form: StoreForm::Memory,
                snapshot_format: None,
                format_version: None,
                bundle_version: None,
                engine_version: ENGINE_VERSION.to_owned(),
            });
        };
        if !path.exists() {
            return Err(SessionError::NotFound { path: path.clone() });
        }
        let info = relate_storage::store_info_uri(uri(path)?)
            .map_err(|err| session_error(&err, Some(path)))?;
        let mut store = describe_info(location, &info);
        if store.form == StoreForm::Directory
            && store.snapshot_format.is_none()
            && info.wal_segments == 0
            && crate::vault::has_source(path, usize::MAX)
        {
            store.form = StoreForm::MarkdownVault;
        }
        Ok(store)
    }

    fn describe_catalog(&self, location: &Location) -> Result<Option<ColdCatalog>, SessionError> {
        let Location::Path(path) = location else {
            return Ok(None);
        };
        if !path.exists() {
            return Err(SessionError::NotFound { path: path.clone() });
        }
        let info = relate_storage::store_info_uri(uri(path)?)
            .map_err(|err| session_error(&err, Some(path)))?;
        match &info.snapshot {
            StoreSnapshot::Parquet(manifest) => Ok(Some(cold_catalog(manifest))),
            // The JSON and Markdown codecs keep their counts where a cold read
            // never goes (ADR-0037), and a store with no checkpoint has none.
            StoreSnapshot::Envelope { .. } | StoreSnapshot::None => Ok(None),
        }
    }

    fn checkpoint(&self, location: &Location) -> Result<Option<u64>, SessionError> {
        let Location::Path(path) = location else {
            return Ok(None);
        };
        if !path.exists() {
            return Err(SessionError::NotFound { path: path.clone() });
        }
        let info = relate_storage::store_info_uri(uri(path)?)
            .map_err(|err| session_error(&err, Some(path)))?;
        Ok(match &info.snapshot {
            StoreSnapshot::Parquet(manifest) => Some(manifest.checkpoint_lsn),
            StoreSnapshot::Envelope { checkpoint_lsn, .. } => Some(*checkpoint_lsn),
            StoreSnapshot::None => None,
        })
    }

    fn open(
        &self,
        store: &Store,
        config: OpenConfig,
    ) -> Result<Box<dyn EngineSession>, SessionError> {
        let handle = Handle::open(store, config)?;
        Ok(Box::new(RelateSession {
            store: store.clone(),
            config,
            handle: Some(handle),
            loaded_at: SystemTime::now(),
            reading: false,
        }))
    }

    fn clone_store(
        &self,
        source: &Location,
        target: &Path,
        format: Option<SnapshotFormat>,
    ) -> Result<(), SessionError> {
        let Location::Path(source) = source else {
            return Err(SessionError::Unsupported {
                message: "a store in memory cannot be copied; Relate clones only stores on disk"
                    .into(),
            });
        };
        let to_snapshot_format = match format {
            None => None,
            Some(SnapshotFormat::Parquet) => Some(SnapshotCodecKind::Parquet),
            Some(SnapshotFormat::Json) => Some(SnapshotCodecKind::Json),
            Some(SnapshotFormat::Markdown) => Some(SnapshotCodecKind::Markdown),
            Some(SnapshotFormat::Other(name)) => {
                return Err(SessionError::Unsupported {
                    message: format!("this build cannot write the {name} snapshot format"),
                });
            }
        };
        let options = CloneOptions {
            to_snapshot_format,
            ..CloneOptions::default()
        };
        // A lock or a missing store is the source's; anything else names the
        // source too, as the clone opens it first.
        Database::clone(uri(source)?, uri(target)?, options)
            .map_err(|err| session_error(&err, Some(source)))
    }
}

/// The catalog a Parquet store's checkpoint manifest records: the row counts
/// of its node and relationship parts, and its indexes and constraints.
///
/// An index's kind is in its recorded property (`id#RANGE#person_id_unique`)
/// or, for a bare property, in the manifest's `index_details`, which also says
/// whether it is on relationships. Those details are read from the manifest's
/// JSON form, so no engine-internal type is named here. A bare property with
/// no details is a range index, what `CREATE INDEX` makes.
#[cfg(not(target_arch = "wasm32"))]
fn cold_catalog(manifest: &relate_storage::Manifest) -> ColdCatalog {
    let theater = serde_json::to_value(&manifest.theater).unwrap_or_default();
    let details = theater.get("index_details");
    let strings = |value: Option<&serde_json::Value>| -> Vec<String> {
        value
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let indexes = manifest
        .indexes
        .iter()
        .map(|index| {
            let detail = details.and_then(|details| details.get(&index.name));
            let (property, encoded_kind) = split_manifest_property(&index.property);
            let kind = encoded_kind
                .or_else(|| {
                    detail
                        .and_then(|d| d.get("kind"))
                        .and_then(serde_json::Value::as_str)
                        .map(IndexKind::parse)
                })
                .unwrap_or(IndexKind::Range);
            let relationship = detail
                .and_then(|d| d.get("relationship"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let mut labels_or_types = strings(detail.and_then(|d| d.get("labels")));
            if labels_or_types.is_empty() {
                labels_or_types = vec![index.label.clone()];
            }
            let mut properties = strings(detail.and_then(|d| d.get("properties")));
            if properties.is_empty() {
                properties = vec![property.to_owned()];
            }
            IndexEntry {
                name: index.name.clone(),
                kind,
                entity: entity(relationship),
                labels_or_types,
                properties,
            }
        })
        .collect();
    let constraints = manifest
        .constraints
        .iter()
        .map(|constraint| ConstraintEntry {
            name: constraint.name.clone(),
            kind: ConstraintKind::parse(&constraint.kind),
            entity: entity(constraint.relationship),
            label_or_type: constraint.label.clone(),
            properties: constraint.properties.clone(),
        })
        .collect();
    ColdCatalog {
        nodes: manifest.node_parts.iter().map(|part| part.rows).sum(),
        relationships: manifest.rel_parts.iter().map(|part| part.rows).sum(),
        indexes,
        constraints,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn entity(relationship: bool) -> EntityKind {
    if relationship {
        EntityKind::Relationship
    } else {
        EntityKind::Node
    }
}

/// One open store and the connection statements run on. The connection is
/// declared first so it is dropped before the database.
struct Handle {
    conn: relate::Connection,
    limits: OpenLimits,
    /// Dropping it stops the store's background threads (the
    /// follower, the checkpoint timer) and releases the store.
    db: Database,
}

impl Handle {
    #[cfg(not(target_arch = "wasm32"))]
    fn open(store: &Store, config: OpenConfig) -> Result<Self, SessionError> {
        // `Engine::open` is public, so the writer refusal lives here as well
        // as in `Session::open`: a writer needs this crate's grant.
        if !config.may_open() {
            return Err(SessionError::Unsupported {
                message: "only edit mode takes the writer lease (ADR-0006)".into(),
            });
        }
        if config.kind != SessionKind::Snapshot && store.unbootstrapped_vault() {
            return Err(SessionError::Unsupported {
                message: Store::VAULT_READ_ONLY.into(),
            });
        }
        let path = store.location.as_path();
        let uri = match path {
            Some(path) => uri(path)?,
            None => ":memory:",
        };
        let mode = match config.kind {
            SessionKind::Snapshot => OpenMode::ReadOnly,
            SessionKind::Remote => {
                return Err(SessionError::Unsupported {
                    message: "A remote session needs an HTTP endpoint.".into(),
                });
            }
            SessionKind::Live => {
                if !matches!(store.form, StoreForm::Directory | StoreForm::MarkdownVault) {
                    return Err(SessionError::Unsupported {
                        message: "only a directory store can be followed live; \
                                  open a .rl file or a store in memory as a snapshot"
                            .into(),
                    });
                }
                OpenMode::Follow
            }
            SessionKind::Writer => OpenMode::Writable,
        };
        let (options, limits) =
            options::for_open(mode, config).map_err(|err| session_error(&err, path))?;
        let db = Database::open_with(uri, options).map_err(|err| session_error(&err, path))?;
        let mut conn = db.connect().map_err(|err| session_error(&err, path))?;
        if config.read_only_queries() {
            conn.set_access_mode(AccessMode::Read);
        }
        Ok(Self { conn, limits, db })
    }
}

struct RelateSession {
    store: Store,
    config: OpenConfig,
    /// `None` after a reopen failed; the next statement tries again.
    handle: Option<Handle>,
    /// When the store was last loaded: at open, and at each reopen.
    loaded_at: SystemTime,
    /// Whether a read [`EngineSession::begin_read`] started is open: an
    /// explicit transaction on the connection that pins one state.
    reading: bool,
}

impl RelateSession {
    /// The open handle, reopened first if safe mode has to change.
    fn handle(&mut self, safe_mode: Option<bool>) -> Result<&mut Handle, SessionError> {
        let safe_mode = safe_mode.unwrap_or(self.config.safe_mode);
        if safe_mode != self.config.safe_mode || self.handle.is_none() {
            if self.reading {
                // Opening the store again would drop the read's state, and
                // the statements after it would see another one.
                return Err(SessionError::Unsupported {
                    message: "safe mode cannot change inside a read of one state".into(),
                });
            }
            if !self.reopenable() && self.handle.is_some() {
                return Err(self.cannot_reopen());
            }
            self.open_again(safe_mode)?;
        }
        Ok(self.handle.as_mut().expect("the handle was just opened"))
    }

    /// Whether the store can be opened again without losing anything: a
    /// read-only session on a store on disk.
    fn reopenable(&self) -> bool {
        self.config.kind.is_read_only() && self.store.form != StoreForm::Memory
    }

    fn cannot_reopen(&self) -> SessionError {
        SessionError::Unsupported {
            message: format!(
                "safe mode is {} for this session and can only change when the store \
                 is opened again; a store in memory or a writer cannot be",
                if self.config.safe_mode { "on" } else { "off" }
            ),
        }
    }

    /// Releases the handle and opens the store again with `safe_mode`.
    #[cfg(not(target_arch = "wasm32"))]
    fn open_again(&mut self, safe_mode: bool) -> Result<(), SessionError> {
        // Release the old handle before loading the store again. A read
        // still open ends with it: dropping the connection releases its pin.
        self.end_read();
        self.handle = None;
        let config = self.config.with_safe_mode(safe_mode);
        self.handle = Some(Handle::open(&self.store, config)?);
        self.config = config;
        self.loaded_at = SystemTime::now();
        Ok(())
    }

    fn path(&self) -> Option<PathBuf> {
        self.store.location.as_path().map(Path::to_path_buf)
    }
}

/// A dedicated transaction connection. Never lift read access on the
/// connection shared with Query, even briefly to run an edit.
struct Transaction {
    conn: relate::Connection,
    path: Option<PathBuf>,
    cancel: relate::CancelToken,
    committed: bool,
}

impl Drop for Transaction {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.rollback();
        }
    }
}

impl WriteTransaction for Transaction {
    fn run(&mut self, statement: &str, params: &Params) -> Result<ResultSet, SessionError> {
        let result = self
            .conn
            .query_with_params_cancellable(statement, engine_params(params)?, self.cancel.clone())
            .map_err(|err| session_error(&err, self.path.as_deref()))?;
        Ok(convert::result_set(&result, None))
    }

    fn commit(mut self: Box<Self>) -> Result<(), SessionError> {
        self.conn
            .commit()
            .map_err(|err| session_error(&err, self.path.as_deref()))?;
        self.committed = true;
        Ok(())
    }
}

impl EngineSession for RelateSession {
    fn open_limits(&self) -> Option<OpenLimits> {
        self.handle.as_ref().map(|handle| handle.limits)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn set_limits(&mut self, limits: crate::session::LimitChoices) -> Result<(), SessionError> {
        if !self.reopenable() || self.reading {
            return Err(SessionError::Unsupported {
                message: "Finish editing or reading before changing the opening limits.".into(),
            });
        }
        let config = self.config.with_limits(limits);
        // Keep the existing reader until the proposed handle has loaded. In
        // particular a graph cap smaller than this graph must not strand it.
        let handle = Handle::open(&self.store, config)?;
        self.handle = Some(handle);
        self.config = config;
        self.loaded_at = SystemTime::now();
        Ok(())
    }

    fn safe_mode(&self) -> bool {
        self.config.safe_mode
    }

    fn loaded_at(&self) -> SystemTime {
        self.loaded_at
    }

    fn reopen(&mut self, safe_mode: bool) -> Result<(), SessionError> {
        if !self.reopenable() {
            return Err(self.cannot_reopen());
        }
        self.open_again(safe_mode)
    }

    fn run(
        &mut self,
        statement: &str,
        params: &Params,
        options: &RunOptions,
        cancel: &CancelToken,
    ) -> Result<ResultSet, SessionError> {
        let params = engine_params(params)?;
        let path = self.path();
        let read_only = self.config.read_only_queries();
        let handle = self.handle(options.safe_mode)?;
        set_namespace(&mut handle.conn, options.namespace, path.as_deref())?;
        handle.conn.set_statement_timeout(options.timeout);

        let token = relate::CancelToken::new();
        let engine_token = token.clone();
        cancel.on_cancel(move || engine_token.cancel());
        let result = handle
            .conn
            .query_with_params_cancellable(statement, params.clone(), token)
            .map_err(|err| session_error(&err, path.as_deref()));
        match result {
            Ok(result) => Ok(convert::result_set(&result, options.row_limit)),
            // Safe mode checks a statement's shape before the read-only access
            // mode checks that it writes, so `CREATE (n)` on a read-only
            // session is refused by safe mode first. Whatever its shape, a
            // write cannot run here: say so, as the engine does with safe
            // mode off.
            Err(
                err @ SessionError::Rejected {
                    reason: Rejection::SafeMode,
                    ..
                },
            ) if read_only => {
                if writes(&mut handle.conn, statement, params) {
                    Err(SessionError::Rejected {
                        reason: Rejection::ReadOnly,
                        code: Some("Neo.ClientError.Statement.AccessMode".into()),
                        message: "the statement writes, and the session is read-only".into(),
                        span: None,
                    })
                } else {
                    Err(err)
                }
            }
            Err(err) => Err(err),
        }
    }

    fn explain(
        &mut self,
        statement: &str,
        params: &Params,
        namespace: Namespace,
    ) -> Result<Explained, SessionError> {
        let params = engine_params(params)?;
        let path = self.path();
        let read_only = self.config.read_only_queries();
        let handle = self.handle(None)?;
        set_namespace(&mut handle.conn, namespace, path.as_deref())?;
        // Planning a write changes nothing, so the read access mode is lifted
        // while the statement is classified. A read-only store still cannot
        // be written.
        handle.conn.set_access_mode(AccessMode::Write);
        let classified = handle.conn.classify(statement, params);
        if read_only {
            handle.conn.set_access_mode(AccessMode::Read);
        }
        let result = classified.map_err(|err| session_error(&err, path.as_deref()))?;
        let plan = convert::plan(&result).ok_or_else(|| SessionError::Engine {
            message: "the engine returned no plan".into(),
        })?;
        Ok(Explained {
            plan,
            notifications: convert::notifications(&result),
            query_kind: convert::query_kind(result.header.query_type),
        })
    }

    fn checkpoint_now(&mut self) -> Result<(), SessionError> {
        if self.config.kind.is_read_only() {
            return Err(SessionError::Unsupported {
                message: "A checkpoint needs a writer lease.".into(),
            });
        }
        let path = self.path();
        self.handle(None)?
            .db
            .checkpoint()
            .map_err(|err| session_error(&err, path.as_deref()))?;
        Ok(())
    }

    fn begin_write(
        &mut self,
        options: &RunOptions,
        checkpoint: bool,
        cancel: &CancelToken,
    ) -> Result<Box<dyn WriteTransaction + '_>, SessionError> {
        if self.config.kind.is_read_only() {
            return Err(SessionError::Unsupported {
                message: "a transaction that writes needs a writer session".into(),
            });
        }
        let path = self.path();
        let handle = self.handle(options.safe_mode)?;
        if checkpoint {
            handle
                .db
                .checkpoint()
                .map_err(|err| session_error(&err, path.as_deref()))?;
        }
        let mut conn = handle
            .db
            .connect()
            .map_err(|err| session_error(&err, path.as_deref()))?;
        set_namespace(&mut conn, options.namespace, path.as_deref())?;
        conn.set_statement_timeout(options.timeout);
        conn.begin()
            .map_err(|err| session_error(&err, path.as_deref()))?;
        let token = relate::CancelToken::new();
        let engine_token = token.clone();
        cancel.on_cancel(move || engine_token.cancel());
        Ok(Box::new(Transaction {
            conn,
            path,
            cancel: token,
            committed: false,
        }))
    }

    fn run_in_transaction(
        &mut self,
        statements: &[(String, Params)],
        options: &RunOptions,
    ) -> Result<(), SessionError> {
        let mut transaction = self.begin_write(options, false, &CancelToken::new())?;
        for (statement, params) in statements {
            transaction.run(statement, params)?;
        }
        transaction.commit()
    }

    /// An explicit transaction on the session's connection, which pins the
    /// store as it is now (Relate 1.6.0, `Connection::begin`); on a live
    /// session the follower goes on applying the writer's commits, and the
    /// statements in the read do not see them until it ends. The access mode
    /// stays as it is, so a read-only session stays read-only. The namespace
    /// is set before the transaction starts, as the engine refuses a change
    /// of namespace inside one.
    fn begin_read(&mut self, options: &RunOptions) -> Result<bool, SessionError> {
        if self.reading {
            return Err(SessionError::Engine {
                message: "a read of one state is already open".into(),
            });
        }
        let path = self.path();
        let handle = self.handle(options.safe_mode)?;
        set_namespace(&mut handle.conn, options.namespace, path.as_deref())?;
        handle
            .conn
            .begin()
            .map_err(|err| session_error(&err, path.as_deref()))?;
        self.reading = true;
        Ok(true)
    }

    fn end_read(&mut self) {
        if !std::mem::take(&mut self.reading) {
            return;
        }
        let Some(handle) = self.handle.as_mut() else {
            return;
        };
        if let Err(err) = handle.conn.rollback() {
            log::warn!("engine: a read of one state did not end cleanly: {err}");
        }
    }
}

impl Drop for RelateSession {
    fn drop(&mut self) {
        // Dropping the connection would release the pin too; end the read
        // first so nothing depends on the order the fields drop in.
        self.end_read();
    }
}

/// Whether `statement` writes: the engine's classification when it gives one,
/// otherwise a write clause among its keywords. Safe mode refuses to classify
/// the shapes it refuses to run (Relate 1.6.0), so for those the keywords
/// decide: `CREATE`, `MERGE`, `SET`, `DELETE`, `DETACH`, `REMOVE` or `DROP`,
/// read with the tokenizer, so a word in a string or a comment does not count.
/// The read access mode is lifted while the statement is classified, as for
/// Explain; a read-only store still cannot be written, and classifying changes
/// nothing.
fn writes(
    conn: &mut relate::Connection,
    statement: &str,
    params: std::collections::BTreeMap<String, relate::Value>,
) -> bool {
    conn.set_access_mode(AccessMode::Write);
    let classified = conn.classify(statement, params);
    conn.set_access_mode(AccessMode::Read);
    match classified {
        Ok(result) => convert::query_kind(result.header.query_type).writes(),
        Err(_) => has_write_clause(statement),
    }
}

/// Whether `statement` has a write clause among its keywords.
fn has_write_clause(statement: &str) -> bool {
    const WRITES: [&str; 7] = [
        "CREATE", "MERGE", "SET", "DELETE", "DETACH", "REMOVE", "DROP",
    ];
    crate::cypher::tokenize(statement).into_iter().any(|token| {
        token.kind == crate::cypher::TokenKind::Keyword
            && WRITES
                .iter()
                .any(|w| statement[token.range.clone()].eq_ignore_ascii_case(w))
    })
}

fn engine_params(
    params: &Params,
) -> Result<std::collections::BTreeMap<String, relate::Value>, SessionError> {
    convert::params(params).map_err(|message| SessionError::Rejected {
        reason: Rejection::Invalid,
        code: None,
        message,
        span: None,
    })
}

fn set_namespace(
    conn: &mut relate::Connection,
    namespace: Namespace,
    path: Option<&Path>,
) -> Result<(), SessionError> {
    if conn.namespace().as_str() != namespace.relate_name() {
        conn.set_namespace(namespace.relate_name())
            .map_err(|err| session_error(&err, path))?;
    }
    Ok(())
}

/// The engine takes store paths as UTF-8 text.
#[cfg(not(target_arch = "wasm32"))]
fn uri(path: &Path) -> Result<&str, SessionError> {
    path.to_str().ok_or_else(|| SessionError::Unsupported {
        message: format!(
            "{} is not valid UTF-8, which the engine needs",
            path.display()
        ),
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn snapshot_format(codec: SnapshotCodecKind) -> SnapshotFormat {
    match codec {
        SnapshotCodecKind::Parquet => SnapshotFormat::Parquet,
        SnapshotCodecKind::Json => SnapshotFormat::Json,
        SnapshotCodecKind::Markdown => SnapshotFormat::Markdown,
        other => SnapshotFormat::Other(format!("{other:?}")),
    }
}

/// The session error for an engine error. `path` is the store's, when it has
/// one.
///
/// Most causes are typed variants of `relate::Error`. Three are not, and are
/// told apart by the engine's message, which is checked by tests here so an
/// engine upgrade that changes the wording fails them:
///
/// - a store too new for the engine: a storage error
///   `unsupported snapshot version N`;
/// - a missing store, or a path that holds something that is not a store: a
///   storage error from [`NO_STORE_MESSAGES`];
/// - a safe-mode refusal: a syntax error starting `SafeModeViolation:`.
pub(crate) fn session_error(err: &relate::Error, path: Option<&Path>) -> SessionError {
    use relate::Error as E;
    let message = err.to_string();
    match err.unlocated() {
        E::Locked(locked) => SessionError::Locked {
            path: path.map_or_else(|| PathBuf::from(locked), Path::to_path_buf),
        },
        E::TimedOut { limit_ms, .. } => SessionError::TimedOut {
            limit: Duration::from_millis(*limit_ms),
        },
        E::Cancelled => SessionError::Cancelled,
        E::Io(_) => SessionError::Io { message },
        E::Storage(detail) => storage_error(detail, message, path),
        E::Internal(_) => SessionError::Engine { message },
        cause => {
            let info = relate::error_info(err);
            if !info.neo4j_code.starts_with("Neo.ClientError.") {
                return SessionError::Engine { message };
            }
            let reason = if info.neo4j_code == "Neo.ClientError.Statement.AccessMode"
                || message.contains("WriteOnReadOnlyAccessDatabase")
            {
                Rejection::ReadOnly
            } else if matches!(cause, E::Syntax(detail) if detail.starts_with("SafeModeViolation:"))
            {
                Rejection::SafeMode
            } else {
                Rejection::Invalid
            };
            SessionError::Rejected {
                reason,
                code: Some(info.neo4j_code.to_owned()),
                message,
                // ADR-0800 in Relate: the innermost span the error was raised
                // at, in bytes of the statement as given.
                span: err
                    .span()
                    .map(|span| span.start() as usize..span.end() as usize),
            }
        }
    }
}

fn storage_error(detail: &str, message: String, path: Option<&Path>) -> SessionError {
    const TOO_NEW: &str = "unsupported snapshot version ";
    if let Some(at) = detail.find(TOO_NEW) {
        let digits: String = detail[at + TOO_NEW.len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(store_format) = digits.parse() {
            return SessionError::FormatTooNew {
                store_format,
                engine_version: ENGINE_VERSION.to_owned(),
            };
        }
    }
    if let Some(path) = path
        && NO_STORE_MESSAGES.iter().any(|m| detail.contains(m))
    {
        let path = path.to_path_buf();
        // The engine gives the same words for a path with nothing at it and
        // for one that holds something else (an empty folder gives "requires
        // an existing database", as a missing one does), so whether anything
        // is there decides between the two.
        return if path.exists() {
            SessionError::NotAStore { path }
        } else {
            SessionError::NotFound { path }
        };
    }
    SessionError::Io { message }
}

/// The storage errors by which Relate 1.6.0 says it found no store at a path,
/// whether nothing is there or something that is not a store: a missing path
/// (`database not found`, `read-only open requires an existing database`), an
/// empty folder or a folder of other files (`requires an existing database`),
/// a file without the `.rl` suffix (`is not a database directory`) and a `.rl`
/// file of other bytes, or an empty one (`not a Relate .rl bundle (missing
/// magic …)`). They are matched by text, so `tests/sessions.rs` checks each
/// case against the engine and is re-run on an engine upgrade (ADR-0045).
const NO_STORE_MESSAGES: [&str; 4] = [
    "database not found",
    "requires an existing database",
    "is not a database directory",
    "not a Relate .rl bundle",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_snapshot_names_both_versions() {
        let err = relate::Error::Storage("unsupported snapshot version 9999".into());
        let session = session_error(&err, Some(Path::new("store")));
        assert_eq!(
            session,
            SessionError::FormatTooNew {
                store_format: 9999,
                engine_version: ENGINE_VERSION.into(),
            }
        );
        let text = session.to_string();
        assert!(
            text.contains("9999") && text.contains(ENGINE_VERSION),
            "{text}"
        );
    }

    #[test]
    fn no_store_is_missing_or_not_a_store_by_whether_the_path_exists() {
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join("there.rl");
        std::fs::write(&there, b"other bytes").unwrap();
        let gone = dir.path().join("gone.rl");
        for detail in NO_STORE_MESSAGES {
            let err = relate::Error::Storage(detail.into());
            assert_eq!(
                session_error(&err, Some(&there)),
                SessionError::NotAStore {
                    path: there.clone()
                },
                "{detail}"
            );
            assert_eq!(
                session_error(&err, Some(&gone)),
                SessionError::NotFound { path: gone.clone() },
                "{detail}"
            );
            // With no path to name, it stays a storage failure.
            assert!(matches!(session_error(&err, None), SessionError::Io { .. }));
        }
    }

    #[test]
    fn write_clauses_are_read_from_keywords_only() {
        assert!(has_write_clause("CREATE (n)"));
        assert!(has_write_clause("match (n) detach delete n"));
        assert!(has_write_clause("MATCH (n) SET n.x = 1"));
        assert!(!has_write_clause("MATCH (n) RETURN n"));
        assert!(!has_write_clause("RETURN 'CREATE' AS word // SET"));
    }

    #[test]
    fn a_syntax_error_quoting_the_safe_mode_marker_is_still_invalid() {
        let err = relate::Error::Syntax("unexpected input near 'SafeModeViolation:'".into());
        assert!(matches!(
            session_error(&err, None),
            SessionError::Rejected {
                reason: Rejection::Invalid,
                ..
            }
        ));
    }

    #[test]
    fn typed_engine_errors_keep_their_cause() {
        let path = Path::new("store.rl");
        assert_eq!(
            session_error(&relate::Error::Locked("x".into()), Some(path)),
            SessionError::Locked { path: path.into() }
        );
        assert_eq!(
            session_error(
                &relate::Error::TimedOut {
                    limit_ms: 250,
                    requested: true
                },
                Some(path)
            ),
            SessionError::TimedOut {
                limit: Duration::from_millis(250)
            }
        );
        assert_eq!(
            session_error(&relate::Error::Cancelled, None),
            SessionError::Cancelled
        );
        assert!(matches!(
            session_error(&relate::Error::Io("disk".into()), None),
            SessionError::Io { .. }
        ));
    }
}
