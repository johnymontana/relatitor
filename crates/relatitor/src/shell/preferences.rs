//! Database preferences across the shell. Views edit only the fields
//! they own. An asynchronous refresh can finish after another view's edit.

use gpui::{AppContext as _, Context};
use relatitor_core::query::history::store_identity;
use relatitor_core::settings::{DatabasePreferences, StoreIdentity};
use relatitor_core::shell::{DatabaseId, OpenDatabase, PreferencesState};

use super::Shell;

/// The settings key of `db`'s store, the one its history is kept under.
pub(super) fn identity(db: &OpenDatabase) -> StoreIdentity {
    store_identity(db.database())
}

pub(super) fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(db) = shell.route.workspace().active()
        && db.preferences() == &PreferencesState::NotLoaded
    {
        load(shell, db.id(), cx);
    }
}

/// Starts reading database `id`'s preferences, off the UI thread.
fn load(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let store = shell.persist.store.clone();
    let Some(db) = shell.route.workspace_mut().get_mut(id) else {
        return;
    };
    let Some(store) = store else {
        // No settings store: the defaults, never saved.
        db.set_preferences(PreferencesState::Loaded(Box::default()));
        return;
    };
    let key = identity(db);
    db.set_preferences(PreferencesState::Loading);
    let reading = cx.background_spawn(async move { store.load_database(&key) });
    cx.spawn(async move |this, cx| {
        let read = reading.await;
        this.update(cx, |shell, cx| {
            let mut prefs = read.unwrap_or_else(|_| {
                crate::log_file::notice("settings: the saved preferences could not be read");
                DatabasePreferences::default()
            });
            let Some(db) = shell.route.workspace_mut().get_mut(id) else {
                return;
            };
            if db.database().served_port().is_some() {
                // A port can be reused between connections. Never carry
                // sampling or row-sharing permission to another session.
                prefs.remote_images = false;
                prefs.ai_data = Default::default();
                prefs.embedding_model = None;
            }
            if db.preferences() == &PreferencesState::Loading {
                db.set_preferences(PreferencesState::Loaded(Box::new(prefs)));
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
}

impl Shell {
    /// A committed snapshot supersedes a read still in flight. If the
    /// preferences are already visible, preserve edits to unrelated fields.
    pub(super) fn reconcile_saved_rows(
        &mut self,
        key: &StoreIdentity,
        snapshot: &DatabasePreferences,
    ) -> Vec<DatabaseId> {
        let ids: Vec<_> = self
            .route
            .workspace()
            .iter()
            .filter(|db| identity(db).key() == key.key())
            .filter(|db| {
                !matches!(db.preferences(), PreferencesState::Loaded(prefs)
                if prefs.saved_queries == snapshot.saved_queries)
            })
            .map(OpenDatabase::id)
            .collect();
        for &id in &ids {
            let Some(db) = self.route.workspace_mut().get_mut(id) else {
                continue;
            };
            if let Some(prefs) = db.preferences_mut() {
                prefs.saved_queries.clone_from(&snapshot.saved_queries);
            } else {
                db.set_preferences(PreferencesState::Loaded(Box::new(snapshot.clone())));
            }
        }
        ids
    }

    /// Changes and saves database `id`'s preferences once they are loaded.
    pub(in crate::shell) fn change_preferences(
        &mut self,
        id: DatabaseId,
        change: impl FnOnce(&mut DatabasePreferences),
        cx: &mut Context<Self>,
    ) {
        let store = self.persist.store.clone();
        let Some(db) = self.route.workspace_mut().get_mut(id) else {
            return;
        };
        let key = identity(db);
        let Some(prefs) = db.preferences_mut() else {
            return;
        };
        let before = prefs.clone();
        change(prefs);
        if *prefs == before {
            return;
        }
        if let Some(store) = store {
            store.save_database_edit(&key, &before, prefs);
        }
        let samples = before.ai_data.sample_values && !prefs.ai_data.sample_values;
        let rows = before.ai_data.result_rows && !prefs.ai_data.result_rows;
        if samples || rows {
            // A path from Fleet and an alias from Open may have separate
            // tabs but the same settings key. Revoke in both immediately.
            // Opting in on one tab never widens another live tab's access.
            let snapshot = prefs.clone();
            let aliases: Vec<_> = self
                .route
                .workspace()
                .iter()
                .filter(|other| other.id() != id && identity(other) == key)
                .map(OpenDatabase::id)
                .collect();
            for alias in aliases {
                let Some(other) = self.route.workspace_mut().get_mut(alias) else {
                    continue;
                };
                if let Some(local) = other.preferences_mut() {
                    if samples {
                        local.ai_data.sample_values = false;
                    }
                    if rows {
                        local.ai_data.result_rows = false;
                    }
                } else if matches!(other.preferences(), PreferencesState::Loading) {
                    // Supersede a read started before revocation. Never
                    // grant sharing to a tab with no loaded preferences.
                    let mut local = snapshot.clone();
                    local.ai_data = Default::default();
                    other.set_preferences(PreferencesState::Loaded(Box::new(local)));
                }
            }
        }
        cx.notify();
    }
}
