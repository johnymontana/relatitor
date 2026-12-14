//! The Query sidebar's labels, relationship types and saved statements
//! (issue #34, `docs/design/screens.md` "Shell" and "C. Query workspace").
//! The History section below them is [`super::history`].
//!
//! Labels and relationship types come from the catalog the Overview loads
//! (`CatalogState` in the workspace), with the same counts the Overview shows:
//! each row is a `ListRow` given the catalog's known count, as the Overview's
//! rows are. [`prepare`] starts the catalog loading when the Query tab shows.
//! A label has its colour slot's dot (ADR-0017); a type is neutral.
//!
//! - A click on a label or type runs a bounded sample of it
//!   ([`Shell::run_label_sample`], [`Shell::run_type_sample`]): the statement
//!   is built in the core (`relatitor_core::query::sample`), loaded into the
//!   editor and run under the tab's guardrails, as the SHOW actions are.
//! - Option-click (alt) inserts it at the editor's cursor instead
//!   (`:Person`), and nothing runs. The click lands in the sidebar, so the
//!   editor's own pointer handling, which selects text on a drag or a
//!   shift-click and has no Option gesture, is not involved.
//! - The chevron lists a label's or type's properties; a click on one inserts
//!   it at the cursor.
//!
//! Saved statements are kept in the database's preferences in the settings
//! store (ADR-0051), with their parameter values, each with its type
//! (`relatitor_core::query::saved`). Save opens a name field under the
//! caption, with a Keep parameter values switch, on each time it opens
//! (issue #273); with it off only the parameter names are kept. Enter saves.
//! A click on a saved statement loads it and its values, or its names with
//! no value, into the editor and runs nothing, as the history does. Rename
//! reuses the field; Delete asks first. The field has a description too.
//!
//! The Library section under them is [`library`] (issue #54): saved queries
//! kept for every database, which a saved statement is copied or moved into,
//! and which run on the database showing only after an `EXPLAIN` check.
//! A saved row's actions, and a library row's other than Run, are in the
//! row's More menu, [`row_menu`] (issue #385).

mod catalog;
pub(in crate::shell) mod library;
#[cfg(test)]
mod library_tests;
pub(in crate::shell) mod row_menu;
mod saved;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable, InteractiveElement, Subscription,
    Window, actions, div, prelude::*,
};
use relatitor_core::query::sample::{label_sample, relationship_type_sample};
use relatitor_core::query::saved::{
    self as saved_rules, check_name, default_name, find, param_rows_of,
};
use relatitor_core::query::{RunKind, params_from_rows};
use relatitor_core::settings::{DatabasePreferences, SavedQuery};
use relatitor_core::shell::{DatabaseId, OpenDatabase, OpenState, PreferencesState};

use super::messages;
use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::ui::text_input::{InputEvent, TextInput};

actions!(
    saved_query,
    [
        /// Save the statement in the editor, with its parameter values or
        /// only their names, for this database. Asks for a name.
        SaveStatement,
    ]
);

/// What the name field is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedEdit {
    /// Saving the editor's statement.
    New,
    /// Renaming saved statement `n`, and changing its description.
    Rename(usize),
    /// Renaming library query `n`, and changing its description (issue #54).
    RenameLibrary(usize),
}

/// Where the statement last loaded into the editor from the sidebar came
/// from: what the palette's copy, move and run of a saved or library query
/// act on (issue #54).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadedFrom {
    /// The saved statement of this name.
    Saved(String),
    /// The library query of this name.
    Library(String),
}

/// The sidebar's own state, kept in each database's Query tab.
pub struct SidebarState {
    /// The labels whose properties are listed.
    pub open_labels: BTreeSet<String>,
    /// The relationship types whose properties are listed.
    pub open_types: BTreeSet<String>,
    /// The name field is open, and what for.
    pub editing: Option<SavedEdit>,
    /// The name field.
    pub name_input: Entity<TextInput>,
    /// The description field under it (issue #54).
    pub description_input: Entity<TextInput>,
    /// The saved or library query last loaded into the editor from here.
    pub loaded: Option<LoadedFrom>,
    /// Why the name typed was refused.
    pub name_error: Option<String>,
    /// Delete was pressed on saved statement `n`: the sidebar asks to confirm.
    pub confirm_delete: Option<usize>,
    /// The Keep parameter values switch of the Save name field (issue #273).
    /// It opens to save as it was at the last completed save, kept app-wide
    /// in the settings store; on until the person first saves with it off,
    /// and always on without a settings store (issue #322).
    pub keep_values: bool,
    /// The More menu open on a saved or library row, at most one (issue
    /// #385).
    pub row_menu: Option<row_menu::OpenRowMenu>,
    _subscriptions: Vec<Subscription>,
}

impl SidebarState {
    /// The sidebar state of `db`'s Query tab.
    pub fn new(db: &OpenDatabase, cx: &mut Context<Shell>) -> Self {
        let id = db.id();
        let name_input = cx.new(|cx| TextInput::new(cx).placeholder("Name"));
        let description_input =
            cx.new(|cx| TextInput::new(cx).placeholder("Description (optional)"));
        let subscriptions = vec![
            cx.subscribe(&name_input, move |shell, _, event: &InputEvent, cx| {
                if *event == InputEvent::Submitted {
                    shell.submit_saved_name(id, cx);
                }
            }),
            cx.subscribe(
                &description_input,
                move |shell, _, event: &InputEvent, cx| {
                    if *event == InputEvent::Submitted {
                        shell.submit_saved_name(id, cx);
                    }
                },
            ),
        ];
        Self {
            open_labels: BTreeSet::new(),
            open_types: BTreeSet::new(),
            editing: None,
            name_input,
            description_input,
            loaded: None,
            name_error: None,
            confirm_delete: None,
            keep_values: true,
            row_menu: None,
            _subscriptions: subscriptions,
        }
    }
}

/// Before the shell draws, while database `id`'s Query tab shows: starts the
/// catalog loading if it has not for this session. Cheap every frame.
pub fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    crate::shell::tabs::ensure_catalog(shell, id, cx);
    library::prepare(shell, cx);
}

/// The Labels, Relationship types and Saved queries sections for the
/// database showing.
pub(in crate::shell) fn sections(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let Some(db) = shell
        .route
        .workspace()
        .active()
        .filter(|db| db.state() == &OpenState::Open)
    else {
        return div().into_any_element();
    };
    let id = db.id();
    let tab = shell.query.get(id);
    div()
        .id("query-sidebar")
        .debug_selector(|| "query-sidebar".into())
        .flex()
        .flex_col()
        .map(|this| on_actions(this, id, cx))
        .child(catalog::sections(db, tab.map(|t| &t.sidebar), cx))
        .child(saved::section(db, tab.map(|t| &t.sidebar), cx))
        .child(library::section(shell, db, tab.map(|t| &t.sidebar), cx))
        .into_any_element()
}

/// Handles the sidebar's actions for database `id`: on the Query tab and on
/// the sidebar itself.
pub fn on_actions<E: InteractiveElement>(el: E, id: DatabaseId, cx: &mut Context<Shell>) -> E {
    let el =
        el.on_action(cx.listener(move |shell, _: &SaveStatement, window, cx| {
            shell.start_saving(id, window, cx)
        }));
    library::on_actions(el, id, cx)
}

/// Registers the sidebar's actions. Listed in `shell::registry::PROVIDERS`.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<SaveStatement>(
        "saved_query.save",
        // Not "query": the palette's search for "query" finds the Query tab.
        "Save the statement for this database",
        ActionScope::Sidebar,
        MapsTo::AppOnly,
    ))?;
    library::register_actions(r)
}

/// The saved statements of `db`, once its preferences are loaded.
fn saved_list(db: &OpenDatabase) -> Option<&[SavedQuery]> {
    match db.preferences() {
        PreferencesState::Loaded(prefs) => Some(&prefs.saved_queries),
        _ => None,
    }
}

impl Shell {
    /// Loads a bounded sample of the nodes with `label` into database `id`'s
    /// editor and runs it. A statement already running refuses it, as Run
    /// does, and the editor keeps the new text.
    pub(in crate::shell) fn run_label_sample(
        &mut self,
        id: DatabaseId,
        label: &str,
        cx: &mut Context<Shell>,
    ) {
        self.open_in_query(id, label_sample(label), Default::default(), cx);
        self.run_query(id, RunKind::Run, cx);
    }

    /// Loads a bounded sample of the relationships of `rel_type`, with their
    /// ends, into database `id`'s editor and runs it.
    pub(in crate::shell) fn run_type_sample(
        &mut self,
        id: DatabaseId,
        rel_type: &str,
        cx: &mut Context<Shell>,
    ) {
        self.open_in_query(
            id,
            relationship_type_sample(rel_type),
            Default::default(),
            cx,
        );
        self.run_query(id, RunKind::Run, cx);
    }

    /// Inserts `text` at the cursor of database `id`'s editor, in place of
    /// its selection, and gives the editor the focus. Nothing runs.
    pub(in crate::shell) fn insert_in_editor(
        &mut self,
        id: DatabaseId,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let Some(tab) = self.query.get(id) else {
            return;
        };
        let editor = tab.editor.clone();
        editor.update(cx, |editor, cx| editor.insert_at_cursor(text, cx));
        let handle = editor.focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Loads the saved statement named `name` (case ignored) of database
    /// `id`, with its parameter values, into the editor. Nothing runs. For
    /// the palette (issue #36), its first caller.
    pub(in crate::shell) fn open_saved_query(
        &mut self,
        id: DatabaseId,
        name: &str,
        cx: &mut Context<Shell>,
    ) {
        let Some(index) = self
            .route
            .workspace()
            .get(id)
            .and_then(saved_list)
            .and_then(|list| find(list, name))
        else {
            return;
        };
        self.open_saved_at(id, index, cx);
    }

    /// Loads saved statement `index` of database `id` into the editor.
    fn open_saved_at(&mut self, id: DatabaseId, index: usize, cx: &mut Context<Shell>) {
        let Some(query) = self
            .route
            .workspace()
            .get(id)
            .and_then(saved_list)
            .and_then(|list| list.get(index))
            .cloned()
        else {
            return;
        };
        let rows = param_rows_of(&query);
        self.open_in_query_rows(id, query.statement, rows, cx);
        if let Some(tab) = self.query.get_mut(id) {
            tab.sidebar.loaded = Some(LoadedFrom::Saved(query.name));
        }
    }

    /// Lists, or stops listing, the properties of a label or a type.
    fn toggle_sidebar_entry(
        &mut self,
        id: DatabaseId,
        name: &str,
        is_type: bool,
        cx: &mut Context<Shell>,
    ) {
        self.update_query_tab(id, cx, |tab, _| {
            let open = if is_type {
                &mut tab.sidebar.open_types
            } else {
                &mut tab.sidebar.open_labels
            };
            if !open.remove(name) {
                open.insert(name.to_owned());
            }
        });
    }

    /// Opens the name field to save the statement in database `id`'s editor,
    /// with a name made from its first line, and gives it the focus. Waits
    /// for the saved statements to be read; an empty editor says so.
    pub(in crate::shell) fn start_saving(
        &mut self,
        id: DatabaseId,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        if self
            .route
            .workspace()
            .get(id)
            .and_then(saved_list)
            .is_none()
        {
            return;
        }
        let Some(tab) = self.query.get(id) else {
            return;
        };
        let statement = tab.editor.read(cx).text().to_owned();
        if statement.trim().is_empty() {
            self.set_query_notice(id, Some(messages::empty_statement_notice()), cx);
            return;
        }
        // The choice at the last completed save (issue #322).
        let keep = self
            .persist
            .store
            .as_ref()
            .is_none_or(|store| store.load_app().saved_query_keeps_values);
        if let Some(tab) = self.query.get_mut(id) {
            tab.sidebar.keep_values = keep;
        }
        self.open_name_field(
            id,
            SavedEdit::New,
            &default_name(&statement),
            "",
            window,
            cx,
        );
    }

    /// The Keep parameter values switch of database `id`'s Save name field.
    /// Turning it is not recorded: only a completed save keeps the choice
    /// (issue #322).
    pub(in crate::shell) fn set_saved_keep_values(
        &mut self,
        id: DatabaseId,
        on: bool,
        cx: &mut Context<Shell>,
    ) {
        self.update_query_tab(id, cx, |tab, _| tab.sidebar.keep_values = on);
    }

    /// Opens the name field to rename saved statement `index`.
    fn start_renaming(
        &mut self,
        id: DatabaseId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let Some((name, description)) = self
            .route
            .workspace()
            .get(id)
            .and_then(saved_list)
            .and_then(|list| list.get(index))
            .map(|q| (q.name.clone(), q.description.clone()))
        else {
            return;
        };
        self.open_name_field(
            id,
            SavedEdit::Rename(index),
            &name,
            &description,
            window,
            cx,
        );
    }

    /// Opens the name field, with its description field, for `edit`, filled
    /// with `name` and `description`, and gives the name the focus.
    fn open_name_field(
        &mut self,
        id: DatabaseId,
        edit: SavedEdit,
        name: &str,
        description: &str,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        tab.sidebar.editing = Some(edit);
        tab.sidebar.name_error = None;
        tab.sidebar.confirm_delete = None;
        let input = tab.sidebar.name_input.clone();
        let description_input = tab.sidebar.description_input.clone();
        description_input.update(cx, |input, cx| input.set_text(description, cx));
        input.update(cx, |input, cx| input.set_text(name, cx));
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Closes the name field; nothing is saved.
    fn cancel_saved_edit(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.sidebar.editing = None;
            tab.sidebar.name_error = None;
        });
    }

    /// Enter in the name field, or its Save button: saves the editor's
    /// statement under the name, with its parameter values or, with Keep
    /// parameter values off, their names alone; or renames. A
    /// name that is empty, too long or taken is refused with the reason, and
    /// a Params row that is not a value refuses the save as Run does. A
    /// completed save keeps the switch's choice for the next one (issue #322).
    pub(in crate::shell) fn submit_saved_name(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        if !self.saved_edit_ready(id, cx) {
            return;
        }
        let Some(tab) = self.query.get(id) else {
            return;
        };
        let Some(edit) = tab.sidebar.editing else {
            return;
        };
        let description = tab
            .sidebar
            .description_input
            .read(cx)
            .text()
            .trim()
            .to_owned();
        let typed = tab.sidebar.name_input.read(cx).text().to_owned();
        let except = match edit {
            SavedEdit::New => None,
            SavedEdit::Rename(index) => Some(index),
            SavedEdit::RenameLibrary(index) => {
                self.rename_library_query(id, index, &typed, description, cx);
                return;
            }
        };
        let Some(list) = self.route.workspace().get(id).and_then(saved_list) else {
            return;
        };
        let name = match check_name(list, &typed, except) {
            Ok(name) => name,
            Err(err) => {
                let reason = err.to_string();
                self.update_query_tab(id, cx, |tab, _| tab.sidebar.name_error = Some(reason));
                return;
            }
        };
        let keep_values = tab.sidebar.keep_values;
        let change: Box<dyn FnOnce(&mut DatabasePreferences)> = match edit {
            SavedEdit::New => {
                let statement = tab.editor.read(cx).text().to_owned();
                let rows = tab.params.to_rows(cx);
                let params = match params_from_rows(&rows) {
                    Ok(params) => params,
                    Err((at, err)) => {
                        let row_name = rows
                            .get(at)
                            .map(|row| row.clean_name().to_owned())
                            .unwrap_or_default();
                        let notice = messages::bad_param_notice(at, &row_name, &err);
                        self.set_query_notice(id, Some(notice), cx);
                        return;
                    }
                };
                let mut query = saved_rules::new_saved_query(name, statement, &params, keep_values);
                query.description = description;
                Box::new(move |prefs| {
                    // The name was checked against this same list above.
                    let _ = saved_rules::save(&mut prefs.saved_queries, query);
                })
            }
            SavedEdit::Rename(index) => Box::new(move |prefs| {
                if saved_rules::rename(&mut prefs.saved_queries, index, &name).is_ok()
                    && let Some(query) = prefs.saved_queries.get_mut(index)
                {
                    query.description = description;
                }
            }),
            // Renaming a library query returned above.
            SavedEdit::RenameLibrary(_) => return,
        };
        self.change_preferences(id, change, cx);
        if matches!(edit, SavedEdit::New)
            && let Some(store) = &self.persist.store
        {
            // The next Save name field opens as this one was saved (issue #322).
            store.update_app(|app| app.saved_query_keeps_values = keep_values);
        }
        self.update_query_tab(id, cx, |tab, _| {
            tab.sidebar.editing = None;
            tab.sidebar.name_error = None;
        });
    }

    /// The first press of Delete on saved statement `index`: the sidebar asks
    /// to confirm.
    fn ask_to_delete_saved(&mut self, id: DatabaseId, index: usize, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.sidebar.confirm_delete = Some(index);
            tab.sidebar.editing = None;
        });
    }

    fn cancel_delete_saved(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| tab.sidebar.confirm_delete = None);
    }

    /// Deletes the saved statement Delete was pressed on, here and in the
    /// settings store.
    fn delete_saved(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        if !self.saved_edit_ready(id, cx) {
            return;
        }
        let Some(index) = self
            .query
            .get(id)
            .and_then(|tab| tab.sidebar.confirm_delete)
        else {
            return;
        };
        self.change_preferences(
            id,
            |prefs| {
                saved_rules::delete(&mut prefs.saved_queries, index);
            },
            cx,
        );
        self.cancel_delete_saved(id, cx);
    }
}
