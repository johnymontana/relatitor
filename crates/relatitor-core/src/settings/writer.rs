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
//! A full Library rejects that batch's Library edits and the source removals
//! of its moves. The rest of the batch commits and saving continues.
//!
//! The app settings and each database's preferences are queued with the copy
//! their handle started from, and written merged by field with what the store
//! holds, read under the same lease (`merge.rs`, issue #245): a save never
//! turns back a field that another handle on the same folder saved and this
//! one did not change. A store with a migration still to run, or a database
//! this handle never loaded, has nothing to merge with, and is written whole.

use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};

use super::app::AppSettings;
use super::database::{
    DatabaseGuardrails, FleetEdit, HistoryEntry, MAX_HISTORY_PER_DATABASE, OntologyVersion,
    StoreIdentity,
};
use super::merge::{
    DatabaseChange, LibraryChange, LibraryConflict, LibraryMove, merge_app, merge_library,
};
use super::migrate::{self, MIGRATIONS, SCHEMA_VERSION};
use super::model;
use super::notice::SettingsNotice;
use super::store::{LibraryReceipt, LibrarySource, Shared, lock, write_failure};
use crate::fleet::context::Context;
use crate::result::Value;
use crate::session::SessionError;

/// A queued change to the app settings: the copy its handle started from, and
/// the copy to save.
#[derive(Debug, Clone)]
pub(super) struct AppChange {
    pub base: AppSettings,
    pub new: AppSettings,
}

pub(super) type Reply = mpsc::Sender<LibraryReceipt>;

/// Pair each receipt with its own move throughout the transaction.
#[derive(Debug)]
pub(super) struct QueuedDatabase {
    pub id: StoreIdentity,
    pub change: DatabaseChange,
    pub moves: Vec<(LibraryMove, Reply)>,
}

/// Outcomes are determined under the writer lease. Nothing is sent to
/// the UI until the transaction succeeds and the cache is up to date.
pub(super) struct LibraryResults {
    pub edit: Result<(), LibraryConflict>,
    pub moves: Vec<MoveResults>,
}

pub(super) struct MoveResults {
    pub source: LibrarySource,
    pub replies: Vec<(Reply, Result<(), LibraryConflict>)>,
}

/// Apply edits in arrival order to the latest committed preferences.
#[derive(Debug)]
pub(super) struct QueuedFleet {
    pub id: StoreIdentity,
    pub edits: Vec<(Context, FleetEdit)>,
}

/// A queued save that replaces what one key holds: the latest queued for a
/// key is written, in the batch's transaction. A new kind of save that
/// needs nothing read under the lease is one impl of this trait.
pub(super) trait Replace: std::fmt::Debug + Send {
    /// Unique across kinds: start it with the kind.
    fn key(&self) -> String;
    fn statements(&self) -> Vec<model::Statement>;
}

/// Saves waiting to be written.
#[derive(Debug, Default)]
pub(super) struct Batch {
    pub app: Option<AppChange>,
    /// By [`StoreIdentity::key`].
    pub databases: BTreeMap<String, QueuedDatabase>,
    /// The latest guardrails per database, by [`StoreIdentity::key`]. Written
    /// after [`databases`](Self::databases), each as its own small replace.
    pub guardrails: BTreeMap<String, (StoreIdentity, DatabaseGuardrails)>,
    pub versions: BTreeMap<String, (StoreIdentity, Vec<OntologyVersion>)>,
    pub fleet: BTreeMap<String, QueuedFleet>,
    /// The latest replacement queued for each [`Replace::key`].
    pub replaces: BTreeMap<String, Box<dyn Replace>>,
    pub history: Vec<(StoreIdentity, HistoryEntry)>,
    /// Databases whose saved history is to be removed, by
    /// [`StoreIdentity::key`]. Written before [`history`](Self::history).
    pub cleared: BTreeMap<String, StoreIdentity>,
    /// Merged by query under the writer lease (issue #386).
    pub library: Option<LibraryChange>,
    pub library_replies: Vec<Reply>,
}

impl Batch {
    pub fn is_empty(&self) -> bool {
        self.app.is_none()
            && self.databases.is_empty()
            && self.guardrails.is_empty()
            && self.history.is_empty()
            && self.versions.is_empty()
            && self.fleet.is_empty()
            && self.replaces.is_empty()
            && self.cleared.is_empty()
            && self.library.is_none()
    }

    /// Queues `change`, in place of any change queued for its key.
    pub fn replace(&mut self, change: impl Replace + 'static) {
        self.replaces.insert(change.key(), Box::new(change));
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
        commit(shared, batch, through);
        drop(file);
        shared.changed.notify_all();
    }
}

/// Commit a batch taken under the file lock and finish its receipts only
/// once the transaction has succeeded. The next batch may already be queued.
pub(super) fn commit(shared: &Shared, mut batch: Batch, through: u64) {
    let outcome = write(shared, &mut batch);
    let mut state = lock(&shared.state);
    match outcome {
        Err(notice) => state.set_notice(notice),
        Ok(result) => state.finish_library(batch, result),
    }
    state.written = state.written.max(through);
}

/// Writes one batch in one transaction under a brief writer lease.
fn write(shared: &Shared, batch: &mut Batch) -> Result<LibraryResults, SettingsNotice> {
    if batch.is_empty() {
        return Ok(LibraryResults {
            edit: Ok(()),
            moves: Vec::new(),
        });
    }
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
    let stored;
    let library = if let Some(change) = &batch.library {
        stored = model::read_library(&session).map_err(failed)?;
        let merged = merge_library(&stored, &change.base, &change.new);
        if let Ok(queries) = &merged {
            statements.extend(model::library_statements(&stored, queries));
        }
        merged
    } else {
        Ok(Vec::new())
    };
    let mut sources = Vec::new();
    for QueuedDatabase { id, change, moves } in batch.databases.values_mut() {
        if current && change.base.is_some() {
            change.rebase(&model::read_database(&session, id).map_err(failed)?);
        }
        let replies = moves
            .drain(..)
            .map(|(intent, reply)| (reply, intent.apply(library.as_deref(), &mut change.new)))
            .collect::<Vec<_>>();
        statements.extend(model::database_statements(id, &change.new));
        if !replies.is_empty() {
            sources.push(MoveResults {
                source: LibrarySource {
                    id: id.clone(),
                    preferences: Arc::new(std::mem::take(&mut change.new)),
                },
                replies,
            });
        }
    }
    for (id, guardrails) in batch.guardrails.values() {
        statements.extend(model::guardrails_statements(id, guardrails));
    }
    for (id, versions) in batch.versions.values() {
        statements.extend(model::version_statements(&session, id, versions).map_err(failed)?);
    }
    for change in batch.replaces.values() {
        statements.extend(change.statements());
    }
    if !batch.fleet.is_empty() {
        let keys = batch.fleet.keys().cloned().map(Value::String).collect();
        let mut saved = model::read_fleet(&session, Some(keys)).map_err(failed)?;
        for QueuedFleet { id, edits } in batch.fleet.values_mut() {
            let mut prefs = saved.remove(id).unwrap_or_default();
            for (context, edit) in edits.drain(..) {
                prefs.apply(context, edit);
            }
            statements.extend(model::fleet_statements(id, &prefs).map_err(failed)?);
        }
    }
    // Clears first: the entries still queued were recorded after them.
    for id in batch.cleared.values() {
        statements.push(model::clear_history(id));
    }
    let mut history: BTreeMap<String, (StoreIdentity, Vec<HistoryEntry>)> = BTreeMap::new();
    for (id, entry) in std::mem::take(&mut batch.history) {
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
    if !statements.is_empty() {
        session
            .run_in_transaction(statements, model::run_options())
            .wait()
            .map_err(failed)?;
    }
    // Dropping the session releases the lease before the next save is taken.
    drop(session);
    Ok(LibraryResults {
        edit: library.map(|_| ()),
        moves: sources,
    })
}
