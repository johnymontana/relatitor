//! The engine behind a session.
//!
//! [`Engine`] is what a session needs from a database engine: describe a
//! store without opening it, and open it. [`EngineSession`] runs and plans
//! statements on one open store. The desktop build embeds Relate in process
//! ([`RelateEngine`], ADR-0005); the web build runs Relate compiled to
//! WebAssembly behind the same traits (ADR-0013). Nothing above
//! [`crate::session`] names an engine type.
//!
//! The desktop engine is the `relate` crate from crates.io, pinned to an
//! exact version in `Cargo.toml`. Cold store metadata (what `relate info`
//! prints) comes from `relate-storage`, pinned to the same version. The entry
//! points this crate uses, and the gaps against the CLI, are listed in
//! `docs/architecture.md`, "Engine".
//!
//! [`convert`] turns the engine's results into the app's result model,
//! [`crate::result`], and the app's parameters into the engine's.

#[cfg(any(target_arch = "wasm32", test))]
mod bundle;
pub mod convert;
mod embedded;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod generated;
pub mod wasm_wire;
#[cfg(target_arch = "wasm32")]
pub use embedded::BrowserEngine;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod literal;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod mask;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod ontology;
#[cfg(test)]
pub(crate) mod recording;
#[cfg(not(target_arch = "wasm32"))]
pub mod remote;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod seed;

#[cfg(not(target_arch = "wasm32"))]
pub use embedded::{RelateEngine, store_metadata};

use std::path::Path;
use std::time::SystemTime;

use crate::catalog::ColdCatalog;
use crate::result::ResultSet;
use crate::session::{
    CancelToken, Explained, Location, Namespace, OpenConfig, OpenLimits, Params, RunOptions,
    SessionError, SnapshotFormat, Store,
};

/// Cold facts from a single metadata read (issue #76).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreMetadata {
    pub store: Store,
    pub total_bytes: u64,
    pub wal_segments: u32,
    pub checkpoint_lsn: Option<u64>,
    /// A logical commit timestamp, not wall-clock time.
    pub commit_ts: Option<u64>,
    /// Parquet provides totals, indexes and constraints. Other codecs
    /// have no counts or catalog in a cold read (ADR-0037).
    pub catalog: Option<ColdCatalog>,
}

/// The engine version compiled into this build. The status bar shows it, and
/// a store written by a newer engine is reported against it (ADR-0005).
///
/// The `relate` crate exposes no version constant, so this is kept equal to
/// the pin in `Cargo.toml`. A test fails if `Cargo.lock` resolves another
/// version.
pub const ENGINE_VERSION: &str = "1.6.0";

/// A database engine: describes stores and opens sessions on them.
pub trait Engine: Send + Sync {
    /// The engine's version, as the status bar shows it.
    fn version(&self) -> &str;

    /// Describes a store without opening it and without taking a lock, the
    /// way `relate info` does (ADR-0006).
    fn describe(&self, location: &Location) -> Result<Store, SessionError>;

    /// What a store's own metadata says about its contents, read the way
    /// [`describe`](Self::describe) reads, without opening the store or
    /// taking a lock (ADR-0037): totals, indexes and constraints. `Ok(None)`
    /// when the cold read has none, as for a JSON or Markdown codec store, a
    /// store with no checkpoint yet, or a store in memory. The default is
    /// `Ok(None)`, for an engine with no cold read.
    fn describe_catalog(&self, location: &Location) -> Result<Option<ColdCatalog>, SessionError> {
        let _ = location;
        Ok(None)
    }

    /// The log sequence number of the store's last checkpoint, read the way
    /// [`describe`](Self::describe) reads, without opening the store or
    /// taking a lock. It changes when a writer checkpoints, so a cache of
    /// what the store holds (the Explore type profile, issue #40) can tell
    /// when to read again. Commits a writer has made since its last
    /// checkpoint, still in the write-ahead log, do not change it.
    /// `Ok(None)` for a store in memory or a store with no checkpoint yet.
    /// The default is `Ok(None)`, for an engine with no cold read.
    fn checkpoint(&self, location: &Location) -> Result<Option<u64>, SessionError> {
        let _ = location;
        Ok(None)
    }

    /// Opens a store that [`describe`](Self::describe) returned.
    ///
    /// A [`SessionKind::Writer`](crate::session::SessionKind::Writer)
    /// configuration is refused unless this crate granted it, which only edit
    /// mode's path does (ADR-0006). An engine checks
    /// `OpenConfig::may_open` before it opens anything.
    fn open(
        &self,
        store: &Store,
        config: OpenConfig,
    ) -> Result<Box<dyn EngineSession>, SessionError>;

    /// Copies the store at `source` into a new store at `target`, the way
    /// `relate clone` does (issue #56). The target's form follows its path: a
    /// `.rl` suffix makes a single file, anything else a directory. `format`
    /// names the target's snapshot codec; `None` keeps the source's.
    ///
    /// The source is opened read-only and never written. The target must not
    /// exist: the engine creates it exclusively and removes it again if the
    /// copy fails part way. A `.rl` source held by a writer in another process
    /// is [`SessionError::Locked`]. It blocks until the copy is done and has no
    /// progress or cancel; call it off the UI thread. The default refuses, for
    /// an engine that cannot copy a store.
    fn clone_store(
        &self,
        source: &Location,
        target: &Path,
        format: Option<SnapshotFormat>,
    ) -> Result<(), SessionError> {
        let _ = (source, target, format);
        Err(SessionError::Unsupported {
            message: "this engine cannot copy a store".into(),
        })
    }
}

/// A private connection during a reviewed batch. Dropping without a
/// successful commit rolls back, including a failure between statements.
pub trait WriteTransaction {
    fn run(&mut self, statement: &str, params: &Params) -> Result<ResultSet, SessionError>;
    fn commit(self: Box<Self>) -> Result<(), SessionError>;
}

/// One open store. A session calls it from one thread at a time.
pub trait EngineSession: Send {
    /// The limits resolved at the last open, if this engine can report them.
    fn open_limits(&self) -> Option<OpenLimits> {
        None
    }

    /// Change the opening limits only on an engine that owns its local reader.
    #[cfg(not(target_arch = "wasm32"))]
    fn set_limits(&mut self, _: crate::session::LimitChoices) -> Result<(), SessionError> {
        Err(SessionError::Unsupported {
            message: "Only a local reader can reopen with new limits.".into(),
        })
    }

    /// Whether safe mode is on for the store as it is open now.
    fn safe_mode(&self) -> bool;

    /// When the store was last loaded: when it was opened, or opened again
    /// for a change of safe mode. A snapshot holds the store as it was then.
    fn loaded_at(&self) -> SystemTime;

    /// Opens the store again with `safe_mode`, even when safe mode is already
    /// that, so a snapshot loads the store as it is now. A store in memory and
    /// a writer cannot be opened again without losing data or the lease: they
    /// refuse with [`SessionError::Unsupported`] and stay as they are.
    fn reopen(&mut self, safe_mode: bool) -> Result<(), SessionError>;

    /// Runs one statement with its parameters. The statement text never has
    /// values written into it; they are in `params`.
    ///
    /// The engine stops the statement when `cancel` is cancelled or the
    /// timeout passes, keeps at most the row limit, applies safe mode and runs
    /// in the namespace the options name.
    fn run(
        &mut self,
        statement: &str,
        params: &Params,
        options: &RunOptions,
        cancel: &CancelToken,
    ) -> Result<ResultSet, SessionError>;

    /// Plans one statement without running it: the plan, the notifications
    /// and whether it reads or writes. A write is planned even on a read-only
    /// session, and nothing is changed. The statement is planned in
    /// `namespace`, as [`run`](Self::run) runs in the namespace its options
    /// name, so a label that exists only there is known to the plan.
    fn explain(
        &mut self,
        statement: &str,
        params: &Params,
        namespace: Namespace,
    ) -> Result<Explained, SessionError>;

    /// Take an actual checkpoint on this session's writer lease (#82).
    /// Engine::checkpoint is instead a read of the last checkpoint number.
    fn checkpoint_now(&mut self) -> Result<(), SessionError> {
        Err(SessionError::Unsupported {
            message: "This session cannot take a checkpoint.".into(),
        })
    }

    /// Start a transaction for a staged commit. Later statements can use
    /// the ids returned by earlier ones. Only a writer can start one.
    fn begin_write(
        &mut self,
        _options: &RunOptions,
        _checkpoint: bool,
        _cancel: &CancelToken,
    ) -> Result<Box<dyn WriteTransaction + '_>, SessionError> {
        Err(SessionError::Unsupported {
            message: "This session cannot commit staged changes.".into(),
        })
    }

    /// Runs `statements` in order in one explicit transaction: all of them
    /// are committed, or, when one fails, none is. Each statement carries its
    /// own parameters. Only a writer session can run it; the settings store
    /// is its one user outside edit mode (ADR-0051).
    fn run_in_transaction(
        &mut self,
        statements: &[(String, Params)],
        options: &RunOptions,
    ) -> Result<(), SessionError>;

    /// Starts a read that sees one state of the store for every statement
    /// [`run`](Self::run) runs until [`end_read`](Self::end_read), even on a
    /// session that follows its writer live (issue #308). The read uses the
    /// safe mode and namespace of `options`; statements inside it must use
    /// the same. It changes nothing and writes nothing.
    ///
    /// Returns `Ok(false)` when this engine cannot hold one state, and the
    /// statements then run one after another as before. The default does
    /// that. While the read is open a live session's follower cannot reload
    /// the store across a checkpoint gap, so hold it only for a few short
    /// statements, and always end it.
    fn begin_read(&mut self, options: &RunOptions) -> Result<bool, SessionError> {
        let _ = options;
        Ok(false)
    }

    /// Ends the read [`begin_read`](Self::begin_read) started, if one is
    /// open. Never fails the caller: a failure to end it is logged, and the
    /// state the read held is released anyway.
    fn end_read(&mut self) {}
}
