//! What the shell tells the user when the settings store could not be used as
//! normal. The status bar shows it (issue #134).

use std::path::PathBuf;

/// Why the settings store is not being used as normal this run. One value at
/// a time: the first problem found is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsNotice {
    /// Another process, usually another Relatitor, holds the store. The app
    /// ran on defaults or stopped saving after a few retries.
    Locked { path: PathBuf },
    /// The store could not be read as a store. It was moved to `moved_to` and
    /// the app started from defaults. Saving goes on, into a new store.
    MovedAside { moved_to: PathBuf, reason: String },
    /// The store was written by a newer Relatitor, with a settings schema
    /// newer than this build's. It is left untouched.
    NewerApp { found: u64, supported: u64 },
    /// The store was written by a newer Relate engine than the one in this
    /// build. It is left untouched.
    NewerEngine { message: String },
    /// The store could not be read or written for another reason, such as the
    /// file's permissions. It is left untouched.
    Unavailable { message: String },
}

impl SettingsNotice {
    /// One plain sentence for the status bar.
    pub fn message(&self) -> String {
        match self {
            Self::Locked { path } => format!(
                "Settings are not being saved: another process, such as another Relatitor, \
                 is using {}.",
                path.display()
            ),
            Self::MovedAside { moved_to, reason } => format!(
                "Settings could not be read ({reason}) and were reset; the old file is {}.",
                moved_to.display()
            ),
            Self::NewerApp { found, supported } => format!(
                "Settings were saved by a newer Relatitor (schema {found}, this app reads up to \
                 {supported}); using defaults and not saving."
            ),
            Self::NewerEngine { message } => {
                format!(
                    "Settings were saved by a newer Relate ({message}); using defaults and not saving."
                )
            }
            Self::Unavailable { message } => {
                format!("Settings are unavailable ({message}); using defaults and not saving.")
            }
        }
    }

    /// Whether the app stops saving settings for the rest of the run.
    pub fn saves_disabled(&self) -> bool {
        !matches!(self, Self::MovedAside { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<SettingsNotice> {
        vec![
            SettingsNotice::Locked {
                path: PathBuf::from("settings.rl"),
            },
            SettingsNotice::MovedAside {
                moved_to: PathBuf::from("settings.rl.corrupt-1"),
                reason: "not a store".into(),
            },
            SettingsNotice::NewerApp {
                found: 9,
                supported: 1,
            },
            SettingsNotice::NewerEngine {
                message: "format 99".into(),
            },
            SettingsNotice::Unavailable {
                message: "permission denied".into(),
            },
        ]
    }

    #[test]
    fn only_a_moved_aside_store_keeps_saving() {
        let disabled: Vec<bool> = all().iter().map(SettingsNotice::saves_disabled).collect();
        assert_eq!(disabled, [true, false, true, true, true]);
    }

    #[test]
    fn each_message_is_one_sentence_naming_its_cause() {
        for notice in all() {
            let text = notice.message();
            assert!(text.ends_with('.'), "{text}");
            assert!(!text.contains('\n'), "{text}");
        }
        assert!(all()[0].message().contains("settings.rl"));
        assert!(all()[1].message().contains("settings.rl.corrupt-1"));
        assert!(all()[2].message().contains("schema 9"));
        assert!(all()[3].message().contains("format 99"));
        assert!(all()[4].message().contains("permission denied"));
    }
}
