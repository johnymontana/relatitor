//! What the palette lists, read from the shell when it opens: the registry's
//! actions enabled on the route showing, the open databases, the recents not
//! open, and the labels and saved queries of the database showing. Nothing is
//! listed by hand, so an action registered later is listed with no change here.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use relatitor_core::shell::palette::{PaletteCandidate, PaletteKind};
use relatitor_core::shell::{DatabaseId, PreferencesState};

use crate::shell::{Shell, registry};

/// The palette's own action, which it does not list.
pub const OPEN_ID: &str = "palette.open";

/// One thing the palette can pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteItem {
    /// An action, by its registry id.
    Action(&'static str),
    /// An open database: shows it.
    Database(DatabaseId),
    /// A store from the recents: opens it, read-only.
    Recent(PathBuf),
    /// A label of database `id`.
    Label(DatabaseId, String),
    /// A query saved for database `id`, by name.
    SavedQuery(DatabaseId, String),
    /// A node the Nodes group found (issue #53): its database, element id
    /// and the label it is listed under.
    Node {
        db: DatabaseId,
        id: String,
        label: String,
    },
}

/// One row of the palette: the item, what [`relatitor_core::shell::palette::rank`]
/// matches, and whether it can be picked.
#[derive(Debug, Clone)]
pub struct Entry {
    pub item: PaletteItem,
    pub candidate: PaletteCandidate,
    /// False for an action no handler takes from where the focus was: the row
    /// is greyed and cannot be picked.
    pub enabled: bool,
    /// The keys of an action's first shortcut.
    pub keys: Option<&'static str>,
    /// What the row shows after the title, muted: where a store is, or which
    /// database a label belongs to.
    pub note: Option<String>,
}

/// Every entry for the shell as it is now. `available` holds the GPUI action
/// names a handler takes along the path of the focus the palette opened from.
pub fn build(shell: &Shell, available: &HashSet<&'static str>) -> Vec<Entry> {
    let mut entries = Vec::new();
    let route = shell.route();
    for action in registry().enabled_in(route) {
        if action.id == OPEN_ID {
            continue;
        }
        entries.push(Entry {
            item: PaletteItem::Action(action.id),
            candidate: PaletteCandidate::new(PaletteKind::Action, action.title, action.id),
            enabled: available.contains(action.action().name()),
            keys: action.primary_shortcut().map(|shortcut| shortcut.label),
            note: None,
        });
    }
    let workspace = route.workspace();
    for db in workspace.iter() {
        let path = db.database().path();
        entries.push(place(
            PaletteItem::Database(db.id()),
            PaletteKind::Database,
            db.database().name.clone(),
            path,
        ));
    }
    for path in shell.recents() {
        if workspace.find(path).is_some() {
            continue;
        }
        let name = relatitor_core::shell::DatabaseRef::from_path(path.as_path()).name;
        entries.push(place(
            PaletteItem::Recent(path.clone()),
            PaletteKind::Recent,
            name,
            path,
        ));
    }
    if let Some(db) = workspace.active() {
        let id = db.id();
        let name = &db.database().name;
        if let Some(catalog) = db.catalog().catalog() {
            for label in &catalog.labels {
                entries.push(Entry {
                    item: PaletteItem::Label(id, label.name.clone()),
                    candidate: PaletteCandidate::new(PaletteKind::Label, &label.name, name),
                    enabled: true,
                    keys: None,
                    note: Some(name.clone()),
                });
            }
        }
        if let PreferencesState::Loaded(prefs) = db.preferences() {
            for saved in &prefs.saved_queries {
                entries.push(Entry {
                    item: PaletteItem::SavedQuery(id, saved.name.clone()),
                    candidate: PaletteCandidate::new(
                        PaletteKind::SavedQuery,
                        &saved.name,
                        &saved.statement,
                    ),
                    enabled: true,
                    keys: None,
                    note: Some(name.clone()),
                });
            }
        }
    }
    entries
}

/// An entry for a store at `path`: its name, and the folder it is in after it.
fn place(item: PaletteItem, kind: PaletteKind, name: String, path: &Path) -> Entry {
    let folder = path
        .parent()
        .map(|folder| folder.display().to_string())
        .unwrap_or_default();
    Entry {
        item,
        candidate: PaletteCandidate::new(kind, name, path.display().to_string()),
        enabled: true,
        keys: None,
        note: (!folder.is_empty()).then_some(folder),
    }
}
