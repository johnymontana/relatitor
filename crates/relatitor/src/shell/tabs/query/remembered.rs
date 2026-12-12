//! The guardrail pills remembered per database (issue #276, ADR-0048).
//!
//! When a database opens, the timeout, safe mode and row limit last chosen for
//! it are read from the settings store off the UI thread; safe mode is used to
//! open the session, and the rest is kept here until its Query tab is made. A
//! database with none saved starts from the defaults. A change of any of the
//! three pills is saved for that database as its own small write
//! ([`SettingsStore::save_guardrails`](relatitor_core::settings::SettingsStore::save_guardrails)),
//! never by rewriting the rest of its settings (issue #245). The namespace is
//! not remembered.

use relatitor_core::query::QueryGuardrails;
use relatitor_core::query::history::store_identity;
use relatitor_core::settings::{DatabaseGuardrails, Guardrails};
use relatitor_core::shell::DatabaseId;

use super::QueryTabs;
use crate::shell::Shell;

impl QueryTabs {
    /// Keeps the guardrails saved for database `id`, read when it opened, for
    /// its Query tab to start from.
    pub fn remember(&mut self, id: DatabaseId, guardrails: DatabaseGuardrails) {
        self.remembered.insert(id, guardrails);
    }
}

/// The guardrails database `id`'s Query tab starts with: the pills saved for
/// it, or the `defaults` when none were. The timeout stays on (ADR-0048).
pub(super) fn initial(shell: &Shell, id: DatabaseId, defaults: &Guardrails) -> QueryGuardrails {
    let start = QueryGuardrails::from_defaults(defaults);
    match shell.query.remembered.get(&id) {
        Some(saved) => start.with_remembered(saved),
        None => start,
    }
}

/// Saves database `id`'s pills as they are now: its Query tab's timeout and
/// row limit, and its session's safe mode. Nothing is saved without a
/// settings store, a Query tab or a session.
pub(super) fn save(shell: &Shell, id: DatabaseId) {
    let Some(store) = shell.persist.store.as_ref() else {
        return;
    };
    let Some(tab) = shell.query.get(id) else {
        return;
    };
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let Some(session) = db.session() else {
        return;
    };
    store.save_guardrails(
        &store_identity(db.database()),
        tab.guardrails.remembered(session.safe_mode()),
    );
}

#[cfg(test)]
mod tests;
