//! Opening databases (issue #17): by the open dialog, by dropping paths on the
//! window, from the command line and from the recents; and switching a
//! directory store between a snapshot and following its writer live.
//!
//! Every store opens read-only, as a snapshot (ADR-0006), through
//! [`Shell::open_database`], which opens the session off the UI thread. A path
//! that is neither a folder nor a `.rl` file is turned away with a message on the
//! status bar, before an open is tried. A store that opens is recorded at the
//! front of the recents, in the settings store (ADR-0037, ADR-0051); recents
//! whose path is gone are dropped when the list loads. Listing the recents never
//! opens a store: it only asks whether each path exists.
//!
//! The mode pill switches a directory store between `Read-only · snapshot` and
//! `Read-only · live`: the new session opens off the UI thread and takes the old
//! one's place, which is then dropped off the UI thread. A `.rl` file cannot
//! follow a writer, so its pill is a label, not a control.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, PathPromptOptions, actions};
use relatitor_core::engine::RelateEngine;
use relatitor_core::session::{Session, StoreForm};
use relatitor_core::settings::AppSettings;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, Mode, OpenState, Route, absolute, open_session_with_limits,
    store_candidates,
};

use super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use super::{Shell, StatusMessage, keys};

actions!(
    database,
    [
        /// Choose a store to open, in the system's open dialog.
        OpenDatabaseDialog,
        /// Switch the database showing between a snapshot and following its
        /// writer live. Directory stores only.
        ToggleLive,
    ]
);

/// `keys` with the platform's command modifier in front (see `registry.rs`).
#[cfg(target_os = "macos")]
macro_rules! command {
    ($keys:literal) => {
        concat!("cmd-", $keys)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! command {
    ($keys:literal) => {
        concat!("ctrl-", $keys)
    };
}

/// The status bar message for paths that are not a store.
pub fn rejected_message(rejected: &[PathBuf]) -> String {
    let names: Vec<String> = rejected
        .iter()
        .map(|path| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into(),
            )
        })
        .collect();
    let what = if names.len() == 1 {
        format!("{} is not a Relate store", names[0])
    } else {
        format!("{} are not Relate stores", names.join(", "))
    };
    format!("{what}: open a folder or a .rl file")
}

/// Whether the database showing can switch between a snapshot and following
/// live: it is open, and its store is a directory (ADR-0006).
pub fn can_follow_live(route: &Route) -> bool {
    route.workspace().active().is_some_and(|db| {
        db.state() == &OpenState::Open
            && db.mode().is_read_only()
            && db
                .session()
                .is_some_and(|session| session.store().form == StoreForm::Directory)
    })
}

/// The mode a switch goes to from `mode`.
fn toggled(mode: Mode) -> Mode {
    match mode {
        Mode::ReadOnlyLive => Mode::ReadOnlySnapshot,
        _ => Mode::ReadOnlyLive,
    }
}

impl Shell {
    /// Shows the system's open dialog, for a folder or a `.rl` file, and opens
    /// what is chosen. The dialog is the platform's; only macOS is checked
    /// (ADR-0050).
    pub fn open_dialog(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| match chosen.await {
            Ok(Ok(Some(paths))) => {
                this.update(cx, |this, cx| {
                    this.open_paths(paths, cx);
                })
                .ok();
            }
            Ok(Ok(None)) | Err(_) => {}
            Ok(Err(_)) => crate::log_file::notice("open: the open dialog failed"),
        })
        .detach();
    }

    /// Opens each path that is a folder or a `.rl` file, read-only, and shows
    /// the last; tells the user on the status bar about the others. Returns the
    /// ids of the databases opened or shown. Paths are made absolute first, so
    /// the recents record where the store is.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) -> Vec<DatabaseId> {
        let (open, rejected) = store_candidates(&paths, Path::is_dir);
        if !rejected.is_empty() {
            let message = StatusMessage::warning(rejected_message(&rejected));
            self.update_status_bar(cx, |bar| bar.set_global_message(Some(message)));
        }
        open.into_iter()
            .map(|path| self.open_database(DatabaseRef::from_path(absolute(&path)), cx))
            .collect()
    }

    /// Opens a store from the recents. One that has gone since the list loaded
    /// fails to open with a message saying so.
    pub fn open_recent(&mut self, path: &Path, cx: &mut Context<Self>) -> DatabaseId {
        self.open_database(DatabaseRef::from_path(path), cx)
    }

    /// The recently opened stores, most recent first.
    pub fn recents(&self) -> &[PathBuf] {
        &self.recents
    }

    /// Reads the recents from the settings store, drops the ones whose path no
    /// longer exists and saves the list if it changed. Only asks whether each
    /// path exists: listing never opens a store (ADR-0037).
    pub(crate) fn load_recents(&mut self, cx: &mut Context<Self>) {
        let Some(store) = &self.persist.store else {
            return;
        };
        let mut app = store.load_app();
        let dropped = app.drop_missing_recents(Path::exists);
        if !dropped.is_empty() {
            store.update_app(|settings| {
                settings.drop_missing_recents(|path| !dropped.iter().any(|gone| gone == path));
            });
        }
        self.recents = app.recents;
        cx.notify();
    }

    /// Records that the store at `path` opened: it goes to the front of the
    /// recents, here and in the settings store.
    pub(super) fn record_recent(&mut self, path: PathBuf) {
        let path = absolute(&path);
        if let Some(store) = &self.persist.store {
            let saved = path.clone();
            store.update_app(|settings| settings.push_recent(saved));
        }
        let mut list = AppSettings {
            recents: std::mem::take(&mut self.recents),
            ..AppSettings::default()
        };
        list.push_recent(path);
        self.recents = list.recents;
    }

    /// Switches the database showing between a snapshot and following its
    /// writer live, if its store is a directory. The new session opens off the
    /// UI thread; until it has, the old one stays. If it cannot open, the old
    /// session stays and the status bar says why.
    pub fn toggle_live(&mut self, cx: &mut Context<Self>) {
        if !can_follow_live(&self.route) {
            return;
        }
        let Some(db) = self.route.workspace().active() else {
            return;
        };
        let (id, mode) = (db.id(), toggled(db.mode()));
        self.switch_mode(id, mode, cx);
    }

    /// Switches database `id` to following its writer live, if it is open, its
    /// store is a directory and it does not follow it already. Serving
    /// read-write does this once the server answers (ADR-0054). Returns
    /// whether a switch began.
    pub(crate) fn follow_live(&mut self, id: DatabaseId, cx: &mut Context<Self>) -> bool {
        let can = self.route.workspace().get(id).is_some_and(|db| {
            db.state() == &OpenState::Open
                && db.mode() == Mode::ReadOnlySnapshot
                && db
                    .session()
                    .is_some_and(|session| session.store().form == StoreForm::Directory)
        });
        if can {
            self.switch_mode(id, Mode::ReadOnlyLive, cx);
        }
        can
    }

    /// Opens a new session of database `id` in `mode` off the UI thread and
    /// swaps it in; until it has, the old one stays. If it cannot open, the
    /// old session stays and the status bar says why.
    fn switch_mode(&mut self, id: DatabaseId, mode: Mode, cx: &mut Context<Self>) {
        let Some(db) = self.route.workspace().get(id) else {
            return;
        };
        let database = db.database().clone();
        // The new session keeps the safe mode the old one had.
        let safe_mode = db.session().is_none_or(Session::safe_mode);
        let limits = db.session().map(Session::limit_choices).unwrap_or_default();
        let Some(op) = self.begin_notice(id, cx) else {
            return;
        };
        let opening = cx.background_spawn(async move {
            open_session_with_limits(&RelateEngine, &database, mode, safe_mode, limits)
        });
        cx.spawn(async move |this, cx| {
            let mut result = Some(opening.await);
            let unwanted = this
                .update(cx, |this, cx| {
                    cx.notify();
                    match result.take().expect("taken once") {
                        Ok(session) => {
                            this.set_notice(op, None, cx);
                            match this.route.workspace_mut().swap_session(id, session, mode) {
                                Ok(old) => old,
                                // Closed or closing meanwhile: nobody wants it.
                                Err(session) => Some(*session),
                            }
                        }
                        Err(err) => {
                            let message = StatusMessage::warning(format!(
                                "Could not switch to {}: {err}",
                                mode.label()
                            ));
                            this.set_notice(op, Some(message), cx);
                            None
                        }
                    }
                })
                .ok()
                .flatten()
                // The shell is gone: nobody wants the session.
                .or_else(|| result.take().and_then(Result::ok));
            if let Some(session) = unwanted {
                // Dropping a session waits for its thread: not on the UI thread.
                cx.background_spawn(async move { drop::<Session>(session) })
                    .detach();
            }
        })
        .detach();
    }
}

/// The actions that open a database and switch how it is followed. Both are
/// `--read-only` in Relate (`docs/design/cli-map.md`).
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(
        ActionEntry::new::<OpenDatabaseDialog>(
            "database.open",
            "Open a database…",
            ActionScope::Always,
            MapsTo::Relate("--read-only"),
        )
        .shortcut(command!("o"), None, keys("⌘O", "Ctrl+O")),
    )?;
    r.register(ActionEntry::new::<ToggleLive>(
        "database.toggle_live",
        "Follow the writer live, or return to a snapshot",
        ActionScope::Database,
        MapsTo::Relate("--read-only"),
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests;
