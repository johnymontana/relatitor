//! The settings folder for this run, chosen once at start (issue #126).
//!
//! `--settings-dir <folder>` or the `RELATITOR_SETTINGS_DIR` environment variable
//! point the app at another folder, which is created if it is missing; the flag
//! wins. Without either, the platform config folder is used. The rules are in
//! [`relatitor_core::settings::resolve_root`].
//!
//! Every code path that reads or writes settings takes its store from [`store`]:
//! the theme, the main window's layout, and the gallery through the theme. The
//! store is `settings.rl` in the folder (ADR-0051); saves are queued and written on
//! its own thread, and quitting waits for them. The
//! folder is printed once to standard error at start, so that the self-test's and
//! the probes' standard output stays as it was. The log file is opened in the
//! folder first ([`crate::log_file`]), so the folder line is its first notice.

use std::path::{Path, PathBuf};
use std::sync::Once;

use gpui::{App, Global};
use relatitor_core::settings::{RootSource, SettingsNotice, SettingsStore};

/// The settings store for this run, or `None` when settings are unavailable.
struct SettingsAccess(Option<SettingsStore>);

impl Global for SettingsAccess {}

/// Chooses the settings folder for this run. Call once, before anything reads
/// settings. `flag` is the `--settings-dir` value.
pub fn init(flag: Option<PathBuf>, cx: &mut App) {
    let store = match SettingsStore::open(flag.as_deref()) {
        Ok((store, source)) => {
            // The log first, so that the folder line is its first notice.
            crate::log_file::init(store.root());
            crate::log_file::notice(&start_line(store.root(), source));
            Some(store)
        }
        Err(err) => {
            // No folder, so no log: this goes to standard error only.
            crate::log_file::notice(&format!(
                "settings unavailable, nothing will be saved: {err}"
            ));
            None
        }
    };
    if let Some(store) = store.clone() {
        // Saves are written on the store's own thread. On quit, wait for them,
        // so a theme chosen in the gallery a moment before is not lost.
        cx.on_app_quit(move |_| {
            flush_on_quit(&store);
            async {}
        })
        .detach();
    }
    cx.set_global(SettingsAccess(store));
}

// Saving stays disabled for the rest of the run. The initial read and both
// quit handlers can discover the same failure. Report it only once (#470).
static SAVING_DISABLED: Once = Once::new();

/// Waits for queued saves. The shell queues its last layout on quit, so both
/// it and the app must flush, whichever runs first. Returns whether it worked.
pub fn flush_on_quit(store: &SettingsStore) -> bool {
    if store.flush().is_err() {
        SAVING_DISABLED.call_once(|| crate::log_file::notice("settings: not saved on quit"));
        return false;
    }
    true
}

/// Reports the first read. Moving a file aside still allows a later save.
pub fn report_store_notice(notice: &SettingsNotice) {
    let report = || crate::log_file::notice(&store_notice_line(notice));
    if notice.saves_disabled() {
        SAVING_DISABLED.call_once(report);
    } else {
        report();
    }
}

/// Keep paths and schema numbers, but leave free-form engine errors in the UI.
fn store_notice_line(notice: &SettingsNotice) -> String {
    match notice {
        SettingsNotice::Locked { .. } | SettingsNotice::NewerApp { .. } => notice.message(),
        SettingsNotice::MovedAside { moved_to, .. } => format!(
            "Settings could not be read and were reset. The old file is {}.",
            moved_to.display()
        ),
        SettingsNotice::NewerEngine { .. } => {
            "Settings were saved by a newer Relate. Using defaults and not saving.".into()
        }
        SettingsNotice::Unavailable { .. } => {
            "Settings are unavailable. Using defaults and not saving.".into()
        }
    }
}

/// The notice printed at start, after `relatitor: `.
fn start_line(root: &Path, source: RootSource) -> String {
    format!("settings folder {} (from {source})", root.display())
}

/// The settings store for this run: the one function every settings path uses.
/// `None` when settings are unavailable, or when [`init`] was not called, as in
/// headless tests, so nothing is read from or written to disk.
pub fn store(cx: &App) -> Option<SettingsStore> {
    cx.try_global::<SettingsAccess>()
        .and_then(|access| access.0.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use relatitor_core::settings::STORE_FILE;

    #[test]
    fn settings_log_omits_engine_error_text() {
        let detail =
            "RETURN $name AS private_statement\nname=private_value\nRELATE_AUTH=private_key";
        for notice in [
            SettingsNotice::MovedAside {
                moved_to: PathBuf::from("settings.rl.corrupt-1"),
                reason: detail.into(),
            },
            SettingsNotice::NewerEngine {
                message: detail.into(),
            },
            SettingsNotice::Unavailable {
                message: detail.into(),
            },
        ] {
            let line = store_notice_line(&notice);
            assert!(line.starts_with("Settings "), "{line}");
            assert!(!line.contains("private_"), "{line}");
        }
    }

    #[test]
    fn the_start_line_names_the_folder_and_its_source() {
        let root = std::env::temp_dir().join("rt-settings");
        let line = start_line(&root, RootSource::Flag);
        assert!(line.contains(&root.display().to_string()), "{line}");
        assert!(line.ends_with("(from --settings-dir)"), "{line}");
        assert!(
            start_line(&root, RootSource::Environment).ends_with("(from RELATITOR_SETTINGS_DIR)")
        );
        assert!(start_line(&root, RootSource::Platform).ends_with("(from the platform)"));
    }

    #[gpui::test]
    fn without_init_there_is_no_store(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| assert!(store(cx).is_none()));
    }

    #[gpui::test]
    fn the_store_given_at_start_is_the_one_returned(cx: &mut gpui::TestAppContext) {
        let root = std::env::temp_dir().join("rt-settings-never-created");
        cx.update(|cx| {
            cx.set_global(SettingsAccess(Some(SettingsStore::at(&root))));
            assert_eq!(
                store(cx).map(|s| s.root().to_path_buf()),
                Some(root.clone())
            );
        });
        assert!(!root.exists(), "nothing is created by asking for the store");
    }

    /// The main window's layout is written under the folder this module gives,
    /// as it is when the app runs with `--settings-dir`.
    #[gpui::test]
    fn the_layout_is_saved_in_the_chosen_folder(cx: &mut gpui::TestAppContext) {
        use crate::shell::{Shell, Side};
        use relatitor_core::settings::ThemeChoice;
        use relatitor_core::shell::ShellLayout;

        let root = std::env::temp_dir().join(format!(
            "relatitor-settings-dir-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let (opened, source) =
            SettingsStore::open_with(Some(&root.join("nested")), None, &root).unwrap();
        assert_eq!(source, RootSource::Flag);
        cx.update(|cx| {
            crate::theme::init_for_tests(ThemeChoice::Dark, cx);
            crate::ui::init(cx);
            cx.set_global(SettingsAccess(Some(opened.clone())));
        });

        let store = cx.update(|cx| store(cx));
        let (shell, cx) = cx.add_window_view(|window, cx| {
            Shell::new(
                ShellLayout::default(),
                store,
                crate::shell::SurfacePolicy::Never,
                window,
                cx,
            )
        });
        shell.update(cx, |shell, cx| shell.set_panel_width(Side::Left, 300., cx));
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();

        opened.flush().unwrap();
        let folder = root.join("nested");
        assert!(folder.join(STORE_FILE).is_file());
        let saved = SettingsStore::at(&folder).load_app();
        assert_eq!(saved.shell.sidebar.width, 300.);
        // The store is the only file: no JSON settings are written.
        let names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, [STORE_FILE]);
        assert!(!folder.join("settings.json").exists());
        drop(opened);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A theme chosen in the app is saved in the store, beside the layout, and no
    /// JSON file is written.
    #[gpui::test]
    fn the_theme_is_saved_in_the_store_not_in_json(cx: &mut gpui::TestAppContext) {
        use relatitor_core::settings::ThemeChoice;

        let dir = temp_folder("theme");
        let store = SettingsStore::at(&dir);
        cx.update(|cx| {
            cx.set_global(SettingsAccess(Some(store.clone())));
            crate::theme::init(None, cx);
            crate::theme::set_choice(ThemeChoice::Light, cx);
        });
        store.flush().unwrap();
        assert_eq!(SettingsStore::at(&dir).load_app().theme, ThemeChoice::Light);
        assert!(!dir.join("settings.json").exists());
        assert!(dir.join(STORE_FILE).is_file());
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A new folder name under the system's temporary folder, not created.
    fn temp_folder(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "relatitor-settings-dir-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ))
    }
}
