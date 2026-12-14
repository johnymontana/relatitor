//! Reading the shared Library and committing edits without blocking GPUI.
//! A move keeps the source visible until the writer confirms delivery.
//! A rejected edit refreshes the destination before the next edit.

use gpui::{AppContext as _, Context, Task};
use relatitor_core::settings::{LibrarySaveError, SavedQuery, StoreIdentity};
use relatitor_core::shell::DatabaseId;

use super::{LibraryNotice, LibraryState, RowMenu, SavedEdit, Shell};
use crate::shell::preferences::identity;

pub(super) const SAVING: &str = "Saving the library. Try again in a moment.";

pub(super) struct PendingSave {
    source: Option<StoreIdentity>,
    _task: Task<()>,
}

impl LibraryState {
    /// A database can be closed and reopened with a new workspace id
    /// during a write. Its settings identity stays the same.
    pub(in crate::shell::tabs::query::sidebar) fn moving_from(
        &self,
        db: &relatitor_core::shell::OpenDatabase,
    ) -> bool {
        self.saving
            .as_ref()
            .and_then(|s| s.source.as_ref())
            .is_some_and(|key| key.key() == identity(db).key())
    }
}

/// Starts reading the library, the first time a Query tab shows. Cheap every
/// frame after.
pub fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.library.loaded || shell.library.loading.is_some() {
        return;
    }
    let Some(store) = shell.persist.store.clone() else {
        shell.library.loaded = true;
        return;
    };
    // The store opens a snapshot of settings.rl to read: never on the UI
    // thread.
    let reading = cx.background_spawn(async move { store.load_library() });
    shell.library.loading = Some(cx.spawn(async move |this, cx| {
        let read = reading.await;
        this.update(cx, |shell, cx| {
            shell.library.loading = None;
            shell.library.loaded = true;
            match read {
                Ok(queries) => shell.library.queries = queries,
                Err(err) => {
                    crate::log_file::notice("library: the library could not be read");
                    shell.library.failed = Some(format!("The library could not be read: {err}"));
                }
            }
            cx.notify();
        })
        .ok();
    }));
}

impl Shell {
    /// Other databases and all other settings remain editable during a move.
    pub(in crate::shell::tabs::query::sidebar) fn saved_edit_ready(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .route
            .workspace()
            .get(id)
            .is_some_and(|db| self.library.moving_from(db))
        {
            self.set_library_notice(Some(LibraryNotice::warning(SAVING)), cx);
            return false;
        }
        true
    }

    /// Edits use row indices. Invalidate the affected menus and editors
    /// whenever either list changes, including a refresh after a conflict.
    fn library_rows_changed(&mut self, source: Option<&StoreIdentity>, cx: &mut Context<Self>) {
        self.library.confirm_delete = None;
        let ids = self
            .route
            .workspace()
            .iter()
            .map(|db| {
                (
                    db.id(),
                    source.is_some_and(|source| identity(db).key() == source.key()),
                )
            })
            .collect::<Vec<_>>();
        for (id, moved) in ids {
            if moved || matches!(self.open_row_menu_of(id), Some(RowMenu::Library(_))) {
                self.close_row_menu(id, cx);
            }
            if let Some(tab) = self.query.get_mut(id) {
                if moved || matches!(tab.sidebar.editing, Some(SavedEdit::RenameLibrary(_))) {
                    tab.sidebar.editing = None;
                }
                if moved {
                    tab.sidebar.confirm_delete = None;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn change_library(
        &mut self,
        queries: Vec<SavedQuery>,
        source: Option<(DatabaseId, usize)>,
        cx: &mut Context<Self>,
    ) {
        if self.library.queries == queries {
            return;
        }
        let store = self.persist.store.clone();
        let (save, source) = if let Some((id, index)) = source {
            let Some(db) = self.route.workspace_mut().get_mut(id) else {
                return;
            };
            let key = identity(db);
            let Some(prefs) = db.preferences_mut() else {
                return;
            };
            let save = match &store {
                Some(store) => Some(store.save_library_move(&queries, &key, prefs, index)),
                None => {
                    prefs.saved_queries.remove(index);
                    None
                }
            };
            (save, Some(key))
        } else {
            (
                store.as_ref().map(|store| store.save_library(&queries)),
                None,
            )
        };
        let previous = std::mem::replace(&mut self.library.queries, queries);
        let key = source.clone();
        self.library_rows_changed(key.as_ref(), cx);
        let (Some(save), Some(store)) = (save, store) else {
            return;
        };
        let waiting = cx.background_spawn(async move {
            let result = save.wait();
            let snapshot = match source {
                Some(key) if result != Err(LibrarySaveError::Unavailable) => store
                    .load_database(&key)
                    .inspect_err(|_| {
                        crate::log_file::notice("library: the move source could not be refreshed");
                    })
                    .ok(),
                _ => None,
            };
            (result, snapshot)
        });
        let task = cx.spawn(async move |this, cx| {
            let (result, snapshot) = waiting.await;
            this.update(cx, |shell, cx| {
                let source = shell
                    .library
                    .saving
                    .take()
                    .and_then(|pending| pending.source);
                if let (Some(key), Some(prefs)) = (&source, snapshot) {
                    shell.reconcile_saved_rows(key, &prefs, cx);
                }
                if result.is_err() || source.is_some() {
                    shell.library_rows_changed(source.as_ref(), cx);
                }
                if let Err(error) = result {
                    shell.library.queries = previous;
                    shell.library_rejected(error, cx);
                }
                cx.notify();
            })
            .ok();
        });
        self.library.saving = Some(PendingSave {
            source: key,
            _task: task,
        });
    }

    fn library_rejected(&mut self, error: LibrarySaveError, cx: &mut Context<Self>) {
        let message = match error {
            LibrarySaveError::Conflict(conflict) => {
                self.library.loaded = false;
                prepare(self, cx);
                conflict.to_string()
            }
            LibrarySaveError::Unavailable => {
                "The library could not be saved. Check the settings notice.".to_owned()
            }
        };
        self.set_library_notice(Some(LibraryNotice::warning(message)), cx);
    }
}
