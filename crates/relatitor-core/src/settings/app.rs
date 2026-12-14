//! Settings that belong to the app on this device, not to one database.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::shell::ShellLayout;

/// How many recently opened databases are remembered.
pub const MAX_RECENTS: usize = 20;

/// The default statement timeout, in seconds (ADR-0048). A timeout is always
/// on: a zero in the settings is read as this.
pub const DEFAULT_TIMEOUT_SECS: u32 = 30;

/// The app's own settings. Stored in the settings store, `settings.rl` in the
/// settings folder (ADR-0051).
///
/// Nothing here can hold a secret. The model provider and model name are kept, but the
/// API key lives in the system keychain behind [`Secrets`](super::Secrets) (ADR-0034).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// Follow the system, or force dark or light (ADR-0016).
    pub theme: ThemeChoice,
    /// Recently opened databases, most recent first (ADR-0037).
    pub recents: Vec<PathBuf>,
    /// Folders watched for databases (ADR-0037).
    pub watched_folders: Vec<PathBuf>,
    /// Sanitized Neo4j/Aura profiles. Credentials are held separately (ADR-0052).
    #[serde(skip)]
    pub connections: Vec<crate::operate::sync::Connection>,
    /// The guardrails a new query session starts with (ADR-0031).
    pub default_guardrails: Guardrails,
    /// The chosen model provider and model, if any. Never the key (ADR-0034).
    pub model: Option<ModelChoice>,
    /// Where the main window was and how wide its panels are (issue #11).
    pub shell: ShellLayout,
    /// Whether query history keeps parameter values as well as their names.
    /// Off by default: values can be personal data.
    pub history_stores_values: bool,
    /// Whether the Save name field's Keep parameter values switch opens on: the
    /// choice at the last save. On until the person first saves with it off
    /// (issue #322).
    pub saved_query_keeps_values: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            recents: Vec::new(),
            watched_folders: Vec::new(),
            connections: Vec::new(),
            default_guardrails: Guardrails::default(),
            model: None,
            shell: ShellLayout::default(),
            history_stores_values: false,
            saved_query_keeps_values: true,
        }
    }
}

impl AppSettings {
    /// Records that `path` was opened: moves it to the front of the recents, without
    /// duplicates, and keeps at most [`MAX_RECENTS`].
    pub fn push_recent(&mut self, path: impl Into<PathBuf>) {
        let path = path.into();
        self.recents.retain(|p| *p != path);
        self.recents.insert(0, path);
        self.recents.truncate(MAX_RECENTS);
    }

    /// Forgets a recently opened path.
    pub fn remove_recent(&mut self, path: &Path) {
        self.recents.retain(|p| p != path);
    }

    /// Forgets every recent path that `exists` says is gone, keeping the order of
    /// the rest, and returns the ones forgotten. The app passes [`Path::exists`]:
    /// a store is never opened to decide (ADR-0037).
    pub fn drop_missing_recents(&mut self, exists: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        let (kept, dropped) = std::mem::take(&mut self.recents)
            .into_iter()
            .partition(|path| exists(path));
        self.recents = kept;
        dropped
    }

    /// Adds a watched folder. Returns `false` if it was already watched.
    pub fn watch_folder(&mut self, path: impl Into<PathBuf>) -> bool {
        let path = path.into();
        if self.watched_folders.contains(&path) {
            return false;
        }
        self.watched_folders.push(path);
        true
    }

    /// Stops watching a folder. Returns `false` if it was not watched.
    pub fn unwatch_folder(&mut self, path: &Path) -> bool {
        let before = self.watched_folders.len();
        self.watched_folders.retain(|p| p != path);
        self.watched_folders.len() != before
    }
}

/// The theme the app uses (ADR-0016).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    /// Follow the system appearance.
    #[default]
    Auto,
    Dark,
    Light,
}

/// Query safety limits (ADR-0031). All are on by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Guardrails {
    /// Statement timeout in seconds, 30 s by default. Never 0: a timeout is
    /// always on, and 0 is read as [`DEFAULT_TIMEOUT_SECS`] (ADR-0048).
    pub timeout_secs: u32,
    /// Refuse an unbounded `MATCH` (Relate's `--safe`).
    pub safe_mode: bool,
    /// The most rows a statement returns (Relate's `--max-rows`). 0 means no limit.
    pub row_limit: u32,
}

impl Guardrails {
    /// The statement timeout. A zero `timeout_secs` gives the default, so the
    /// timeout is never off (ADR-0048).
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(u64::from(self.sanitized().timeout_secs))
    }

    /// The same guardrails with a zero timeout turned into
    /// [`DEFAULT_TIMEOUT_SECS`]. Nothing else changes: a zero row limit still
    /// means no display limit.
    pub fn sanitized(self) -> Self {
        Self {
            timeout_secs: if self.timeout_secs == 0 {
                DEFAULT_TIMEOUT_SECS
            } else {
                self.timeout_secs
            },
            ..self
        }
    }
}

impl Default for Guardrails {
    fn default() -> Self {
        Self {
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            safe_mode: true,
            row_limit: 1000,
        }
    }
}

/// A model provider the user can bring their own key for (ADR-0034).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelProvider {
    Anthropic,
    #[serde(rename = "openai")]
    OpenAi,
}

impl ModelProvider {
    /// A stable lowercase name, used in files and keychain entries.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
        }
    }
}

/// Which provider and model Ask uses. The API key is not part of this type: it is
/// read from and written to [`Secrets`](super::Secrets).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelChoice {
    pub provider: ModelProvider,
    /// The provider's model name.
    pub model: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_design() {
        let s = AppSettings::default();
        assert_eq!(s.theme, ThemeChoice::Auto);
        assert!(s.recents.is_empty());
        assert!(s.watched_folders.is_empty());
        assert_eq!(s.default_guardrails.timeout_secs, 30);
        assert!(s.default_guardrails.safe_mode);
        assert!(s.default_guardrails.row_limit > 0);
        assert!(s.model.is_none());
        assert_eq!(s.shell, ShellLayout::default());
    }

    #[test]
    fn recents_are_most_recent_first_without_duplicates() {
        let mut s = AppSettings::default();
        s.push_recent("/a.rl");
        s.push_recent("/b.rl");
        s.push_recent("/a.rl");
        assert_eq!(s.recents, [PathBuf::from("/a.rl"), PathBuf::from("/b.rl")]);
        s.remove_recent(Path::new("/a.rl"));
        assert_eq!(s.recents, [PathBuf::from("/b.rl")]);
    }

    #[test]
    fn missing_recents_are_dropped_and_returned() {
        let mut s = AppSettings::default();
        for path in ["/c.rl", "/gone", "/b", "/gone.rl", "/a.rl"] {
            s.push_recent(path);
        }
        let gone = |p: &Path| p.to_string_lossy().contains("gone");
        let dropped = s.drop_missing_recents(|p| !gone(p));
        assert_eq!(dropped, [PathBuf::from("/gone.rl"), PathBuf::from("/gone")]);
        assert_eq!(
            s.recents,
            [
                PathBuf::from("/a.rl"),
                PathBuf::from("/b"),
                PathBuf::from("/c.rl")
            ]
        );
        assert!(s.drop_missing_recents(|_| true).is_empty());
        assert_eq!(s.recents.len(), 3);
    }

    #[test]
    fn recents_are_capped() {
        let mut s = AppSettings::default();
        for i in 0..MAX_RECENTS + 5 {
            s.push_recent(format!("/db{i}.rl"));
        }
        assert_eq!(s.recents.len(), MAX_RECENTS);
        assert_eq!(
            s.recents[0],
            PathBuf::from(format!("/db{}.rl", MAX_RECENTS + 4))
        );
    }

    #[test]
    fn watched_folders_have_no_duplicates() {
        let mut s = AppSettings::default();
        assert!(s.watch_folder("/data"));
        assert!(!s.watch_folder("/data"));
        assert_eq!(s.watched_folders.len(), 1);
        assert!(s.unwatch_folder(Path::new("/data")));
        assert!(!s.unwatch_folder(Path::new("/data")));
    }

    #[test]
    fn provider_names_are_stable() {
        // Keychain entries are named after these (ADR-0034).
        assert_eq!(ModelProvider::Anthropic.as_str(), "anthropic");
        assert_eq!(ModelProvider::OpenAi.as_str(), "openai");
    }

    #[test]
    fn sanitized_turns_a_zero_timeout_into_the_default() {
        let zero = Guardrails {
            timeout_secs: 0,
            safe_mode: false,
            row_limit: 0,
        };
        assert_eq!(
            zero.sanitized(),
            Guardrails {
                timeout_secs: DEFAULT_TIMEOUT_SECS,
                safe_mode: false,
                row_limit: 0,
            }
        );
        let set = Guardrails {
            timeout_secs: 5,
            safe_mode: true,
            row_limit: 10,
        };
        assert_eq!(set.sanitized(), set);
    }

    #[test]
    fn timeout_of_zero_guardrails_is_the_default() {
        let zero = Guardrails {
            timeout_secs: 0,
            ..Guardrails::default()
        };
        assert_eq!(zero.timeout(), Duration::from_secs(30));
        let set = Guardrails {
            timeout_secs: 7,
            ..Guardrails::default()
        };
        assert_eq!(set.timeout(), Duration::from_secs(7));
        assert_eq!(Guardrails::default().timeout(), Duration::from_secs(30));
    }

    #[test]
    fn history_keeps_no_values_by_default() {
        assert!(!AppSettings::default().history_stores_values);
    }

    #[test]
    fn the_keep_values_switch_opens_on_by_default() {
        assert!(AppSettings::default().saved_query_keeps_values);
        // A serialized form without the field reads it as on too.
        let read: AppSettings = serde_json::from_str("{}").unwrap();
        assert!(read.saved_query_keeps_values);
    }
}
