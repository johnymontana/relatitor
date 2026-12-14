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
    DatabaseGuardrails, DatabasePreferences, HistoryEntry, MAX_HISTORY_PER_DATABASE, SavedQuery,
    StoreIdentity,
};
use super::migrate::{self, MIGRATIONS, SCHEMA_VERSION};
use super::notice::SettingsNotice;
use super::writer::{self, AppChange, Batch, DatabaseChange, LibraryChange};
use super::{SETTINGS_DIR_ENV, SettingsError, SettingsRoot, model, resolve_root};
use crate::engine::{Engine, RelateEngine};
use crate::query::library::TransferError;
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
pub struct LibrarySave(mpsc::Receiver<Result<(), TransferError>>);

/// Why one Library save did not commit.
#[derive(Debug, PartialEq, Eq)]
pub enum LibrarySaveError {
    /// A recoverable conflict with another handle's changes.
    Conflict(TransferError),
    /// The store's notice explains why saving stopped.
    Unavailable,
}

impl LibrarySave {
    /// Wait off the UI thread for the transaction containing this edit.
    pub fn wait(self) -> Result<(), LibrarySaveError> {
        self.0
            .recv()
            .map_err(|_| LibrarySaveError::Unavailable)?
            .map_err(LibrarySaveError::Conflict)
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
    /// Rebase any newer edits on the last accepted copy, so a rejected
    /// addition is never mistaken for an unchanged query on a retry.
    pub fn reject_library(&mut self, base: Arc<[SavedQuery]>, batch: &Batch) {
        if let Some(pending) = &mut self.pending.library {
            pending.base = base;
        } else {
            self.library = base;
        }
        for (key, (_, change)) in &batch.databases {
            if let Some(known) = self.known.get_mut(key) {
                change.undo_moves(known);
            }
            // A save queued while the writer held the lease was made
            // against the optimistic copy, without the moved rows.
            if let Some((_, pending)) = self.pending.databases.get_mut(key) {
                if let Some(base) = &mut pending.base {
                    change.undo_moves(base);
                }
                change.undo_moves(&mut pending.new);
            }
        }
    }

    fn queue_database(
        &mut self,
        id: &StoreIdentity,
        prefs: &DatabasePreferences,
    ) -> &mut DatabaseChange {
        let key = id.key();
        let base = self.known.insert(key.clone(), prefs.clone());
        // Coalesced saves keep the original base and any paired moves.
        let (_, change) = self.pending.databases.entry(key).or_insert_with(|| {
            (
                id.clone(),
                DatabaseChange {
                    base,
                    new: DatabasePreferences::default(),
                    moved: Vec::new(),
                },
            )
        });
        change.new = prefs.clone();
        change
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
        self.retry_locked(|| Session::create_writer(self.engine.as_ref(), &path, false))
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
            if let Some((_, change)) = state.pending.databases.get(&id.key()) {
                // `save_database` recorded it as known when it was queued.
                return Ok(change.new.clone());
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
        self.ensure_loaded();
        let mut state = lock(&self.inner.shared.state);
        if state.saves_allowed() {
            state.queue_database(id, prefs);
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
        self.queue_library(queries, |_| {})
    }

    /// Queue both sides of a move under one lock. The source row stays in
    /// its database if another handle filled the Library first.
    pub fn save_library_move(
        &self,
        queries: &[SavedQuery],
        id: &StoreIdentity,
        source: &DatabasePreferences,
        at: usize,
    ) -> LibrarySave {
        if source
            .saved_queries
            .get(at)
            .is_none_or(|q| !queries.contains(q))
        {
            let (reply, result) = mpsc::channel();
            let _ = reply.send(Err(TransferError::NotFound));
            return LibrarySave(result);
        }
        self.queue_library(queries, |state| {
            let mut remaining = source.clone();
            let moved = remaining.saved_queries.remove(at);
            state.queue_database(id, &remaining).moved.push((at, moved));
        })
    }

    fn queue_library(
        &self,
        queries: &[SavedQuery],
        paired: impl FnOnce(&mut State),
    ) -> LibrarySave {
        self.ensure_loaded();
        let (reply, result) = mpsc::channel();
        let mut state = lock(&self.inner.shared.state);
        if state.saves_allowed() {
            paired(&mut state);
            let new = Arc::from(queries);
            let base = std::mem::replace(&mut state.library, Arc::clone(&new));
            let change = state.pending.library.get_or_insert_with(|| LibraryChange {
                base,
                new: Arc::clone(&new),
                replies: Vec::new(),
            });
            change.new = new;
            change.replies.push(reply);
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
mod tests {
    use super::*;
    use crate::session::{Location, Store};

    /// An engine that reports every store as written by a newer engine.
    struct TooNewEngine;

    impl Engine for TooNewEngine {
        fn version(&self) -> &str {
            crate::engine::ENGINE_VERSION
        }

        fn describe(&self, _: &Location) -> Result<Store, SessionError> {
            Err(SessionError::FormatTooNew {
                store_format: 99,
                engine_version: crate::engine::ENGINE_VERSION.into(),
            })
        }

        fn open(
            &self,
            _: &Store,
            _: OpenConfig,
        ) -> Result<Box<dyn crate::engine::EngineSession>, SessionError> {
            panic!("a store too new to describe is never opened")
        }
    }

    fn quick() -> Retry {
        Retry {
            attempts: 2,
            pause: Duration::from_millis(10),
        }
    }

    #[test]
    fn a_full_library_rejects_only_the_move_and_allows_a_retry() {
        use crate::query::library::MAX_LIBRARY_QUERIES;
        use crate::query::saved::new_saved_query;
        use crate::session::Params;
        use crate::settings::ThemeChoice;

        let dir = tempfile::tempdir().unwrap();
        let first = SettingsStore::at(dir.path());
        let second = SettingsStore::at(dir.path());
        let id = StoreIdentity::new("/data/a.rl", None);
        let query = |name: String| new_saved_query(name, "RETURN 1".into(), &Params::new(), true);
        let mut original = (1..MAX_LIBRARY_QUERIES)
            .map(|i| query(format!("Query {i}")))
            .collect::<Vec<_>>();
        let source = DatabasePreferences {
            saved_queries: vec![query("Move me".into()), query("Keep me".into())],
            ..DatabasePreferences::default()
        };
        first.save_database(&id, &source);
        first.save_library(&original).wait().unwrap();
        let mut stale = second.load_library().unwrap();
        let mut prefs = second.load_database(&id).unwrap();
        original.push(query("Last slot".into()));
        first.save_library(&original).wait().unwrap();

        // Prevent the writer taking part of this batch before the rest
        // arrives. All three changes share one transaction.
        let file = lock(&second.inner.shared.file);
        second.update_app(|app| app.theme = ThemeChoice::Light);
        prefs.ai_data.result_rows = true;
        second.save_database(&id, &prefs);
        stale.push(prefs.saved_queries[0].clone());
        let moved = second.save_library_move(&stale, &id, &prefs, 0);
        drop(file);
        assert_eq!(
            moved.wait(),
            Err(LibrarySaveError::Conflict(TransferError::LibraryFull))
        );
        second.flush().unwrap();
        assert_eq!(second.notice(), None);
        let observed = SettingsStore::at(dir.path());
        assert_eq!(observed.load_app().theme, ThemeChoice::Light);
        assert_eq!(observed.load_database(&id).unwrap(), prefs);
        assert_eq!(observed.load_library().unwrap(), original);

        // Even the same edit must be retried against the last accepted
        // base, not mistaken for a no-op after the rejected save.
        original.remove(0);
        first.save_library(&original).wait().unwrap();
        second
            .save_library_move(&stale, &id, &prefs, 0)
            .wait()
            .unwrap();
        second.update_app(|app| app.theme = ThemeChoice::Dark);
        second.flush().unwrap();
        original.push(prefs.saved_queries.remove(0));
        let observed = SettingsStore::at(dir.path());
        assert_eq!(observed.load_app().theme, ThemeChoice::Dark);
        assert_eq!(observed.load_library().unwrap(), original);
        assert_eq!(observed.load_database(&id).unwrap(), prefs);
    }

    #[test]
    fn reloading_after_a_conflict_rebases_the_library_and_protects_a_changed_source() {
        use crate::query::library::MAX_LIBRARY_QUERIES;
        use crate::query::saved::new_saved_query;
        use crate::session::Params;

        let dir = tempfile::tempdir().unwrap();
        let first = SettingsStore::at(dir.path());
        let second = SettingsStore::at(dir.path());
        let id = StoreIdentity::new("/data/a.rl", None);
        let query = |name: String| new_saved_query(name, "RETURN 1".into(), &Params::new(), true);
        let mut source = DatabasePreferences {
            saved_queries: vec![query("Saved".into())],
            ..DatabasePreferences::default()
        };
        first.save_database(&id, &source);
        first.flush().unwrap();
        let stale = second.load_database(&id).unwrap();
        assert!(second.load_library().unwrap().is_empty());

        source.saved_queries[0].statement = "RETURN 2".into();
        first.save_database(&id, &source);
        let full = (0..MAX_LIBRARY_QUERIES)
            .map(|i| query(format!("Query {i}")))
            .collect::<Vec<_>>();
        first.save_library(&full).wait().unwrap();
        let save = second.save_library_move(&stale.saved_queries, &id, &stale, 0);
        assert_eq!(
            save.wait(),
            Err(LibrarySaveError::Conflict(TransferError::LibraryFull))
        );
        assert_eq!(first.load_database(&id).unwrap(), source);

        // Without a refreshed merge base the deletion would be ignored
        // and the retry would still exceed capacity.
        let mut refreshed = second.load_library().unwrap();
        assert_eq!(refreshed, full);
        refreshed.pop();
        refreshed.push(stale.saved_queries[0].clone());
        second
            .save_library_move(&refreshed, &id, &stale, 0)
            .wait()
            .unwrap();
        assert_eq!(first.load_library().unwrap(), refreshed);
        assert_eq!(first.load_database(&id).unwrap(), source);
    }

    #[test]
    fn nothing_is_created_until_something_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("never");
        let store = SettingsStore::at(&root);
        assert_eq!(store.store_path(), root.join(STORE_FILE));
        assert_eq!(store.load_app(), AppSettings::default());
        assert_eq!(store.notice(), None);
        let id = StoreIdentity::new("/data/a.rl", None);
        assert_eq!(
            store.load_database(&id).unwrap(),
            DatabasePreferences::default()
        );
        assert!(store.history(&id).unwrap().is_empty());
        store.flush().unwrap();
        assert!(!root.exists());

        // The first save creates the folder and the store.
        store.update_app(|app| app.history_stores_values = true);
        store.flush().unwrap();
        assert!(root.join(STORE_FILE).is_file());
    }

    #[test]
    fn a_store_from_a_newer_engine_is_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STORE_FILE);
        let bytes = b"written by a newer engine".to_vec();
        fs::write(&path, &bytes).unwrap();

        let store = SettingsStore::with_engine(dir.path(), Box::new(TooNewEngine), quick());
        assert_eq!(store.load_app(), AppSettings::default());
        let notice = store.notice().expect("a notice");
        assert!(
            matches!(&notice, SettingsNotice::NewerEngine { message } if message.contains("99")),
            "{notice:?}"
        );
        assert!(notice.saves_disabled());

        store.update_app(|app| app.history_stores_values = true);
        assert!(store.load_app().history_stores_values, "kept for this run");
        store.save_database(
            &StoreIdentity::new("/data/a.rl", None),
            &DatabasePreferences::default(),
        );
        assert!(matches!(
            store.flush(),
            Err(SettingsError::Unavailable(
                SettingsNotice::NewerEngine { .. }
            ))
        ));
        assert_eq!(fs::read(&path).unwrap(), bytes);
        let names: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(names.len(), 1, "nothing moved aside or added");
    }

    #[test]
    fn a_writer_held_in_this_process_shows_the_locked_behaviour() {
        let dir = tempfile::tempdir().unwrap();
        let store = SettingsStore::with_engine(dir.path(), Box::new(RelateEngine), quick());
        store.update_app(|app| app.default_guardrails.row_limit = 7);
        store.flush().unwrap();

        // Another writer takes the lease, as another Relatitor would.
        let holder =
            Session::open_writer(&RelateEngine, &Location::path(store.store_path()), false)
                .unwrap();

        // A fresh store cannot read it: defaults, the notice, no saving.
        let blocked = SettingsStore::with_engine(dir.path(), Box::new(RelateEngine), quick());
        assert_eq!(blocked.load_app(), AppSettings::default());
        assert!(matches!(
            blocked.notice(),
            Some(SettingsNotice::Locked { .. })
        ));

        // The first store, already loaded, tries to save, retries, then stops.
        store.update_app(|app| app.default_guardrails.row_limit = 8);
        let err = store.flush().unwrap_err();
        assert!(
            matches!(
                err,
                SettingsError::Unavailable(SettingsNotice::Locked { .. })
            ),
            "{err}"
        );
        store.update_app(|app| app.default_guardrails.row_limit = 9);
        store.flush().unwrap_err();

        drop(holder);
        let later = SettingsStore::at(dir.path());
        assert_eq!(later.load_app().default_guardrails.row_limit, 7);
        assert_eq!(later.notice(), None);
    }

    #[test]
    fn a_store_that_cannot_be_read_by_this_process_is_not_moved() {
        // A folder where the store file should be: it cannot be opened as a
        // file on any platform, and is left alone.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(STORE_FILE)).unwrap();
        let store = SettingsStore::at(dir.path());
        assert_eq!(store.load_app(), AppSettings::default());
        let notice = store.notice().expect("a notice");
        assert!(
            matches!(notice, SettingsNotice::Unavailable { .. }),
            "{notice:?}"
        );
        store.update_app(|app| app.theme = super::super::ThemeChoice::Dark);
        assert!(store.flush().is_err());
        assert!(dir.path().join(STORE_FILE).is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn write_failures_map_to_notices() {
        let path = Path::new("settings.rl");
        assert!(matches!(
            write_failure(path, SessionError::Locked { path: path.into() }),
            SettingsNotice::Locked { .. }
        ));
        assert!(matches!(
            write_failure(
                path,
                SessionError::FormatTooNew {
                    store_format: 3,
                    engine_version: "1".into()
                }
            ),
            SettingsNotice::NewerEngine { .. }
        ));
        assert!(matches!(
            write_failure(
                path,
                SessionError::Io {
                    message: "x".into()
                }
            ),
            SettingsNotice::Unavailable { .. }
        ));
    }
}
