//! Translate embedded engine errors into the session error vocabulary.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::ENGINE_VERSION;
use crate::session::{Rejection, SessionError};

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
