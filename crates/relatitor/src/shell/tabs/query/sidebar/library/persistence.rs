//! Reading the shared Library and committing edits without blocking GPUI.
//! A move publishes both lists optimistically. A rejected move restores
//! the source and reloads the destination before accepting the next edit.

use gpui::{AppContext as _, Context, Task};
use relatitor_core::settings::{LibrarySaveError, SavedQuery};
use relatitor_core::shell::DatabaseId;

use super::{LibraryNotice, RowMenu, SavedEdit, Shell};
use crate::shell::style::identity;

pub(super) const SAVING: &str = "Saving the library. Try again in a moment.";

pub(super) struct PendingSave {
    source: Option<DatabaseId>,
    _task: Task<()>,
}

struct MovedRow {
    id: DatabaseId,
    index: usize,
    query: SavedQuery,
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
        if self.library.saving.as_ref().and_then(|s| s.source) == Some(id) {
            self.set_library_notice(Some(LibraryNotice::warning(SAVING)), cx);
            return false;
        }
        true
    }

    /// Edits use row indices. Invalidate the affected menus and editors
    /// whenever either list changes, including a refresh after a conflict.
    fn library_rows_changed(&mut self, source: Option<DatabaseId>, cx: &mut Context<Self>) {
        self.library.confirm_delete = None;
        let ids = self
            .route
            .workspace()
            .iter()
            .map(|db| db.id())
            .collect::<Vec<_>>();
        for id in ids {
            let moved = Some(id) == source;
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
        let store = self.persist.store.as_ref();
        let (save, moved) = if let Some((id, index)) = source {
            let Some(db) = self.route.workspace_mut().get_mut(id) else {
                return;
            };
            let key = identity(db);
            let Some(prefs) = db.preferences_mut() else {
                return;
            };
            let save = store.map(|store| store.save_library_move(&queries, &key, prefs, index));
            let query = prefs.saved_queries.remove(index);
            (save, Some(MovedRow { id, index, query }))
        } else {
            (store.map(|store| store.save_library(&queries)), None)
        };
        let previous = std::mem::replace(&mut self.library.queries, queries);
        let source = moved.as_ref().map(|m| m.id);
        self.library_rows_changed(source, cx);
        let Some(save) = save else { return };
        let waiting = cx.background_spawn(async move { save.wait() });
        let task = cx.spawn(async move |this, cx| {
            let result = waiting.await;
            this.update(cx, |shell, cx| {
                shell.library.saving = None;
                if let Err(error) = result {
                    shell.library.queries = previous;
                    shell.library_rows_changed(source, cx);
                    shell.library_rejected(error, moved, cx);
                }
                cx.notify();
            })
            .ok();
        });
        self.library.saving = Some(PendingSave {
            source,
            _task: task,
        });
    }

    fn library_rejected(
        &mut self,
        error: LibrarySaveError,
        moved: Option<MovedRow>,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = moved {
            // Reconcile the shell with the writer's restored base, including
            // any unrelated preferences queued before this notification.
            self.change_preferences(
                row.id,
                move |prefs| {
                    prefs
                        .saved_queries
                        .insert(row.index.min(prefs.saved_queries.len()), row.query);
                },
                cx,
            );
        }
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
