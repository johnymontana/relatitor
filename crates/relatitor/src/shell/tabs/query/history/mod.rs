//! The query history and pinned results (issue #29, ADR-0031).
//!
//! History. Each statement that ends is recorded ([`record`]): in the Query
//! tab's own list at once, and in the settings store for its database, keyed by
//! the store's identity (ADR-0051). The settings store writes on its own
//! thread; the list is read back from it off the UI thread when the Query tab
//! is made ([`load`]), so it survives a restart. A parameter's name is always
//! kept; its value only when "Keep parameter values in history" is on in
//! Settings, which it is not by default, since a value can be a secret. The
//! list is in the sidebar ([`sidebar_section`]): search, a two-step Clear, and
//! one row per statement; a click loads it into the editor and runs nothing.
//!
//! Pins. One result at a time shows in the main view. Pin moves the current
//! rows into a [`Pin`] of their own: a whole `ResultSet` behind an `Arc`, its
//! statement, when it was pinned and the snapshot it is of. Pinned tabs sit
//! in a row of their own under the result tabs (`pins.rs`, issue #310); a new statement does not touch them, and
//! closing one drops its result. At most [`MAX_PINS`](relatitor_core::query::history::MAX_PINS) at once: one more closes
//! the oldest and says so (issue #280). A pin reads as a table only.

mod pins;
mod sidebar;
#[cfg(test)]
mod tests;

use std::rc::Rc;
use std::time::SystemTime;

use gpui::{AppContext as _, Context, Entity, InteractiveElement, Subscription, actions, px};
use relatitor_core::query::history::{
    clock_text, entry_for, entry_words, filter, first_line, merge_loaded, params_of,
    store_identity, when_text,
};
use relatitor_core::query::{QueryFailure, QueryResult};
use relatitor_core::settings::{HistoryEntry, HistoryOutcome, MAX_HISTORY_PER_DATABASE};
use relatitor_core::shell::{DatabaseId, OpenDatabase};

pub use pins::{Pin, PinId};
pub(super) use pins::{pin_button, pin_row, pin_view};
pub(in crate::shell) use sidebar::sidebar_section;

use super::messages::QueryNotice;
use crate::icons::Icon;
use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::ui::pill::PillTone;
use crate::ui::search_field::SearchField;
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::virtual_list::VirtualListState;

actions!(
    query_history,
    [
        /// Move the current result into a pinned tab of its own.
        PinResult,
        /// Clear this database's query history. Asks first.
        ClearHistory,
    ]
);

/// The height of one history row: the statement, then when and how it ran.
pub const ROW_HEIGHT: f32 = 44.;

/// One row of the history list, worked out when the list changes, not while
/// drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryRow {
    /// The entry's position in [`HistoryState::entries`].
    pub index: usize,
    /// The statement's first line.
    pub line: String,
    /// When it ran: `14:02`, or `11 Dec 14:02`.
    pub when: String,
    /// How long it ran and what it returned, or how it ended.
    pub words: String,
    pub outcome: HistoryOutcome,
}

/// One database's history and pins, kept in its Query tab.
pub struct HistoryState {
    /// Newest first, at most [`MAX_HISTORY_PER_DATABASE`].
    pub entries: Vec<HistoryEntry>,
    /// Whether the saved history has been read.
    pub loaded: bool,
    /// The sidebar list's scroll position and row count.
    pub list: VirtualListState,
    /// The sidebar's search field.
    pub search: Entity<TextInput>,
    /// The rows the search lets through, in order.
    pub rows: Rc<[HistoryRow]>,
    /// The pinned results, in the order they were pinned.
    pub pins: Vec<Pin>,
    /// The pin showing in the main view, in place of the current result.
    pub shown_pin: Option<PinId>,
    next_pin: u64,
    /// Clear was pressed once: the sidebar asks to confirm.
    confirm_clear: bool,
    _subscriptions: Vec<Subscription>,
}

impl HistoryState {
    /// An empty history for `db`. [`load`] fills it.
    pub fn new(db: &OpenDatabase, cx: &mut Context<Shell>) -> Self {
        let id = db.id();
        let search = SearchField::build("Search history", None, cx);
        let subscriptions = vec![
            cx.subscribe(&search, move |shell, _, event: &InputEvent, cx| {
                if *event == InputEvent::Changed {
                    shell.refresh_history_rows(id, cx);
                }
            }),
        ];
        Self {
            entries: Vec::new(),
            loaded: false,
            list: VirtualListState::fixed(0, px(ROW_HEIGHT)),
            search,
            rows: Rc::from(Vec::new()),
            pins: Vec::new(),
            shown_pin: None,
            next_pin: 0,
            confirm_clear: false,
            _subscriptions: subscriptions,
        }
    }

    /// The pin showing, if one is.
    pub fn shown(&self) -> Option<&Pin> {
        let shown = self.shown_pin?;
        self.pins.iter().find(|pin| pin.id == shown)
    }

    /// Whether Clear is waiting to be confirmed.
    pub fn confirming_clear(&self) -> bool {
        self.confirm_clear
    }

    /// Works the rows out again for the search `needle`.
    fn refresh_rows(&mut self, needle: &str) {
        let now = SystemTime::now();
        let rows: Vec<HistoryRow> = filter(&self.entries, needle)
            .into_iter()
            .map(|index| {
                let entry = &self.entries[index];
                HistoryRow {
                    index,
                    line: first_line(&entry.statement),
                    when: when_text(entry.at, now),
                    words: entry_words(entry),
                    outcome: entry.outcome.clone(),
                }
            })
            .collect();
        self.list.set_count(rows.len());
        self.rows = Rc::from(rows);
    }
}

/// Reads database `id`'s saved history from the shell's settings store, off
/// the UI thread, into its Query tab. With no store nothing was kept, and the
/// history starts empty.
pub fn load(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(identity) = shell
        .route
        .workspace()
        .get(id)
        .map(|db| store_identity(db.database()))
    else {
        return;
    };
    let Some(store) = shell.persist.store.clone() else {
        if let Some(tab) = shell.query.get_mut(id) {
            tab.history.loaded = true;
        }
        return;
    };
    // The store opens a snapshot of settings.rl to read: never on the UI
    // thread.
    let reading = cx.background_spawn(async move { store.history(&identity) });
    cx.spawn(async move |this, cx| {
        let read = reading.await;
        this.update(cx, |shell, cx| {
            let Some(tab) = shell.query.get_mut(id) else {
                return;
            };
            let loaded = match read {
                Ok(entries) => entries,
                Err(_) => {
                    crate::log_file::notice("history: the saved history could not be read");
                    Vec::new()
                }
            };
            // Statements that ended while it was read are kept, once.
            tab.history.entries = merge_loaded(loaded, &tab.history.entries);
            tab.history.loaded = true;
            shell.refresh_history_rows(id, cx);
        })
        .ok();
    })
    .detach();
}

/// Records a statement that ended in database `id`'s history, newest first,
/// and in the settings store. Parameter values are kept only when the app
/// setting allows it. The new result shows: a pin showing gives way to it.
pub fn record(
    shell: &mut Shell,
    id: DatabaseId,
    outcome: Result<&QueryResult, &QueryFailure>,
    cx: &mut Context<Shell>,
) {
    let store = shell.persist.store.clone();
    let keep_values = store
        .as_ref()
        .is_some_and(|store| store.load_app().history_stores_values);
    let entry = entry_for(outcome, SystemTime::now(), keep_values);
    if let Some(store) = &store
        && let Some(db) = shell.route.workspace().get(id)
    {
        // Queued: the store writes on its own thread.
        store.record_history(&store_identity(db.database()), entry.clone());
    }
    let Some(tab) = shell.query.get_mut(id) else {
        return;
    };
    if outcome.is_ok() {
        tab.result_stamp = format!("{} · {}", clock_text(entry.at), entry_words(&entry));
    }
    tab.history.entries.insert(0, entry);
    tab.history.entries.truncate(MAX_HISTORY_PER_DATABASE);
    tab.history.shown_pin = None;
    shell.refresh_history_rows(id, cx);
}

/// Handles the history's actions on the Query tab of database `id`.
pub fn on_actions<E: InteractiveElement>(el: E, id: DatabaseId, cx: &mut Context<Shell>) -> E {
    el.on_action(cx.listener(move |shell, _: &PinResult, _, cx| shell.pin_result(id, cx)))
        .on_action(
            cx.listener(move |shell, _: &ClearHistory, _, cx| shell.ask_to_clear_history(id, cx)),
        )
}

/// Registers the history's actions. Listed in `shell::registry::PROVIDERS`.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<PinResult>(
        "query.pin_result",
        "Pin the result",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<ClearHistory>(
        "history.clear",
        // Not "query": the palette's search for "query" finds the Query tab.
        "Clear the statement history",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))
}

/// The notice when a result is pinned with [`MAX_PINS`](relatitor_core::query::history::MAX_PINS) pinned already: the
/// oldest pin, pinned at `pinned_at`, was closed to make room (issue #280).
pub fn replaced_oldest_pin_notice(pinned_at: SystemTime) -> QueryNotice {
    QueryNotice {
        icon: Icon::Pin,
        tone: PillTone::Neutral,
        text: format!(
            "Pinned. The oldest pinned result, from {}, was closed to make room.",
            clock_text(pinned_at)
        ),
        detail: None,
    }
}

/// The notice when the result showing has no rows to pin.
pub fn nothing_to_pin_notice() -> QueryNotice {
    QueryNotice {
        icon: Icon::Pin,
        tone: PillTone::Neutral,
        text: "Only a result with rows can be pinned. Run a statement first; a plan from Explain cannot be pinned yet.".into(),
        detail: None,
    }
}

impl Shell {
    /// Works database `id`'s history rows out again, for its search.
    fn refresh_history_rows(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        let needle = tab.history.search.read(cx).text().to_owned();
        tab.history.refresh_rows(&needle);
        cx.notify();
    }

    /// Loads history entry `index` of database `id` into its editor, with the
    /// parameter values it kept. Nothing runs.
    fn open_history_entry(&mut self, id: DatabaseId, index: usize, cx: &mut Context<Shell>) {
        let Some(entry) = self
            .query
            .get(id)
            .and_then(|tab| tab.history.entries.get(index))
            .cloned()
        else {
            return;
        };
        self.open_in_query(id, entry.statement.clone(), params_of(&entry), cx);
    }

    /// The first press of Clear: the sidebar asks to confirm.
    fn ask_to_clear_history(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| tab.history.confirm_clear = true);
    }

    fn cancel_clear_history(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| tab.history.confirm_clear = false);
    }

    /// Clears database `id`'s history, here and in the settings store.
    fn clear_history(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        if let Some(store) = &self.persist.store
            && let Some(db) = self.route.workspace().get(id)
        {
            store.clear_history(&store_identity(db.database()));
        }
        if let Some(tab) = self.query.get_mut(id) {
            tab.history.entries.clear();
            tab.history.confirm_clear = false;
        }
        self.refresh_history_rows(id, cx);
    }

    /// Keeps, or stops keeping, parameter values in the history, in the app
    /// settings. Values already kept stay until the history is cleared.
    pub(in crate::shell) fn set_history_stores_values(
        &mut self,
        on: bool,
        cx: &mut Context<Shell>,
    ) {
        if let Some(store) = &self.persist.store {
            store.update_app(|app| app.history_stores_values = on);
            cx.notify();
        }
    }

    /// Whether the app has a settings store to keep the history in.
    pub(in crate::shell) fn has_settings_store(&self) -> bool {
        self.persist.store.is_some()
    }

    /// Whether parameter values are kept in the history: the app setting, off
    /// with no settings store.
    pub(in crate::shell) fn history_stores_values(&self) -> bool {
        self.persist
            .store
            .as_ref()
            .is_some_and(|store| store.load_app().history_stores_values)
    }
}
