//! The app's own state on this device: app settings and per-database preferences.
//!
//! Files live in the platform config folder ([`SettingsStore::open_default`]):
//!
//! ```text
//! settings.json                 app settings
//! databases/<key>.json          preferences for one store, see StoreIdentity::key
//! ```
//!
//! Each file carries a `schema_version`, is written atomically and is migrated when
//! loaded. A file that cannot be used is moved aside as `<name>.corrupt-<seconds>`,
//! a warning is logged and defaults are used.
//!
//! Secrets are not stored here. API keys go through the [`Secrets`] trait to the
//! system keychain (ADR-0034). No settings type has a field for a key, and
//! [`SecretValue`] cannot be serialized, so it cannot be written through this API:
//!
//! ```compile_fail
//! use relatitor_core::settings::SecretValue;
//! fn written_to_settings<T: serde::Serialize>(_: &T) {}
//! written_to_settings(&SecretValue::new("sk-..."));
//! ```
//!
//! A field a settings file does not define, such as an `api_key` added by hand, is
//! ignored on load and dropped on the next save.

mod app;
mod database;
mod file;
mod secrets;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

pub use app::{AppSettings, Guardrails, MAX_RECENTS, ModelChoice, ModelProvider, ThemeChoice};
pub use database::{
    AiDataSwitches, ColourSlot, DatabasePreferences, DocumentMapping, GraphStyle,
    InvalidColourSlot, LabelColours, LabelStyle, Lens, LensChoices, PropertyRef, RelationshipStyle,
    SavedQuery, StoreIdentity, TimeGrain,
};
pub use file::{Loaded, Recovery};
pub use secrets::{KeychainSecrets, MemorySecrets, SecretKey, SecretValue, Secrets, SecretsError};

use database::DatabaseFile;
use file::Migration;

/// Steps that bring an older `settings.json` up to date. Step `i` takes version
/// `i + 1` to `i + 2`; the current version is one more than the number of steps.
const APP_MIGRATIONS: &[Migration] = &[];

/// Steps that bring an older per-database file up to date, as for [`APP_MIGRATIONS`].
const DATABASE_MIGRATIONS: &[Migration] = &[];

/// The schema version this build writes for `settings.json`.
pub const APP_SCHEMA_VERSION: u64 = file::current_version(APP_MIGRATIONS);

/// The schema version this build writes for per-database files.
pub const DATABASE_SCHEMA_VERSION: u64 = file::current_version(DATABASE_MIGRATIONS);

const APP_FILE: &str = "settings.json";
const DATABASES_DIR: &str = "databases";

/// Why settings could not be read or written.
#[derive(Debug)]
pub enum SettingsError {
    /// The platform has no config folder for this user.
    NoConfigDir,
    /// A file could not be read, written or moved.
    Io { path: PathBuf, source: io::Error },
    /// Settings could not be turned into JSON.
    Serialize(serde_json::Error),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoConfigDir => f.write_str("no config folder was found for this user"),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Serialize(err) => write!(f, "settings could not be written as JSON: {err}"),
        }
    }
}

impl std::error::Error for SettingsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NoConfigDir => None,
            Self::Io { source, .. } => Some(source),
            Self::Serialize(err) => Some(err),
        }
    }
}

/// Reads and writes settings files under one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsStore {
    root: PathBuf,
}

impl SettingsStore {
    /// A store in the platform config folder: a `Relatitor` folder under Application
    /// Support on macOS, the roaming app data folder on Windows, or the XDG config
    /// folder on Linux. Nothing is created until something is saved.
    pub fn open_default() -> Result<Self, SettingsError> {
        default_root()
            .map(Self::at)
            .ok_or(SettingsError::NoConfigDir)
    }

    /// A store in `root`. Tests use a temporary folder.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder this store reads and writes.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The path of the app settings file.
    pub fn app_path(&self) -> PathBuf {
        self.root.join(APP_FILE)
    }

    /// The path of the preferences file for one store.
    pub fn database_path(&self, store: &StoreIdentity) -> PathBuf {
        self.root
            .join(DATABASES_DIR)
            .join(format!("{}.json", store.key()))
    }

    /// Loads the app settings. See [`Loaded`] for what happens to an unusable file.
    pub fn load_app(&self) -> Result<Loaded<AppSettings>, SettingsError> {
        file::load(&self.app_path(), APP_MIGRATIONS)
    }

    /// Saves the app settings atomically.
    pub fn save_app(&self, settings: &AppSettings) -> Result<(), SettingsError> {
        file::save(&self.app_path(), settings, APP_MIGRATIONS)
    }

    /// Loads the preferences for one store, or defaults if none were saved.
    pub fn load_database(
        &self,
        store: &StoreIdentity,
    ) -> Result<Loaded<DatabasePreferences>, SettingsError> {
        let path = self.database_path(store);
        let loaded: Loaded<DatabaseFile> = file::load(&path, DATABASE_MIGRATIONS)?;
        let Loaded { value, recovered } = loaded;
        if recovered.is_none() && path.exists() && value.store != *store {
            // Two identities share a key (a hash collision): start this store clean.
            log::warn!(
                "preferences file {} belongs to another store; using defaults",
                path.display()
            );
            return Ok(Loaded {
                value: DatabasePreferences::default(),
                recovered: None,
            });
        }
        Ok(Loaded {
            value: value.preferences,
            recovered,
        })
    }

    /// Saves the preferences for one store atomically.
    pub fn save_database(
        &self,
        store: &StoreIdentity,
        preferences: &DatabasePreferences,
    ) -> Result<(), SettingsError> {
        let file = DatabaseFile {
            store: store.clone(),
            preferences: preferences.clone(),
        };
        file::save(&self.database_path(store), &file, DATABASE_MIGRATIONS)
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
    fn schema_versions_start_at_one() {
        assert_eq!(APP_SCHEMA_VERSION, 1);
        assert_eq!(DATABASE_SCHEMA_VERSION, 1);
    }

    #[test]
    fn default_root_is_named_for_the_app() {
        // Reads only the environment; nothing is created.
        if let Some(root) = default_root() {
            // The folder is "Relatitor" on macOS and Windows, "relatitor" on Linux.
            let root = root.to_string_lossy().to_lowercase();
            assert!(root.contains("relatitor"), "{root:?}");
        }
    }

    #[test]
    fn database_files_live_under_databases() {
        let store = SettingsStore::at("/tmp/x");
        let id = StoreIdentity::new("/data/a.rl", None);
        assert_eq!(
            store.database_path(&id),
            Path::new("/tmp/x/databases").join(format!("{}.json", id.key()))
        );
    }
}
