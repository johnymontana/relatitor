//! The settings folder for this run, chosen once at start (issue #126).
//!
//! `--settings-dir <folder>` or the `RELATITOR_SETTINGS_DIR` environment variable
//! point the app at another folder, which is created if it is missing; the flag
//! wins. Without either, the platform config folder is used. The rules are in
//! [`relatitor_core::settings::resolve_root`].
//!
//! Every code path that reads or writes settings takes its store from [`store`]:
//! the theme, the main window's layout, and the gallery through the theme. The
//! folder is printed once to standard error at start, so that the self-test's and
//! the probes' standard output stays as it was.

use std::path::{Path, PathBuf};

use gpui::{App, Global};
use relatitor_core::settings::{RootSource, SettingsStore};

/// The settings store for this run, or `None` when settings are unavailable.
struct SettingsAccess(Option<SettingsStore>);

impl Global for SettingsAccess {}

/// Chooses the settings folder for this run. Call once, before anything reads
/// settings. `flag` is the `--settings-dir` value.
pub fn init(flag: Option<PathBuf>, cx: &mut App) {
    let store = match SettingsStore::open(flag.as_deref()) {
        Ok((store, source)) => {
            eprintln!("{}", start_line(store.root(), source));
            Some(store)
        }
        Err(err) => {
            eprintln!("relatitor: settings unavailable, nothing will be saved: {err}");
            None
        }
    };
    cx.set_global(SettingsAccess(store));
}

/// The line printed at start.
fn start_line(root: &Path, source: RootSource) -> String {
    format!(
        "relatitor: settings folder {} (from {source})",
        root.display()
    )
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
            Shell::new(ShellLayout::default(), store, None, window, cx)
        });
        shell.update(cx, |shell, cx| shell.set_panel_width(Side::Left, 300., cx));
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();

        let saved = opened.load_app().unwrap().value;
        assert!(root.join("nested").join("settings.json").is_file());
        assert_eq!(saved.shell.sidebar.width, 300.);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
