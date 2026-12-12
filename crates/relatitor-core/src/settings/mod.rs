//! The app's own state on this device: app settings and per-database preferences.
//!
//! Files live in one settings folder ([`SettingsStore::open`]):
//!
//! ```text
//! settings.json                 app settings
//! databases/<key>.json          preferences for one store, see StoreIdentity::key
//! ```
//!
//! The folder is the platform config folder ([`default_root`]) unless it is
//! overridden for a run, by the app's `--settings-dir` flag or the
//! [`SETTINGS_DIR_ENV`] environment variable; the flag wins ([`resolve_root`],
//! issue #126). Tests, manual checks and agent runs use the override with a
//! temporary folder, so that they never touch the real one. The override always
//! names a folder, never a file: the Relate settings store of ADR-0051 (issue #137)
//! keeps its `.rl` file inside it. The keychain is not affected by it.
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

use std::ffi::OsStr;
use std::fmt;
use std::fs;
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
    /// The store for this run. `flag` is the app's `--settings-dir` value; the
    /// [`SETTINGS_DIR_ENV`] variable is read from the process environment and a
    /// relative path is taken from the current folder. See [`Self::open_with`].
    pub fn open(flag: Option<&Path>) -> Result<(Self, RootSource), SettingsError> {
        let env = std::env::var_os(SETTINGS_DIR_ENV);
        // Without a current folder a relative override stays relative, which the
        // operating system resolves the same way when the folder is used.
        let cwd = std::env::current_dir().unwrap_or_default();
        Self::open_with(flag, env.as_deref(), &cwd)
    }

    /// The store in the folder [`resolve_root`] chooses. An overridden folder is
    /// created, with its parents, if it is missing. The platform config folder (a
    /// `Relatitor` folder under Application Support on macOS, the roaming app data
    /// folder on Windows, or the XDG config folder on Linux) is not: nothing is
    /// created there until something is saved.
    pub fn open_with(
        flag: Option<&Path>,
        env: Option<&OsStr>,
        cwd: &Path,
    ) -> Result<(Self, RootSource), SettingsError> {
        let SettingsRoot { path, source } = resolve_root(flag, env, cwd)?;
        if source.is_override() {
            fs::create_dir_all(&path).map_err(|source| SettingsError::Io {
                path: path.clone(),
                source,
            })?;
        }
        Ok((Self::at(path), source))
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
