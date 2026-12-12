//! The settings store's writer thread.
//!
//! Saves are queued as a [`Batch`]: the latest app settings, the latest
//! preferences per database, the latest guardrails per database, the databases whose history was cleared, and
//! history entries in the order they were recorded. A clear drops the entries
//! queued for that database before it, and is written before the entries
//! queued after it. The thread takes everything queued, opens the store with its
//! writer lease, writes it in one transaction, and closes the store, which
//! releases the lease. While it writes, new saves gather into the next batch.

use std::collections::BTreeMap;

use super::app::AppSettings;
use super::database::{
    DatabaseGuardrails, DatabasePreferences, HistoryEntry, MAX_HISTORY_PER_DATABASE, StoreIdentity,
};
use super::migrate::{self, MIGRATIONS, SCHEMA_VERSION};
use super::model;
use super::notice::SettingsNotice;
use super::store::{Shared, lock, write_failure};
use crate::session::SessionError;

/// Saves waiting to be written.
#[derive(Debug, Default)]
pub(super) struct Batch {
    pub app: Option<AppSettings>,
    /// By [`StoreIdentity::key`].
    pub databases: BTreeMap<String, (StoreIdentity, DatabasePreferences)>,
    /// The latest guardrails per database, by [`StoreIdentity::key`]. Written
    /// after [`databases`](Self::databases), each as its own small replace.
    pub guardrails: BTreeMap<String, (StoreIdentity, DatabaseGuardrails)>,
    pub history: Vec<(StoreIdentity, HistoryEntry)>,
    /// Databases whose saved history is to be removed, by
    /// [`StoreIdentity::key`]. Written before [`history`](Self::history).
    pub cleared: BTreeMap<String, StoreIdentity>,
}

impl Batch {
    pub fn is_empty(&self) -> bool {
        self.app.is_none()
            && self.databases.is_empty()
            && self.guardrails.is_empty()
            && self.history.is_empty()
            && self.cleared.is_empty()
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
    let mut statements = migrate::statements(version, MIGRATIONS);
    if let Some(app) = &batch.app {
        statements.extend(model::app_statements(app));
    }
    for (id, prefs) in batch.databases.values() {
        statements.extend(model::database_statements(id, prefs));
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
    session
        .run_in_transaction(statements, model::run_options())
        .wait()
        .map_err(failed)?;
    // Dropping the session releases the lease before the next save is taken.
    drop(session);
    Ok(())
}
