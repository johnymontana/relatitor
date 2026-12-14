//! Label colours and graph style per database (issue #30, ADR-0017,
//! ADR-0031): read from the settings store, completed from the catalog, saved,
//! and applied to the Query graph and the table's chips.
//!
//! [`prepare`] runs before every frame, for the database showing:
//!
//! 1. Its preferences are read once, off the UI thread: the settings store
//!    reads them from a short snapshot ([`SettingsStore::load_database`]).
//!    With no settings store, as in most tests, they are the defaults and are
//!    never saved. Until they are in, the graph ranks labels by count in the
//!    result, as before.
//! 2. Once the Query graph has nodes, the catalog is read if nothing else has
//!    read it (`ensure_catalog`). Once it has loaded, labels without a slot take
//!    the free ones by node count
//!    ([`relatitor_core::graph::style::assign_label_colours_except`]); a
//!    saved slot never moves. When that changes anything, the preferences are
//!    saved and the graph is restyled.
//!
//! [`Shell::change_preferences`] is how the style panel changes them: it
//! saves the whole preferences (a save replaces a database's preferences) and
//! restyles. A database's preferences are kept under the same key as its
//! history (`relatitor_core::query::history::store_identity`).

use std::collections::BTreeSet;

use gpui::{AppContext as _, Context};
use relatitor_core::graph::style::assign_label_colours_except;
use relatitor_core::query::history::store_identity;
use relatitor_core::settings::{DatabasePreferences, StoreIdentity};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenDatabase, OpenState, PreferencesState};

use super::Shell;
use super::tabs;
use super::tabs::query::views;

/// The settings key of `db`'s store, the one its history is kept under.
pub(super) fn identity(db: &OpenDatabase) -> StoreIdentity {
    store_identity(db.database())
}

/// Before every frame: reads the preferences of the database showing, and
/// gives new labels their colour slots. See the module documentation.
pub(super) fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().active() else {
        return;
    };
    let id = db.id();
    match db.preferences() {
        PreferencesState::NotLoaded => {
            // A reopened source must wait for both sides of a move to
            // commit before it loads its saved rows.
            if shell.library().moving_from(db) {
                return;
            }
            load(shell, id, cx);
            return;
        }
        PreferencesState::Loading => return,
        PreferencesState::Loaded(_) => {}
    }
    if db.state() != &OpenState::Open {
        return;
    }
    // The catalog is read when there is something to colour: the Query graph
    // has nodes. The Overview, the Schema tab and completion read it too; a
    // database that only opens does not start counting here.
    let has_nodes = db
        .graph(DatabaseTab::Query)
        .is_some_and(|model| !model.nodes().is_empty());
    if has_nodes && !db.catalog().is_loaded() {
        tabs::ensure_catalog(shell, id, cx);
    }
    assign(shell, id, cx);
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
            let prefs = read.unwrap_or_else(|_| {
                crate::log_file::notice("style: the saved preferences could not be read");
                DatabasePreferences::default()
            });
            let Some(db) = shell.route.workspace_mut().get_mut(id) else {
                return;
            };
            if db.preferences() == &PreferencesState::Loading {
                db.set_preferences(PreferencesState::Loaded(Box::new(prefs)));
                restyle(shell, id, cx);
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
}

/// Gives labels of database `id`'s catalog without a slot the free ones, once
/// the catalog has loaded, and saves and restyles when anything changed.
fn assign(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let (Some(catalog), PreferencesState::Loaded(prefs)) = (
        db.catalog()
            .is_loaded()
            .then(|| db.catalog().catalog())
            .flatten(),
        db.preferences(),
    ) else {
        return;
    };
    let neutral: BTreeSet<String> = prefs
        .graph_style
        .labels
        .iter()
        .filter(|(_, style)| style.neutral)
        .map(|(label, _)| label.clone())
        .collect();
    let colours = assign_label_colours_except(&prefs.label_colours, catalog, &neutral);
    if colours != prefs.label_colours {
        shell.change_preferences(id, |prefs| prefs.label_colours = colours, cx);
    }
}

/// Restyles database `id`'s Query graph and its table's chips from its
/// preferences.
pub(super) fn restyle(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    views::graph::restyle(shell, id, cx);
    views::table::restyle(shell, id, cx);
}

impl Shell {
    /// Changes database `id`'s preferences with `change`, saves them, and
    /// restyles its graph. Does nothing until they are loaded.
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
            // A save replaces the database's preferences: always the whole of them.
            store.save_database(&key, prefs);
        }
        restyle(self, id, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
