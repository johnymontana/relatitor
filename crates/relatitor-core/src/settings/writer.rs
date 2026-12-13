//! The settings store's writer thread.
//!
//! Saves are queued as a [`Batch`]: the latest app settings, the latest
//! preferences per database, the latest guardrails per database, the latest
//! library of saved queries (issue #54), the databases whose history was cleared, and
//! history entries in the order they were recorded. A clear drops the entries
//! queued for that database before it, and is written before the entries
//! queued after it. The thread takes everything queued, opens the store with its
//! writer lease, writes it in one transaction, and closes the store, which
//! releases the lease. While it writes, new saves gather into the next batch.
//!
//! The app settings and each database's preferences are queued with the copy
//! their handle started from, and written merged by field with what the store
//! holds, read under the same lease (`merge.rs`, issue #245): a save never
//! turns back a field that another handle on the same folder saved and this
//! one did not change. A store with a migration still to run, or a database
//! this handle never loaded, has nothing to merge with, and is written whole.

use std::collections::BTreeMap;

use super::app::AppSettings;
use super::database::{
    DatabaseGuardrails, DatabasePreferences, HistoryEntry, MAX_HISTORY_PER_DATABASE, SavedQuery,
    StoreIdentity,
};
use super::merge::{merge_app, merge_database};
use super::migrate::{self, MIGRATIONS, SCHEMA_VERSION};
use super::model;
use super::notice::SettingsNotice;
use super::store::{Shared, lock, write_failure};
use crate::session::SessionError;

/// A queued change to the app settings: the copy its handle started from, and
/// the copy to save.
#[derive(Debug, Clone)]
pub(super) struct AppChange {
    pub base: AppSettings,
    pub new: AppSettings,
}

/// A queued change to one database's preferences: the copy its handle last
/// loaded or saved, if it did, and the copy to save.
#[derive(Debug, Clone)]
pub(super) struct DatabaseChange {
    pub base: Option<DatabasePreferences>,
    pub new: DatabasePreferences,
}

/// Saves waiting to be written.
#[derive(Debug, Default)]
pub(super) struct Batch {
    pub app: Option<AppChange>,
    /// By [`StoreIdentity::key`].
    pub databases: BTreeMap<String, (StoreIdentity, DatabaseChange)>,
    /// The latest guardrails per database, by [`StoreIdentity::key`]. Written
    /// after [`databases`](Self::databases), each as its own small replace.
    pub guardrails: BTreeMap<String, (StoreIdentity, DatabaseGuardrails)>,
    pub history: Vec<(StoreIdentity, HistoryEntry)>,
    /// Databases whose saved history is to be removed, by
    /// [`StoreIdentity::key`]. Written before [`history`](Self::history).
    pub cleared: BTreeMap<String, StoreIdentity>,
    /// The whole library of saved queries, latest wins (issue #54). Written
    /// as one replace.
    pub library: Option<Vec<SavedQuery>>,
}

impl Batch {
    pub fn is_empty(&self) -> bool {
        self.app.is_none()
            && self.databases.is_empty()
            && self.guardrails.is_empty()
            && self.history.is_empty()
            && self.cleared.is_empty()
            && self.library.is_none()
    }

    /// Queues the removal of `id`'s history, and drops its entries queued so
    /// far: entries recorded later are kept.
    pub fn clear_history(&mut self, id: &StoreIdentity) {
        self.history.retain(|(queued, _)| queued != id);
        self.cleared.insert(id.key(), id.clone());
    }
}

/// The thread's loop: wait for work, write it, repeat; on shutdown, write
/// what is left and stop.
pub(super) fn run(shared: &Shared) {
    loop {
        {
            let mut state = lock(&shared.state);
            while state.pending.is_empty() && !state.shutdown {
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            if state.pending.is_empty() && state.shutdown {
                return;
            }
        }
        // The file lock first, then the queue: a read in this process that
        // finds the queue empty is sure the store holds what was taken.
        let file = lock(&shared.file);
        let (batch, through) = {
            let mut state = lock(&shared.state);
            (std::mem::take(&mut state.pending), state.queued)
        };
        let outcome = if batch.is_empty() {
            Ok(())
        } else {
            write(shared, batch)
        };
        drop(file);
        let mut state = lock(&shared.state);
        if let Err(notice) = outcome {
            state.set_notice(notice);
        }
        state.written = state.written.max(through);
        drop(state);
        shared.changed.notify_all();
    }
}

/// Writes one batch in one transaction under a brief writer lease.
fn write(shared: &Shared, batch: Batch) -> Result<(), SettingsNotice> {
    let path = shared.store_path();
    let failed = |err: SessionError| write_failure(&path, err);
    let session = shared.open_writer().map_err(failed)?;
    let version = model::read_version(&session).map_err(failed)?;
    if version > SCHEMA_VERSION {
        return Err(SettingsNotice::NewerApp {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    // Only a store at this build's schema can be read as it is; one with a
    // migration to run (a new store among them) is written whole.
    let current = version == SCHEMA_VERSION;
    let mut statements = migrate::statements(version, MIGRATIONS);
    if let Some(AppChange { base, new }) = &batch.app {
        let app = if current {
            let stored = model::read_app(&session).map_err(failed)?;
            merge_app(&stored, base, new)
        } else {
            new.clone()
        };
        statements.extend(model::app_statements(&app));
    }
    for (id, DatabaseChange { base, new }) in batch.databases.values() {
        let prefs = match base {
            Some(base) if current => {
                let stored = model::read_database(&session, id).map_err(failed)?;
                merge_database(&stored, base, new)
            }
            _ => new.clone(),
        };
        statements.extend(model::database_statements(id, &prefs));
    }
    for (id, guardrails) in batch.guardrails.values() {
        statements.extend(model::guardrails_statements(id, guardrails));
    }
    // Clears first: the entries still queued were recorded after them.
    for id in batch.cleared.values() {
        statements.push(model::clear_history(id));
    }
    let mut history: BTreeMap<String, (StoreIdentity, Vec<HistoryEntry>)> = BTreeMap::new();
    for (id, entry) in batch.history {
        history
            .entry(id.key())
            .or_insert_with(|| (id, Vec::new()))
            .1
            .push(entry);
    }
    for (id, entries) in history.values() {
        let last = model::read_last_history_seq(&session, id).map_err(failed)?;
        statements.extend(model::history_statements(
            id,
            entries,
            last + 1,
            MAX_HISTORY_PER_DATABASE,
        ));
    }
    if let Some(library) = &batch.library {
        statements.extend(model::replace_library(library));
    }
    session
        .run_in_transaction(statements, model::run_options())
        .wait()
        .map_err(failed)?;
    // Dropping the session releases the lease before the next save is taken.
    drop(session);
    Ok(())
}
