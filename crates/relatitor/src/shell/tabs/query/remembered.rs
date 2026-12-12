//! The guardrail pills remembered per database (issues #276, #321, ADR-0048).
//!
//! When a database opens, the timeout, safe mode and row limit chosen for it
//! are read from the settings store off the UI thread; safe mode is used to
//! open the session, and the rest is kept here until its Query tab is made.
//! Only a pill changed for that database is remembered: a change of one pill
//! saves that pill, and the others keep following the defaults (issue #321).
//! A database with none saved starts from the defaults. The save is its own
//! small write
//! ([`SettingsStore::save_guardrails`](relatitor_core::settings::SettingsStore::save_guardrails)),
//! never a rewrite of the rest of its settings (issue #245). The namespace is
//! not remembered.

use relatitor_core::query::history::store_identity;
use relatitor_core::query::{GuardrailPill, QueryGuardrails};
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

/// Records database `id`'s `pill` as it is now, from its Query tab or, for
/// safe mode, its session, and saves the pills changed for it. The others are
/// not saved and keep following the defaults (issue #321). Nothing is saved
/// without a settings store, a Query tab or a session.
pub(super) fn save(shell: &mut Shell, id: DatabaseId, pill: GuardrailPill) {
    let Some(store) = shell.persist.store.as_ref() else {
        return;
    };
    let Some(guardrails) = shell.query.get(id).map(|tab| tab.guardrails) else {
        return;
    };
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let Some(session) = db.session() else {
        return;
    };
    let safe_mode = session.safe_mode();
    let identity = store_identity(db.database());
    let saved = shell.query.remembered.entry(id).or_default();
    guardrails.remember(pill, safe_mode, saved);
    store.save_guardrails(&identity, *saved);
}

#[cfg(test)]
mod tests;
