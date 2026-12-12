//! Why a store could not be opened or a statement did not complete.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

/// Why a store could not be opened, or a statement run or planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// Another process holds the store's writer lease. A `.rl` file cannot be
    /// read at all while its writer has it open (ADR-0006, ADR-0038).
    Locked { path: PathBuf },
    /// The store was written in a format newer than this engine reads
    /// (ADR-0005). Both versions are named.
    FormatTooNew {
        /// The store's snapshot format version.
        store_format: u64,
        /// The engine compiled into this build.
        engine_version: String,
    },
    /// Nothing is at the path.
    NotFound { path: PathBuf },
    /// Something is at the path, a file or a folder, but Relate cannot read it
    /// as a store: a file of other bytes, an empty `.rl` file, or a folder
    /// with no store in it (issue #282).
    NotAStore { path: PathBuf },
    /// The statement ran past its timeout and was stopped.
    TimedOut { limit: Duration },
    /// The statement was cancelled before it finished.
    Cancelled,
    /// The engine refused the statement: it is not valid Cypher, it writes on
    /// a read-only session, safe mode refuses its shape, or it failed while
    /// running for a reason that is the statement's.
    Rejected {
        reason: Rejection,
        /// The Neo4j status code the engine reports, for example
        /// `Neo.ClientError.Statement.SyntaxError`. `None` when the app
        /// refused the statement before the engine saw it, for example
        /// because a parameter cannot be passed to the engine.
        code: Option<String>,
        message: String,
        /// The byte range of the statement the engine located the error at,
        /// when it reports one. Relate 1.6.0 attaches one to semantic errors
        /// such as an undefined variable; a parse error gives its position in
        /// the message instead (see `crate::cypher::error_position`).
        span: Option<std::ops::Range<usize>>,
    },
    /// The store could not be read or written: a file system or storage
    /// failure, or a store that is damaged.
    Io { message: String },
    /// The session cannot do what was asked, for example follow a `.rl` file
    /// live, which the engine supports only for directory stores.
    Unsupported { message: String },
    /// The engine failed for a reason that is not the statement's.
    Engine { message: String },
    /// The session was closed before the statement finished.
    Closed,
}

/// Why the engine refused a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rejection {
    /// The statement writes, and the session is read-only (ADR-0006).
    ReadOnly,
    /// Safe mode refuses the statement's shape, for example a `MATCH` with no
    /// `LIMIT` (ADR-0031).
    SafeMode,
    /// A syntax, type or semantic error, or a failure while running that the
    /// statement caused, such as a division by zero.
    Invalid,
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Locked { path } => write!(
                f,
                "{} is locked by a writer in another process",
                path.display()
            ),
            Self::FormatTooNew {
                store_format,
                engine_version,
            } => write!(
                f,
                "this store uses snapshot format {store_format}, which is newer than \
                 Relate {engine_version} in this app can read"
            ),
            Self::NotFound { path } => write!(f, "no store was found at {}", path.display()),
            Self::NotAStore { path } => write!(f, "{} is not a Relate store", path.display()),
            Self::TimedOut { limit } => {
                write!(
                    f,
                    "the statement was stopped after {} ms",
                    limit.as_millis()
                )
            }
            Self::Cancelled => f.write_str("the statement was cancelled"),
            Self::Rejected { message, .. } => f.write_str(message),
            Self::Io { message } | Self::Unsupported { message } | Self::Engine { message } => {
                f.write_str(message)
            }
            Self::Closed => f.write_str("the session is closed"),
        }
    }
}

impl std::error::Error for SessionError {}
