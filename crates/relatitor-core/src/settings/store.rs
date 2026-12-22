//! [`SettingsStore`]: the app's own data in one single-file Relate store
//! (ADR-0051).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::app::AppSettings;
use super::database::{
    Composition, DatabaseGuardrails, DatabasePreferences, FleetEdit, FleetPreferences,
    HistoryEntry, MAX_HISTORY_PER_DATABASE, MAX_ONTOLOGY_VERSIONS, OntologyVersion, SavedQuery,
    StoreIdentity,
};
use super::merge::{DatabaseChange, LibraryChange, LibraryConflict, LibraryMove, merge_database};
use super::migrate::{self, MIGRATIONS, SCHEMA_VERSION};
use super::notice::SettingsNotice;
use super::writer::{self, AppChange, Batch, QueuedDatabase};
use super::{SETTINGS_DIR_ENV, SettingsError, SettingsRoot, model, resolve_root};
use crate::engine::{Engine, RelateEngine};
use crate::fleet::context::Context;
use crate::session::{Location, OpenConfig, Session, SessionError, SessionKind};

/// The settings store's file name in the settings folder.
pub const STORE_FILE: &str = "settings.rl";

/// The app's settings and per-database data, in `settings.rl` in one folder.
///
/// Cheap to clone: clones share one cache and one writer thread. Nothing is
/// read or created until it is first used. The first read loads the app
/// settings from a read-only snapshot into memory, and later reads of them
/// come from there. Every save is queued and written on the store's own
/// thread, which takes the writer lease for that save only; saves queued
/// while one is written are combined. [`flush`](Self::flush) waits for them.
///
/// When the store cannot be used as normal, the app runs on defaults and
/// [`notice`](Self::notice) says why.
#[derive(Clone)]
pub struct SettingsStore {
    inner: Arc<Inner>,
}

impl fmt::Debug for SettingsStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SettingsStore")
            .field("root", &self.inner.shared.root)
            .finish_non_exhaustive()
    }
}

/// Receipt for one queued Library edit. A capacity conflict affects only
/// the Library and any paired moves. Store failures still use the notice.
pub struct LibrarySave(mpsc::Receiver<LibraryReceipt>);

/// A database's source rows after the transaction, even on a conflict.
#[derive(Debug, Clone)]
pub struct LibrarySource {
    pub id: StoreIdentity,
    pub preferences: Arc<DatabasePreferences>,
}

#[derive(Debug)]
pub enum LibraryReceipt {
    Edited,
    Moved(LibrarySource),
    Rejected {
        error: LibrarySaveError,
        source: Option<LibrarySource>,
    },
}

impl LibraryReceipt {
    fn committed(outcome: Result<(), LibraryConflict>, source: Option<LibrarySource>) -> Self {
        match (outcome, source) {
            (Ok(()), None) => Self::Edited,
            (Ok(()), Some(source)) => Self::Moved(source),
            (Err(conflict), source) => Self::Rejected {
                error: LibrarySaveError::Conflict(conflict),
                source,
            },
        }
    }
}

/// Why one Library save did not commit.
#[derive(Debug, PartialEq, Eq)]
pub enum LibrarySaveError {
    /// A recoverable conflict with another handle's changes.
    Conflict(LibraryConflict),
    /// The store's notice explains why saving stopped.
    Unavailable,
}

impl LibrarySave {
    /// Wait off the UI thread for the transaction containing this edit.
    pub fn wait(self) -> Result<(), LibrarySaveError> {
        match self.wait_with_source() {
            LibraryReceipt::Edited | LibraryReceipt::Moved(_) => Ok(()),
            LibraryReceipt::Rejected { error, .. } => Err(error),
        }
    }

    /// Return the committed preferences from the same transaction as the move.
    pub fn wait_with_source(self) -> LibraryReceipt {
        self.0.recv().unwrap_or(LibraryReceipt::Rejected {
            error: LibrarySaveError::Unavailable,
            source: None,
        })
    }
}

/// Owned by the clones. Dropping the last one writes what is queued and stops
/// the writer thread.
struct Inner {
    shared: Arc<Shared>,
    writer: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        lock(&self.shared.state).shutdown = true;
        self.shared.changed.notify_all();
        if let Some(writer) = lock(&self.writer).take() {
            let _ = writer.join();
        }
    }
}

/// How long to keep trying when another process holds the store.
#[derive(Debug, Clone, Copy)]
pub(super) struct Retry {
    pub attempts: u32,
    pub pause: Duration,
}

impl Retry {
    /// Four tries over about half a second.
    pub const DEFAULT: Self = Self {
        attempts: 4,
        pause: Duration::from_millis(170),
    };
}

/// What the store's clones and its writer thread share.
pub(super) struct Shared {
    pub root: PathBuf,
    pub engine: Box<dyn Engine>,
    pub retry: Retry,
    pub state: Mutex<State>,
    /// Signalled when something is queued, written or given up.
    pub changed: Condvar,
    /// Held while this process has the store file open, so that a read and a
    /// save in this process never meet. Taken before `state`.
    pub file: Mutex<()>,
}

#[derive(Default)]
pub(super) struct State {
    /// The app settings, once loaded.
    app: Option<AppSettings>,
    /// Whether the store could be read at load. When not, per-database reads
    /// return defaults.
    readable: bool,
    notice: Option<SettingsNotice>,
    /// Each database's preferences as this handle last loaded or queued them,
    /// by [`StoreIdentity::key`]: what a later save of them is merged from
    /// (issue #245).
    known: BTreeMap<String, DatabasePreferences>,
    /// The library as last loaded or queued by this handle (issue #386).
    library: Arc<[SavedQuery]>,
    pub pending: Batch,
    /// Counts of saves queued and written, for `flush`.
    pub queued: u64,
    pub written: u64,
    pub shutdown: bool,
}

impl State {
    /// A move has its own result even when several edits shared a batch.
    /// Reconcile the cache and later saves before sending each receipt.
    pub fn finish_library(&mut self, batch: Batch, result: writer::LibraryResults) {
        let Some(library) = batch.library else { return };
        if result.edit.is_err() {
            self.library = if let Some(pending) = &mut self.pending.library {
                pending.rebase(library.base);
                Arc::clone(&pending.new)
            } else {
                library.base
            };
        }
        for moved in result.moves {
            let key = moved.source.id.key();
            let committed = &moved.source.preferences;
            let latest = if let Some(pending) = self.pending.databases.get_mut(&key) {
                pending.change.rebase(committed);
                &pending.change.new
            } else {
                committed.as_ref()
            };
            self.known.insert(key, latest.clone());
            for (reply, outcome) in moved.replies {
                let _ = reply.send(LibraryReceipt::committed(
                    outcome,
                    Some(moved.source.clone()),
                ));
            }
        }
        for reply in batch.library_replies {
            let _ = reply.send(LibraryReceipt::committed(result.edit, None));
        }
    }

    fn queue_database(
        &mut self,
        id: &StoreIdentity,
        new: DatabasePreferences,
    ) -> &mut QueuedDatabase {
        let key = id.key();
        let base = self.known.insert(key.clone(), new.clone());
        self.pending
            .databases
            .entry(key)
            .and_modify(|pending| pending.change.new.clone_from(&new))
            .or_insert_with(|| QueuedDatabase {
                id: id.clone(),
                change: DatabaseChange { base, new },
                moves: Vec::new(),
            })
    }

    fn saves_allowed(&self) -> bool {
        self.notice.as_ref().is_none_or(|n| !n.saves_disabled())
    }

    /// Records a notice. The first problem is kept, unless a later one stops
    /// saving and the first did not. A notice that stops saving drops what is
    /// queued.
    pub fn set_notice(&mut self, notice: SettingsNotice) {
        let replace = match &self.notice {
            None => true,
            Some(current) => !current.saves_disabled() && notice.saves_disabled(),
        };
        if replace {
            log::warn!("settings: {}", notice.message());
            self.notice = Some(notice);
        }
        if !self.saves_allowed() {
            self.pending = Batch::default();
            self.written = self.queued;
        }
    }
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn store_path(&self) -> PathBuf {
        self.root.join(STORE_FILE)
    }

    /// Runs `open` until it does not report the store locked, or the retries
    /// run out.
    pub fn retry_locked<T>(
        &self,
        mut open: impl FnMut() -> Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let mut attempt = 1;
        loop {
            match open() {
                Err(SessionError::Locked { .. }) if attempt < self.retry.attempts => {
                    attempt += 1;
                    std::thread::sleep(self.retry.pause);
                }
                other => return other,
            }
        }
    }

    /// A read-only snapshot of the store.
    pub fn open_snapshot(&self) -> Result<Session, SessionError> {
        let config = OpenConfig::new(SessionKind::Snapshot)
            .with_safe_mode(false)
            .with_ontology_preview(false);
        let location = Location::path(self.store_path());
        self.retry_locked(|| Session::open(self.engine.as_ref(), &location, config))
    }

    /// The store with its writer lease, created if it is missing, with its
    /// folder: the platform config folder is first created by the first save.
    pub fn open_writer(&self) -> Result<Session, SessionError> {
        fs::create_dir_all(&self.root).map_err(|err| SessionError::Io {
            message: format!("{}: {err}", self.root.display()),
        })?;
        let path = self.store_path();
        self.retry_locked(|| Session::open_or_create_writer(self.engine.as_ref(), &path, false))
    }
}

impl SettingsStore {
    /// The store for this run. `flag` is the app's `--settings-dir` value; the
    /// [`SETTINGS_DIR_ENV`] variable is read from the process environment and a
    /// relative path is taken from the current folder. See [`Self::open_with`].
    pub fn open(flag: Option<&Path>) -> Result<(Self, super::RootSource), SettingsError> {
        let env = std::env::var_os(SETTINGS_DIR_ENV);
        // Without a current folder a relative override stays relative, which the
        // operating system resolves the same way when the folder is used.
        let cwd = std::env::current_dir().unwrap_or_default();
        Self::open_with(flag, env.as_deref(), &cwd)
    }

    /// The store in the folder [`resolve_root`] chooses. An overridden folder is
    /// created, with its parents, if it is missing. The platform config folder (a
    /// `Relatitor` folder under Application Support on macOS, the roaming app data
    /// folder on Windows, or the XDG config folder on Linux) is not: nothing is
    /// created there until something is saved.
    pub fn open_with(
        flag: Option<&Path>,
        env: Option<&OsStr>,
        cwd: &Path,
    ) -> Result<(Self, super::RootSource), SettingsError> {
        let SettingsRoot { path, source } = resolve_root(flag, env, cwd)?;
        if source.is_override() {
            fs::create_dir_all(&path).map_err(|source| SettingsError::Io {
                path: path.clone(),
                source,
            })?;
        }
        Ok((Self::at(path), source))
    }

    /// A store in `root`. Nothing is read or created until the store is used.
    /// Tests use a temporary folder.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self::with_engine(root, Box::new(RelateEngine), Retry::DEFAULT)
    }

    pub(super) fn with_engine(
        root: impl Into<PathBuf>,
        engine: Box<dyn Engine>,
        retry: Retry,
    ) -> Self {
        let shared = Arc::new(Shared {
            root: root.into(),
            engine,
            retry,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            file: Mutex::new(()),
        });
        Self {
            inner: Arc::new(Inner {
                shared,
                writer: Mutex::new(None),
            }),
        }
    }

    /// The folder this store reads and writes.
    pub fn root(&self) -> &Path {
        &self.inner.shared.root
    }

    /// The store file, `settings.rl` in [`root`](Self::root).
    pub fn store_path(&self) -> PathBuf {
        self.inner.shared.store_path()
    }

    /// The app settings. The first call reads the store; later calls return the
    /// settings as last loaded or changed. Defaults, with a
    /// [`notice`](Self::notice), when the store cannot be read.
    pub fn load_app(&self) -> AppSettings {
        self.ensure_loaded();
        lock(&self.inner.shared.state)
            .app
            .clone()
            .unwrap_or_default()
    }

    /// Changes the app settings and queues a save. Changes made through here
    /// one after another never undo each other, so the theme and the window
    /// layout can each be saved on their own. `change` runs with the store
    /// locked and must not call the store.
    ///
    /// Only the fields changed through this handle are written: a field that
    /// another handle on the same folder saved meanwhile is kept (issue
    /// #245). This handle's copy is not refreshed from the store, so it shows
    /// its own value of such a field until the store is read again.
    pub fn update_app(&self, change: impl FnOnce(&mut AppSettings)) {
        self.ensure_loaded();
        let shared = &self.inner.shared;
        let mut state = lock(&shared.state);
        let before = state.app.clone().unwrap_or_default();
        let mut app = before.clone();
        change(&mut app);
        if app == before {
            return;
        }
        state.app = Some(app.clone());
        if state.saves_allowed() {
            // A change already queued keeps the copy it started from.
            let base = state
                .pending
                .app
                .take()
                .map_or(before, |pending| pending.base);
            state.pending.app = Some(AppChange { base, new: app });
            self.queue(state);
        }
    }

    /// Replaces the app settings and queues a save.
    pub fn save_app(&self, settings: &AppSettings) {
        self.update_app(|app| *app = settings.clone());
    }

    /// The preferences saved for one store, or defaults if none were. Reads the
    /// store each time, from a short read-only snapshot; call it off the UI
    /// thread. Preferences queued and not written yet are returned as queued.
    pub fn load_database(&self, id: &StoreIdentity) -> Result<DatabasePreferences, SettingsError> {
        self.ensure_loaded();
        let shared = &self.inner.shared;
        let _file = lock(&shared.file);
        {
            let state = lock(&shared.state);
            if let Some(pending) = state.pending.databases.get(&id.key()) {
                // `save_database` recorded it as known when it was queued.
                return Ok(pending.change.new.clone());
            }
            if !state.readable {
                return Ok(DatabasePreferences::default());
            }
        }
        let mut from_path_only = false;
        let prefs = if shared.store_path().exists() {
            let session = shared.open_snapshot().map_err(SettingsError::Engine)?;
            let mut prefs = model::read_database(&session, id).map_err(SettingsError::Engine)?;
            // Nothing under the id: what was saved under the path before the
            // store reported one (issue #224).
            if prefs == DatabasePreferences::default()
                && let Some(path_only) = id.path_only()
            {
                prefs =
                    model::read_database(&session, &path_only).map_err(SettingsError::Engine)?;
                from_path_only = prefs != DatabasePreferences::default();
            }
            prefs
        } else {
            DatabasePreferences::default()
        };
        let mut state = lock(&shared.state);
        // A save queued while this read ran has recorded what it queued, and
        // is newer; the writer cannot have taken it, as this holds `file`.
        // Preferences found under the path alone are not recorded as known
        // under the id: nothing is saved under the id yet, so its first save
        // is written whole rather than merged into an empty entry.
        if !from_path_only && !state.pending.databases.contains_key(&id.key()) {
            state.known.insert(id.key(), prefs.clone());
        }
        Ok(prefs)
    }

    /// Queues a save of one store's preferences. Its history and guardrails
    /// are kept.
    ///
    /// Only the fields changed since this handle last loaded or saved them
    /// are written: a field that another handle on the same folder saved
    /// meanwhile, such as a saved query, is kept (issue #245). Preferences
    /// this handle never loaded or saved are written whole.
    pub fn save_database(&self, id: &StoreIdentity, prefs: &DatabasePreferences) {
        self.queue_preferences(id, None, prefs);
    }

    /// Save only fields actually edited in a view. An unrelated style edit
    /// must not write stale saved rows back after a move has committed.
    pub fn save_database_edit(
        &self,
        id: &StoreIdentity,
        before: &DatabasePreferences,
        after: &DatabasePreferences,
    ) {
        self.queue_preferences(id, Some(before), after);
    }

    fn queue_preferences(
        &self,
        id: &StoreIdentity,
        before: Option<&DatabasePreferences>,
        prefs: &DatabasePreferences,
    ) {
        self.ensure_loaded();
        let mut state = lock(&self.inner.shared.state);
        if state.saves_allowed() {
            let new = match (state.known.get(&id.key()), before) {
                (Some(known), Some(old)) => merge_database(known, old, prefs),
                _ => prefs.clone(),
            };
            state.queue_database(id, new);
            self.queue(state);
        }
    }

    /// The guardrail pills saved for one store, or `None` when none were: the
    /// store then starts from the defaults. Only the pills changed for it are
    /// `Some`; the others follow the defaults (issue #321). Reads the store each time, from a
    /// short read-only snapshot; call it off the UI thread. Guardrails queued
    /// and not written yet are returned as queued.
    pub fn load_guardrails(
        &self,
        id: &StoreIdentity,
    ) -> Result<Option<DatabaseGuardrails>, SettingsError> {
        self.ensure_loaded();
        let shared = &self.inner.shared;
        let _file = lock(&shared.file);
        {
            let state = lock(&shared.state);
            if let Some((_, guardrails)) = state.pending.guardrails.get(&id.key()) {
                return Ok(Some(*guardrails).filter(|g| !g.is_empty()));
            }
            if !state.readable {
                return Ok(None);
            }
        }
        if !shared.store_path().exists() {
            return Ok(None);
        }
        let session = shared.open_snapshot().map_err(SettingsError::Engine)?;
        let guardrails = model::read_guardrails(&session, id).map_err(SettingsError::Engine)?;
        // Nothing under the id: what was saved under the path before the
        // store reported one (issue #224).
        match (guardrails, id.path_only()) {
            (None, Some(path_only)) => {
                model::read_guardrails(&session, &path_only).map_err(SettingsError::Engine)
            }
            (guardrails, _) => Ok(guardrails),
        }
    }

    /// Queues a save of one store's guardrail pills (issue #276): those that
    /// are `Some`, the pills changed for it (issue #321). Only they are
    /// written: its preferences and history are kept, so this never
    /// undoes a save made elsewhere.
    pub fn save_guardrails(&self, id: &StoreIdentity, guardrails: DatabaseGuardrails) {
        self.ensure_loaded();
        let mut state = lock(&self.inner.shared.state);
        if state.saves_allowed() {
            state
                .pending
                .guardrails
                .insert(id.key(), (id.clone(), guardrails));
            self.queue(state);
        }
    }

    /// Earlier ontology documents, newest first. Call off the UI thread.
    /// Include older path-only versions when this store now reports an id.
    pub fn ontology_versions(
        &self,
        id: &StoreIdentity,
    ) -> Result<Vec<OntologyVersion>, SettingsError> {
        Ok(self
            .ontology_revisions(id)?
            .into_iter()
            .map(|(_, version)| version)
            .collect())
    }

    /// Include stable keys when the caller needs to preserve a selection.
    pub(crate) fn ontology_revisions(
        &self,
        id: &StoreIdentity,
    ) -> Result<Vec<(String, OntologyVersion)>, SettingsError> {
        self.ensure_loaded();
        self.flush()?;
        let shared = &self.inner.shared;
        let _file = lock(&shared.file);
        if !shared.store_path().exists() {
            return Ok(Vec::new());
        }
        let session = shared.open_snapshot().map_err(SettingsError::Engine)?;
        let mut versions = model::read_versions(&session, id)?;
        if versions.len() < MAX_ONTOLOGY_VERSIONS
            && let Some(old) = id.path_only()
        {
            versions.extend(model::read_versions(&session, &old)?);
            versions.truncate(MAX_ONTOLOGY_VERSIONS);
        }
        Ok(versions)
    }

    /// Archive the exact previous document after a confirmed change and
    /// wait for the settings transaction before reporting success.
    pub(crate) fn archive_ontology(
        &self,
        id: &StoreIdentity,
        version: OntologyVersion,
    ) -> Result<(), SettingsError> {
        self.ensure_loaded();
        {
            let mut state = lock(&self.inner.shared.state);
            if state.saves_allowed() {
                state
                    .pending
                    .versions
                    .entry(id.key())
                    .or_insert_with(|| (id.clone(), Vec::new()))
                    .1
                    .push(version);
                self.queue(state);
            }
        }
        self.flush()
    }

    /// Read fleet tags in one settings snapshot. This blocks and belongs
    /// off the UI thread. Scanning stores needs only the returned map.
    pub fn fleet_tags(
        &self,
    ) -> Result<std::collections::HashMap<StoreIdentity, Vec<String>>, SettingsError> {
        self.fleet_snapshot(|session| model::read_tags(session))
    }

    /// Read all corrections, cached ontology facts and mappings off the UI
    /// thread. Only the settings store is opened. Use each registry row's
    /// identity to look up its preferences and check `Row::restore_context`.
    pub fn fleet_preferences(
        &self,
    ) -> Result<std::collections::HashMap<StoreIdentity, FleetPreferences>, SettingsError> {
        self.fleet_snapshot(|session| model::read_fleet(session, None))
    }

    /// The saved composition of one ontology-name group, or `None`. Call off
    /// the UI thread.
    pub fn composition(&self, ontology_name: &str) -> Result<Option<Composition>, SettingsError> {
        self.fleet_snapshot(|session| model::read_composition(session, ontology_name))
    }

    /// Replace the group's sources and accepted matches, and wait for the
    /// settings transaction. Call off the UI thread.
    pub fn save_composition(&self, composition: &Composition) -> Result<(), SettingsError> {
        self.ensure_loaded();
        {
            let mut state = lock(&self.inner.shared.state);
            if let Some(notice) = state.notice.as_ref().filter(|n| n.saves_disabled()) {
                return Err(SettingsError::Unavailable(notice.clone()));
            }
            state.pending.replace(composition.clone());
            self.queue(state);
        }
        self.flush()
    }

    fn fleet_snapshot<T: Default>(
        &self,
        read: impl FnOnce(&Session) -> Result<T, SessionError>,
    ) -> Result<T, SettingsError> {
        self.ensure_loaded();
        self.flush()?;
        let shared = &self.inner.shared;
        let _file = lock(&shared.file);
        if !shared.store_path().exists() {
            return Ok(Default::default());
        }
        let session = shared.open_snapshot().map_err(SettingsError::Engine)?;
        read(&session).map_err(SettingsError::Engine)
    }

    /// Queue just the edited field for `Row::identity()` and its current
    /// context. Call [`Self::flush`] off the UI thread to report any failure
    /// before showing a successful save.
    pub fn save_fleet_edit(&self, id: &StoreIdentity, context: &Context, edit: FleetEdit) {
        self.ensure_loaded();
        let mut state = lock(&self.inner.shared.state);
        if state.saves_allowed() {
            state
                .pending
                .fleet
                .entry(id.key())
                .or_insert_with(|| writer::QueuedFleet {
                    id: id.clone(),
                    edits: Vec::new(),
                })
                .edits
                .push((context.clone(), edit));
            self.queue(state);
        }
    }

    /// Replace this store's tags only. Keep their order, dropping blanks
    /// and repeats. An empty list clears the tags.
    pub fn save_fleet_tags(&self, id: &StoreIdentity, tags: &[String]) {
        self.ensure_loaded();
        let mut state = lock(&self.inner.shared.state);
        if state.saves_allowed() {
            let mut seen = std::collections::HashSet::new();
            let names = tags
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty() && seen.insert(*s))
                .map(str::to_owned)
                .collect();
            state.pending.replace(model::Tags {
                id: id.clone(),
                names,
            });
            self.queue(state);
        }
    }

    /// Queues one statement for a store's history. Its parameter values are
    /// dropped unless [`AppSettings::history_stores_values`] is on. The history
    /// keeps the newest [`MAX_HISTORY_PER_DATABASE`] entries per store.
    pub fn record_history(&self, id: &StoreIdentity, mut entry: HistoryEntry) {
        self.ensure_loaded();
        let mut state = lock(&self.inner.shared.state);
        if !state.saves_allowed() {
            return;
        }
        let keep_values = state.app.as_ref().is_some_and(|a| a.history_stores_values);
        if !keep_values {
            entry.parameter_values = None;
        }
        state.pending.history.push((id.clone(), entry));
        self.queue(state);
    }

    /// Queues the removal of one store's history: the entries saved, and those
    /// queued and not written yet. Entries recorded after this call are kept,
    /// and so are its other preferences. For a store with an id, the history
    /// saved under its path alone goes too (issue #224).
    pub fn clear_history(&self, id: &StoreIdentity) {
        self.ensure_loaded();
        let mut state = lock(&self.inner.shared.state);
        if !state.saves_allowed() {
            return;
        }
        state.pending.clear_history(id);
        if let Some(path_only) = id.path_only() {
            state.pending.clear_history(&path_only);
        }
        self.queue(state);
    }

    /// The history of one store, newest first, including entries queued and
    /// not written yet. Reads the store; call it off the UI thread.
    ///
    /// For a store with an id, the history saved under its path alone, before
    /// the store reported one, follows what is saved under the id (issue
    /// #224): it is older, as every entry is recorded under the id once there
    /// is one.
    pub fn history(&self, id: &StoreIdentity) -> Result<Vec<HistoryEntry>, SettingsError> {
        self.ensure_loaded();
        let shared = &self.inner.shared;
        let _file = lock(&shared.file);
        // The identities whose saved history is read, the id's first.
        let (mut entries, to_read): (Vec<HistoryEntry>, Vec<StoreIdentity>) = {
            let state = lock(&shared.state);
            let queued = state
                .pending
                .history
                .iter()
                .rev()
                .filter(|(queued_id, _)| queued_id == id)
                .map(|(_, entry)| entry.clone())
                .collect();
            let to_read = std::iter::once(id.clone())
                .chain(id.path_only())
                .filter(|_| state.readable)
                // A clear not written yet: what the store holds is going.
                .filter(|read| !state.pending.cleared.contains_key(&read.key()))
                .collect();
            (queued, to_read)
        };
        if !to_read.is_empty() && shared.store_path().exists() {
            let session = shared.open_snapshot().map_err(SettingsError::Engine)?;
            for read in &to_read {
                entries.extend(model::read_history(&session, read).map_err(SettingsError::Engine)?);
            }
        }
        entries.truncate(MAX_HISTORY_PER_DATABASE);
        Ok(entries)
    }

    /// The library of saved queries, kept for every database (issue #54), in
    /// order; empty when none were saved. Reads the store each time, from a
    /// short read-only snapshot; call it off the UI thread. A library queued
    /// and not written yet is returned as queued.
    pub fn load_library(&self) -> Result<Vec<SavedQuery>, SettingsError> {
        self.ensure_loaded();
        let shared = &self.inner.shared;
        let _file = lock(&shared.file);
        {
            let state = lock(&shared.state);
            if let Some(change) = &state.pending.library {
                return Ok(change.new.to_vec());
            }
            if !state.readable {
                return Ok(Vec::new());
            }
        }
        let queries = if shared.store_path().exists() {
            let session = shared.open_snapshot().map_err(SettingsError::Engine)?;
            model::read_library(&session).map_err(SettingsError::Engine)?
        } else {
            Vec::new()
        };
        let mut state = lock(&shared.state);
        // A save queued during this read already recorded a newer copy.
        if state.pending.library.is_none() {
            state.library = queries.as_slice().into();
        }
        Ok(queries)
    }

    /// Queues changes since this handle last loaded or saved the library.
    /// Unchanged queries keep their stored values, including removals.
    /// Edits to the same query take the later save (issue #386).
    /// The returned receipt reports capacity conflicts independently of
    /// [`Self::flush`]. Reload the Library to see another handle's changes.
    pub fn save_library(&self, queries: &[SavedQuery]) -> LibrarySave {
        self.queue_library(queries, None)
    }

    /// Queue both sides of a move under one lock. The source row stays in
    /// its database if another handle filled the Library first.
    pub fn save_library_move(
        &self,
        queries: &[SavedQuery],
        id: &StoreIdentity,
        source: &DatabasePreferences,
        movement: LibraryMove,
    ) -> LibrarySave {
        self.queue_library(queries, Some((id, source, movement)))
    }

    fn queue_library(
        &self,
        queries: &[SavedQuery],
        source: Option<(&StoreIdentity, &DatabasePreferences, LibraryMove)>,
    ) -> LibrarySave {
        self.ensure_loaded();
        let (reply, result) = mpsc::channel();
        let mut state = lock(&self.inner.shared.state);
        if state.saves_allowed() {
            let new = Arc::from(queries);
            let base = std::mem::replace(&mut state.library, Arc::clone(&new));
            let change = state.pending.library.get_or_insert_with(|| LibraryChange {
                base,
                new: Arc::clone(&new),
            });
            change.new = new;
            if let Some((id, source, movement)) = source {
                // The move is a separate intent. A reopened database sees
                // the original list until delivery, even across later saves.
                let prefs = state.known.get(&id.key()).unwrap_or(source).clone();
                state
                    .queue_database(id, prefs)
                    .moves
                    .push((movement, reply));
            } else {
                state.pending.library_replies.push(reply);
            }
            self.queue(state);
        }
        LibrarySave(result)
    }

    /// Waits until every save queued so far is written, or given up. For quit
    /// and for tests; it blocks, so the UI thread calls it only on quit.
    /// Returns the notice when saving has stopped.
    pub fn flush(&self) -> Result<(), SettingsError> {
        let shared = &self.inner.shared;
        let mut state = lock(&shared.state);
        let target = state.queued;
        while state.written < target {
            state = shared
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        match &state.notice {
            Some(notice) if notice.saves_disabled() => {
                Err(SettingsError::Unavailable(notice.clone()))
            }
            _ => Ok(()),
        }
    }

    /// Why the store is not being used as normal, if it is not.
    pub fn notice(&self) -> Option<SettingsNotice> {
        self.ensure_loaded();
        lock(&self.inner.shared.state).notice.clone()
    }

    /// Counts one more save and wakes the writer thread, starting it the
    /// first time.
    fn queue(&self, mut state: MutexGuard<'_, State>) {
        state.queued += 1;
        drop(state);
        let mut writer = lock(&self.inner.writer);
        if writer.is_none() {
            let shared = Arc::clone(&self.inner.shared);
            match std::thread::Builder::new()
                .name("relatitor-settings".into())
                .spawn(move || writer::run(&shared))
            {
                Ok(handle) => *writer = Some(handle),
                Err(err) => {
                    lock(&self.inner.shared.state).set_notice(SettingsNotice::Unavailable {
                        message: format!("the settings thread could not start: {err}"),
                    })
                }
            }
        }
        self.inner.shared.changed.notify_all();
    }

    /// Loads the app settings the first time the store is used.
    fn ensure_loaded(&self) {
        let shared = &self.inner.shared;
        if lock(&shared.state).app.is_some() {
            return;
        }
        let _file = lock(&shared.file);
        let mut state = lock(&shared.state);
        if state.app.is_some() {
            return;
        }
        let (app, outcome) = load(shared);
        state.app = Some(app);
        state.readable = matches!(outcome, Loaded::Read | Loaded::Missing);
        if let Loaded::Notice(notice) = outcome {
            state.set_notice(notice);
        }
    }
}

/// How the first read went.
#[derive(Debug)]
enum Loaded {
    /// The store was read.
    Read,
    /// There is no store yet.
    Missing,
    /// The store could not be used; see the notice.
    Notice(SettingsNotice),
}

/// Reads the app settings, migrating an older store first. Every failure gives
/// defaults and says why.
fn load(shared: &Shared) -> (AppSettings, Loaded) {
    let path = shared.store_path();
    let fail = |notice| (AppSettings::default(), Loaded::Notice(notice));
    let unavailable = |message: String| {
        fail(SettingsNotice::Unavailable {
            message: format!("{}: {message}", path.display()),
        })
    };
    match fs::metadata(&path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return (AppSettings::default(), Loaded::Missing);
        }
        Err(err) => return unavailable(err.to_string()),
        Ok(meta) if !meta.is_file() => return unavailable("not a file".into()),
        Ok(_) => {}
    }
    // A file this process may not read is never moved aside or written.
    if let Err(err) = fs::File::open(&path) {
        return unavailable(err.to_string());
    }

    let mut session = match shared.open_snapshot() {
        Ok(session) => session,
        Err(err) => return fail(open_failure(&path, err)),
    };
    let version = match model::read_version(&session) {
        Ok(version) => version,
        Err(err) => return unavailable(err.to_string()),
    };
    if version > SCHEMA_VERSION {
        return fail(SettingsNotice::NewerApp {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    if version < SCHEMA_VERSION {
        // The read lock must go before the writer can take the lease.
        drop(session);
        if let Err(err) = migrate_store(shared, version) {
            return fail(write_failure(&path, err));
        }
        session = match shared.open_snapshot() {
            Ok(session) => session,
            Err(err) => return unavailable(err.to_string()),
        };
    }
    match model::read_app(&session) {
        Ok(app) => (app, Loaded::Read),
        Err(err) => unavailable(err.to_string()),
    }
}

fn migrate_store(shared: &Shared, from: u64) -> Result<(), SessionError> {
    let session = shared.open_writer()?;
    // Read again under the lease: another process may have migrated it.
    let version = model::read_version(&session)?;
    if version >= SCHEMA_VERSION {
        return Ok(());
    }
    log::info!("settings: migrating the settings store from schema {from} to {SCHEMA_VERSION}");
    session
        .run_in_transaction(
            migrate::statements(version, MIGRATIONS),
            model::run_options(),
        )
        .wait()
}

/// The notice for a store that could not be opened to read.
fn open_failure(path: &Path, err: SessionError) -> SettingsNotice {
    match err {
        SessionError::Locked { path } => SettingsNotice::Locked { path },
        SessionError::FormatTooNew { .. } => SettingsNotice::NewerEngine {
            message: err.to_string(),
        },
        SessionError::Unsupported { message } => SettingsNotice::Unavailable { message },
        // A file that the engine does not recognise as a store, or cannot
        // read as one, is damaged: it is moved aside.
        other => move_aside(path, &other.to_string()),
    }
}

/// The notice for a save or a migration that failed.
pub(super) fn write_failure(path: &Path, err: SessionError) -> SettingsNotice {
    match err {
        SessionError::Locked { .. } => SettingsNotice::Locked {
            path: path.to_path_buf(),
        },
        SessionError::FormatTooNew { .. } => SettingsNotice::NewerEngine {
            message: err.to_string(),
        },
        other => SettingsNotice::Unavailable {
            message: other.to_string(),
        },
    }
}

/// Moves a damaged store to `settings.rl.corrupt-<seconds>` beside it.
fn move_aside(path: &Path, reason: &str) -> SettingsNotice {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = path
        .file_name()
        .map_or_else(|| STORE_FILE.into(), |n| n.to_string_lossy().into_owned());
    let mut moved_to = path.with_file_name(format!("{name}.corrupt-{seconds}"));
    let mut n = 1;
    while moved_to.exists() {
        moved_to = path.with_file_name(format!("{name}.corrupt-{seconds}-{n}"));
        n += 1;
    }
    match fs::rename(path, &moved_to) {
        Ok(()) => SettingsNotice::MovedAside {
            moved_to,
            reason: reason.to_owned(),
        },
        Err(err) => SettingsNotice::Unavailable {
            message: format!(
                "{} could not be read ({reason}) or moved aside: {err}",
                path.display()
            ),
        },
    }
}

#[cfg(test)]
mod tests;
