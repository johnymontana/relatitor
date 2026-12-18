//! The app's own state on this device: app settings, and preferences and query
//! history per database (ADR-0051).
//!
//! Everything is kept in one single-file Relate store, `settings.rl`, in the
//! settings folder ([`SettingsStore`]). The folder is the platform config folder
//! ([`default_root`]) unless it is overridden for a run, by the app's
//! `--settings-dir` flag or the [`SETTINGS_DIR_ENV`] environment variable; the
//! flag wins ([`resolve_root`], issue #126). Tests, manual checks and agent runs
//! use the override with a temporary folder, so that they never touch the real
//! one. The override always names a folder, never a file. The keychain is not
//! affected by it. No JSON settings file is read or written.
//!
//! # Reading and writing
//!
//! The app is the store's only writer. It reads from a read-only snapshot,
//! which is closed again at once, and takes the writer lease only for each
//! save, on the store's own thread; saves queued meanwhile are combined. A
//! `.rl` cannot be opened at all while a writer holds it, and a writer cannot
//! take it while a reader has it open, so both are held only for moments. The
//! app settings are read once, before the first window, and kept in memory.
//! A save writes only the fields its handle changed, merged under the writer
//! lease with what the store holds, so it never turns back a setting another
//! handle on the same folder saved (issue #245, `merge.rs`). Every statement is a constant in `model.rs`; values always go in as
//! parameters.
//!
//! # The graph
//!
//! ```text
//! (:SettingsSchema {version})                 one node; absent means version 0
//! (:Neo4jConnection {id, name, uri, username, database, plain, saved, order})
//! (:AppSettings {theme, timeout_secs, safe_mode, row_limit,
//!                graph_bytes, traversal_depth, expression_bytes, workspace_bytes,  version 12 (#88)
//!                model_provider, model_name, history_stores_values,
//!                window_x, window_y, window_width, window_height, window_maximized,
//!                sidebar_width, sidebar_collapsed, inspector_width, inspector_collapsed,
//!                saved_query_keeps_values})        absent reads as true (issue #322)
//! (:Recent {path, order})                     most recent first, by order
//! (:WatchedFolder {path, order})
//! (:Database {key, path, store_id, embedding_model, tags,    tags added in version 7 (#76)
//!             fleet_json,                                   version 13 (AF1, AF22, AF18)
//!             document_label, chunk_label, chunk_to_document, next_chunk, chunk_to_entity,
//!             dismissed_findings, remote_images, place_dots})  ids of places to keep as dots (#97)
//!   -[:HAS_LABEL_COLOUR]->       (:LabelColour {label, slot})            slot 0 to 7
//!   -[:HAS_LABEL_STYLE]->        (:LabelStyle {label, caption, size_by, colour_by,
//!                                              size, neutral})        size, neutral: version 2
//!   -[:HAS_RELATIONSHIP_STYLE]-> (:RelationshipStyle {type, caption, width_by, width})
//!                                                                     width: version 2
//!   -[:HAS_SAVED_QUERY]->        (:SavedQuery {name, description, statement, order,
//!                                              keeps_values})
//!                                  -[:HAS_PARAMETER]-> (:SavedParameter {name, value_json, order})
//!                                  keeps_values absent reads as true; value_json absent
//!                                  when keeps_values is false (issue #273); description
//!                                  version 5 (issue #54), absent reads as ""
//!   -[:HAS_LENSES]->             (:Lenses {last_lens, map_point_label, map_point_property,
//!                                          time_date_label, time_date_property, time_grain,
//!                                          vectors_label, vectors_property, vectors_colour_by})
//!   -[:HAS_AI_DATA]->            (:AiData {sample_values, result_rows})
//!   -[:HAS_GUARDRAILS]->         (:QueryGuardrails {timeout_ms, safe_mode, row_limit, all_rows})
//!                                  version 3 (issue #276); each absent, and following the
//!                                  defaults, until that pill is changed for the database
//!                                  (version 4, issue #321); row_limit absent when all_rows
//!   -[:HAS_ONTOLOGY_VERSION]->(:OntologyVersion {seq, at_ms, document})   version 6 (issue #64)
//!   -[:HAS_HISTORY]->            (:HistoryEntry {seq, statement, at_ms, duration_ms, rows,
//!                                                outcome, error, parameter_names,
//!                                                parameter_values_json})
//! (:LibraryQuery {name, description, statement, order, keeps_values})
//!   -[:HAS_PARAMETER]->          (:SavedParameter {name, value_json, order})
//!                                  version 5 (issue #54): the library of saved queries,
//!                                  kept for every database; values kept as a SavedQuery's
//! (:Composition {key, ontology_name, updated_at})        version 14 (graph composition)
//!   -[:HAS_SOURCE]->             (:CompositionSource {path, store_key, checkpoint_lsn,
//!                                                     composed_at})
//!   -[:HAS_ACCEPTED_MATCH]->     (:AcceptedMatch {label, left_path, left_text, left_keys_json,
//!                                                 right_path, right_text, right_keys_json,
//!                                                 score, model, accepted_at})
//! ```
//!
//! A `Database` is found by [`StoreIdentity::key`], and its `path` and
//! `store_id` are checked, so a key shared by two stores through a hash
//! collision never gives one the other's data. An identity with a store id is
//! keyed and matched by the id alone, and reads fall back to what was saved
//! under its path alone (issue #224). Saving a database's preferences
//! replaces its owned nodes in one transaction and keeps its history and its
//! guardrails. The guardrails are saved on their own, a small write that
//! replaces only the `QueryGuardrails` node (issue #276); it holds only the
//! pills changed for that database (issue #321). The library of saved queries
//! merges by name under the writer lease. Only edits to the same query take
//! the last save (issue #386). History is capped at
//! [`MAX_HISTORY_PER_DATABASE`] entries per database, newest kept.
//! `fleet_json` holds the typed [`FleetPreferences`], including the file
//! observation, check times and evidence roles. Its name, ontology check
//! and mapping are merged independently under the lease. A `Composition` is
//! found by [`Composition::key`] of its ontology name, and saving one
//! replaces its sources and accepted matches.
//! Parameter values are stored only when
//! [`AppSettings::history_stores_values`] is on, and a saved query's only when
//! it was saved with Keep parameter values on. A typed parameter value is kept
//! as the JSON of [`crate::result::Value`], which names its type. Paths are
//! stored as text; a path that is not valid Unicode loses its invalid parts.
//! A property that is absent or of the wrong type reads as its default.
//!
//! # Versions and failures
//!
//! The schema version is [`SCHEMA_VERSION`]. An older store is migrated in one
//! transaction (`migrate.rs`). When the store cannot be used, the app runs on
//! defaults and [`SettingsStore::notice`] says why ([`SettingsNotice`]):
//!
//! - held by another process: retried for about half a second, then no saving;
//! - written by a newer app (a higher schema version) or a newer engine: left
//!   untouched, no saving;
//! - not readable as a store: moved aside as `settings.rl.corrupt-<seconds>`,
//!   and saving starts a new store;
//! - a file this process may not open: left untouched, no saving.
//!
//! Secrets are not stored here. API keys go through the [`Secrets`] trait to the
//! system keychain (ADR-0034). No settings type has a field for a key, and
//! [`SecretValue`] cannot be serialized:
//!
//! ```compile_fail
//! use relatitor_core::settings::SecretValue;
//! fn written_to_settings<T: serde::Serialize>(_: &T) {}
//! written_to_settings(&SecretValue::new("sk-..."));
//! ```

mod app;
mod database;
mod guardrails;
mod merge;
mod migrate;
mod model;
mod notice;
mod secrets;
mod store;
mod writer;

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub use app::{
    AppSettings, DEFAULT_TIMEOUT_SECS, Guardrails, MAX_RECENTS, ModelChoice, ModelProvider,
    ThemeChoice,
};
pub use database::{
    AcceptedMatch, AiDataSwitches, ColourSlot, Composition, CompositionSource, DatabaseGuardrails,
    DatabasePreferences, DocumentMapping, FleetEdit, FleetPreferences, GraphStyle, HistoryEntry,
    HistoryOutcome, InvalidColourSlot, LabelColours, LabelStyle, Lens, LensChoices,
    MAX_HISTORY_PER_DATABASE, MAX_ONTOLOGY_VERSIONS, MatchEnd, OntologyVersion, PropertyRef,
    RelationshipStyle, RememberedRowLimit, SavedParameter, SavedQuery, StoreIdentity, TimeGrain,
};
pub use merge::{LibraryConflict, LibraryMove};
pub use migrate::SCHEMA_VERSION;
pub use notice::SettingsNotice;
pub use secrets::{KeychainSecrets, MemorySecrets, SecretKey, SecretValue, Secrets, SecretsError};
pub use store::{
    LibraryReceipt, LibrarySave, LibrarySaveError, LibrarySource, STORE_FILE, SettingsStore,
};

use crate::session::SessionError;

/// The environment variable that overrides the settings folder for a run. The
/// app's `--settings-dir` flag does the same and wins over it.
pub const SETTINGS_DIR_ENV: &str = "RELATITOR_SETTINGS_DIR";

/// Where the settings folder for a run came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootSource {
    /// The app's `--settings-dir` flag.
    Flag,
    /// The [`SETTINGS_DIR_ENV`] environment variable.
    Environment,
    /// The platform config folder, [`default_root`].
    Platform,
}

impl RootSource {
    /// Whether the folder was given for this run rather than being the platform's.
    pub fn is_override(self) -> bool {
        !matches!(self, Self::Platform)
    }
}

impl fmt::Display for RootSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Flag => "--settings-dir",
            Self::Environment => SETTINGS_DIR_ENV,
            Self::Platform => "the platform",
        })
    }
}

/// The settings folder for a run, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsRoot {
    /// The folder. Absolute when it came from an override; not canonicalized,
    /// because it may not exist yet.
    pub path: PathBuf,
    /// Where the folder came from.
    pub source: RootSource,
}

/// Chooses the settings folder for a run. Reads nothing from the process: the
/// caller passes the flag's value, the environment variable's value and the
/// current folder, so every rule can be tested on any platform.
///
/// - The flag wins over the environment variable.
/// - An empty environment variable is ignored.
/// - A relative path is taken from `cwd`.
/// - With neither, the platform config folder, or [`SettingsError::NoConfigDir`].
pub fn resolve_root(
    flag: Option<&Path>,
    env: Option<&OsStr>,
    cwd: &Path,
) -> Result<SettingsRoot, SettingsError> {
    let given = flag.map(|path| (path, RootSource::Flag)).or_else(|| {
        env.filter(|value| !value.is_empty())
            .map(|value| (Path::new(value), RootSource::Environment))
    });
    match given {
        Some((path, source)) => Ok(SettingsRoot {
            path: cwd.join(path),
            source,
        }),
        None => default_root()
            .map(|path| SettingsRoot {
                path,
                source: RootSource::Platform,
            })
            .ok_or(SettingsError::NoConfigDir),
    }
}

/// Why settings could not be read or written.
#[derive(Debug)]
pub enum SettingsError {
    /// The platform has no config folder for this user.
    NoConfigDir,
    /// A folder could not be created.
    Io { path: PathBuf, source: io::Error },
    /// The settings store could not be opened or read.
    Engine(SessionError),
    /// A settings row did not contain the expected value types.
    Decode(&'static str),
    /// Saving has stopped for this run; the notice says why.
    Unavailable(SettingsNotice),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoConfigDir => f.write_str("no config folder was found for this user"),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Engine(err) => write!(f, "the settings store could not be read: {err}"),
            Self::Decode(field) => write!(f, "the settings store contains invalid {field}"),
            Self::Unavailable(notice) => f.write_str(&notice.message()),
        }
    }
}

impl std::error::Error for SettingsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Engine(err) => Some(err),
            Self::NoConfigDir | Self::Decode(_) | Self::Unavailable(_) => None,
        }
    }
}

/// The platform config folder for Relatitor, if the platform has one.
pub fn default_root() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "Relatitor").map(|dirs| dirs.config_dir().to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_root_is_named_for_the_app() {
        // Reads only the environment; nothing is created.
        if let Some(root) = default_root() {
            // The folder is "Relatitor" on macOS and Windows, "relatitor" on Linux.
            let root = root.to_string_lossy().to_lowercase();
            assert!(root.contains("relatitor"), "{root:?}");
        }
    }

    /// An absolute folder on every platform, for the resolver tests. Nothing is
    /// created there: the resolver only joins paths.
    fn cwd() -> PathBuf {
        std::env::temp_dir().join("relatitor-resolve-cwd")
    }

    #[test]
    fn the_flag_wins_over_the_environment() {
        let flag = cwd().join("from-flag");
        let env = cwd().join("from-env");
        let root = resolve_root(Some(&flag), Some(env.as_os_str()), &cwd()).unwrap();
        assert_eq!(root.path, flag);
        assert_eq!(root.source, RootSource::Flag);
    }

    #[test]
    fn the_environment_is_used_without_a_flag() {
        let env = cwd().join("from-env");
        let root = resolve_root(None, Some(env.as_os_str()), &cwd()).unwrap();
        assert_eq!(root.path, env);
        assert_eq!(root.source, RootSource::Environment);
    }

    #[test]
    fn an_empty_environment_variable_is_ignored() {
        let root = resolve_root(None, Some(OsStr::new("")), &cwd());
        match default_root() {
            Some(platform) => {
                let root = root.unwrap();
                assert_eq!(root.path, platform);
                assert_eq!(root.source, RootSource::Platform);
            }
            None => assert!(matches!(root, Err(SettingsError::NoConfigDir))),
        }
    }

    #[test]
    fn relative_paths_are_taken_from_the_current_folder() {
        let rel = Path::new("rel").join("settings");
        let root = resolve_root(Some(&rel), None, &cwd()).unwrap();
        assert_eq!(root.path, cwd().join("rel").join("settings"));
        assert!(root.path.is_absolute());

        let root = resolve_root(None, Some(rel.as_os_str()), &cwd()).unwrap();
        assert_eq!(root.path, cwd().join("rel").join("settings"));
        assert_eq!(root.source, RootSource::Environment);
    }

    #[test]
    fn without_an_override_the_platform_folder_is_used() {
        let root = resolve_root(None, None, &cwd());
        match default_root() {
            Some(platform) => {
                let root = root.unwrap();
                assert_eq!(root.path, platform);
                assert_eq!(root.source, RootSource::Platform);
                assert!(!root.source.is_override());
            }
            None => assert!(matches!(root, Err(SettingsError::NoConfigDir))),
        }
    }

    #[test]
    fn sources_name_themselves_for_the_start_up_line() {
        assert_eq!(RootSource::Flag.to_string(), "--settings-dir");
        assert_eq!(
            RootSource::Environment.to_string(),
            "RELATITOR_SETTINGS_DIR"
        );
        assert_eq!(RootSource::Platform.to_string(), "the platform");
        assert!(RootSource::Flag.is_override());
        assert!(RootSource::Environment.is_override());
    }
}
