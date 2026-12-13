//! The Library section of the Query sidebar (issue #54): saved queries kept
//! for every database, beside each database's own.
//!
//! The library is one list for the whole app, [`LibraryState`] in the shell.
//! It is read off the UI thread when a Query tab first shows
//! (`SettingsStore::load_library`), and saved whole after each change
//! (`SettingsStore::save_library`): the last save wins. Its rules are the
//! core's (`relatitor_core::query::library`).
//!
//! - A saved statement's row copies or moves it into the library; a library
//!   row copies it into the database showing. A name the other list has is
//!   refused with the reason, never changed on its own.
//! - A click on a library row loads it and runs nothing, as a saved row does.
//! - Run loads it, then checks it on the database showing with `EXPLAIN`, on
//!   a runner of the check's own, under the tab's guardrails and timeout
//!   (ADR-0048). A clean plan runs it through the tab's own Run. A warning,
//!   such as an unknown label, shows a card with each notification, and the
//!   statement runs only with Run anyway. When safe mode will not plan it
//!   the card says it cannot check, and why, and offers Run anyway too. A
//!   check that fails shows the failure in the tab's notice and runs
//!   nothing. Every library query is checked: where it was saved is not
//!   kept. A database's own saved statements are not checked.
//! - Import reads a file the person picks, at most
//!   `MAX_IMPORT_BYTES`, off the UI thread, and adds what the core accepts;
//!   the report says what was added, renamed and left out. Nothing in it runs.
//!   Export writes the versioned JSON or the statements as Cypher; a line
//!   under the caption says that kept parameter values go into the file.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement, PathPromptOptions,
    SharedString, Subscription, Task, Window, actions, div, prelude::*, px,
};
use relatitor_core::query::history::first_line;
use relatitor_core::query::library::{
    self as rules, CANNOT_CHECK_TEXT, CheckOutcome, MAX_IMPORT_BYTES, check_outcome, check_request,
    export_cypher, export_json, import_json,
};
use relatitor_core::query::saved::{check_name, find, param_rows_of};
use relatitor_core::query::{
    self, QueryFailure, QueryOutput, QueryRequest, QueryResult, RunKind, params_from_rows,
};
use relatitor_core::result::Notification;
use relatitor_core::session::SessionError;
use relatitor_core::settings::SavedQuery;
use relatitor_core::shell::{DatabaseId, OpenDatabase};

use super::super::messages;
use super::saved::{description_line, name_field};
use super::{LoadedFrom, SavedEdit, SidebarState, saved_list};
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState, run_query};
use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::Interaction;
use crate::ui::button::{Button, ButtonKind};
use crate::ui::interaction::Interactive;
use crate::ui::list_row::{format_count, row_look};
use crate::ui::section_caption::SectionCaption;

actions!(
    library,
    [
        /// Import a library file: add its saved queries to the library.
        /// Nothing in it runs.
        ImportLibrary,
        /// Export the library as the versioned JSON the app imports.
        ExportLibrary,
        /// Export the library as Cypher, each statement under comments.
        ExportLibraryCypher,
        /// Run the library query last loaded, checked with EXPLAIN first.
        RunLibraryQuery,
        /// Copy the library query last loaded into this database's saved
        /// queries.
        CopyLibraryToDatabase,
    ]
);

actions!(
    saved_query,
    [
        /// Copy the saved statement last loaded into the library.
        CopySavedToLibrary,
        /// Move the saved statement last loaded into the library.
        MoveSavedToLibrary,
    ]
);

/// The section's title.
pub const TITLE: &str = "Library";

/// What the section says before the library is read.
pub const LOADING: &str = "Loading the library…";

/// What the section says when the library is empty.
pub const EMPTY: &str =
    "Copy or move a saved query here to keep it for every database, or import a library file.";

/// The line under the caption when a query keeps parameter values: export
/// writes them to the file (ADR-0034).
pub const EXPORT_VALUES_NOTE: &str =
    "Export writes kept parameter values to the file. Values can hold secrets.";

/// What the card says while the check runs.
pub const CHECKING: &str = "Checking the statement on this database with EXPLAIN…";

/// The card's first line when the engine warned.
pub const WARNINGS_TITLE: &str =
    "The engine warned about this statement on this database. It has not run.";

/// What the section says when a palette action needs a loaded query.
pub const LOAD_FIRST: &str = "Load a saved or library query from the sidebar first.";

/// What the section says when the statement changed while it was checked.
pub const CHANGED: &str = "The statement in the editor changed after the check, so it did not run.";

/// The file formats the library exports to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryExport {
    /// The versioned JSON the app imports.
    Json,
    /// The statements as Cypher, under comments.
    Cypher,
}

impl LibraryExport {
    /// The name the save dialog suggests.
    pub fn suggested_name(self) -> &'static str {
        match self {
            Self::Json => "query-library.json",
            Self::Cypher => "query-library.cypher",
        }
    }

    /// The file's contents.
    pub fn contents(self, queries: &[SavedQuery]) -> String {
        match self {
            Self::Json => export_json(queries),
            Self::Cypher => export_cypher(queries),
        }
    }
}

/// A line the section shows: what an import or export did, or why a change
/// was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryNotice {
    /// One or more lines.
    pub text: String,
    /// A refusal or a failure, shown with the warning icon; otherwise the
    /// info icon.
    pub warning: bool,
}

impl LibraryNotice {
    fn info(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            warning: false,
        }
    }

    fn warning(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            warning: true,
        }
    }
}

/// Where a check is.
#[derive(Debug, Clone, PartialEq)]
pub enum CheckPhase {
    /// The `EXPLAIN` runs.
    Checking,
    /// The engine warned; waiting for Run anyway or Cancel.
    Warnings(Vec<Notification>),
    /// Safe mode would not plan it; waiting for Run anyway or Cancel.
    CannotCheck,
}

/// One library query being checked before it runs on a database.
pub struct LibraryCheck {
    /// The database it runs on.
    pub database: DatabaseId,
    /// The library query's name.
    pub name: String,
    /// The statement checked, as loaded into the editor.
    pub statement: String,
    pub phase: CheckPhase,
    request: QueryRequest,
    started: Instant,
    /// The check's own runner: the tab's runner and its result stay as they
    /// are. Dropping it cancels the `EXPLAIN`.
    runner: Entity<QueryRunner<QueryOutput>>,
    _subscription: Subscription,
}

/// The library, kept for the whole app: a field of the shell.
#[derive(Default)]
pub struct LibraryState {
    /// The library's queries, in order.
    pub queries: Vec<SavedQuery>,
    /// Whether it has been read from the settings store (or there is none).
    pub loaded: bool,
    /// Why it could not be read. It is then not changed, so a save cannot
    /// drop what the store holds.
    pub failed: Option<String>,
    loading: Option<Task<()>>,
    /// The check of a library query before it runs, if one is under way.
    pub check: Option<LibraryCheck>,
    /// How the last check ended, for the start word `library-run:`.
    pub last_check: Option<CheckOutcome>,
    /// What the last import, export or refusal said.
    pub notice: Option<LibraryNotice>,
    /// Delete was pressed on library query `n`: the section asks to confirm.
    pub confirm_delete: Option<usize>,
}

impl LibraryState {
    /// Whether the library can be changed: read, and read without a failure.
    pub fn ready(&self) -> bool {
        self.loaded && self.failed.is_none()
    }

    /// Whether a check's `EXPLAIN` is running.
    pub fn is_checking(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|check| check.phase == CheckPhase::Checking)
    }
}

/// Starts reading the library, the first time a Query tab shows. Cheap every
/// frame after.
pub fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.library.loaded || shell.library.loading.is_some() {
        return;
    }
    let Some(store) = shell.persist.store.clone() else {
        shell.library.loaded = true;
        return;
    };
    // The store opens a snapshot of settings.rl to read: never on the UI
    // thread.
    let reading = cx.background_spawn(async move { store.load_library() });
    shell.library.loading = Some(cx.spawn(async move |this, cx| {
        let read = reading.await;
        this.update(cx, |shell, cx| {
            shell.library.loading = None;
            shell.library.loaded = true;
            match read {
                Ok(queries) => shell.library.queries = queries,
                Err(err) => {
                    // The error names the settings store, never a value.
                    log::warn!("library: the library could not be read: {err}");
                    shell.library.failed = Some(format!("The library could not be read: {err}"));
                }
            }
            cx.notify();
        })
        .ok();
    }));
}

/// Handles the library's actions for database `id`.
pub fn on_actions<E: InteractiveElement>(el: E, id: DatabaseId, cx: &mut Context<Shell>) -> E {
    el.on_action(cx.listener(|shell, _: &ImportLibrary, _, cx| shell.import_library(cx)))
        .on_action(cx.listener(|shell, _: &ExportLibrary, _, cx| {
            shell.export_library(LibraryExport::Json, cx)
        }))
        .on_action(cx.listener(|shell, _: &ExportLibraryCypher, _, cx| {
            shell.export_library(LibraryExport::Cypher, cx)
        }))
        .on_action(cx.listener(move |shell, _: &RunLibraryQuery, _, cx| {
            if let Some(name) = shell.loaded_library_name(id) {
                shell.run_library_query(id, &name, cx);
            }
        }))
        .on_action(cx.listener(move |shell, _: &CopyLibraryToDatabase, _, cx| {
            if let Some(name) = shell.loaded_library_name(id) {
                shell.copy_library_to_database(id, &name, cx);
            }
        }))
        .on_action(cx.listener(move |shell, _: &CopySavedToLibrary, _, cx| {
            if let Some(name) = shell.loaded_saved_name(id) {
                shell.copy_saved_to_library(id, &name, false, cx);
            }
        }))
        .on_action(cx.listener(move |shell, _: &MoveSavedToLibrary, _, cx| {
            if let Some(name) = shell.loaded_saved_name(id) {
                shell.copy_saved_to_library(id, &name, true, cx);
            }
        }))
}

/// Registers the library's actions. Called by the sidebar's provider.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    // Titles say "statement", not "query": the palette's search for "query"
    // finds the Query tab.
    r.register(ActionEntry::new::<ImportLibrary>(
        "library.import",
        "Import a library file of saved statements",
        ActionScope::Sidebar,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<ExportLibrary>(
        "library.export",
        "Export the library of saved statements as JSON",
        ActionScope::Sidebar,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<ExportLibraryCypher>(
        "library.export_cypher",
        "Export the library of saved statements as Cypher",
        ActionScope::Sidebar,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<RunLibraryQuery>(
        "library.run",
        "Run the library statement last loaded, checked with EXPLAIN first",
        ActionScope::Sidebar,
        MapsTo::Relate("EXPLAIN, then relate query"),
    ))?;
    r.register(ActionEntry::new::<CopyLibraryToDatabase>(
        "library.copy_to_database",
        "Copy the library statement last loaded to this database",
        ActionScope::Sidebar,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<CopySavedToLibrary>(
        "saved_query.copy_to_library",
        "Copy the saved statement last loaded to the library",
        ActionScope::Sidebar,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<MoveSavedToLibrary>(
        "saved_query.move_to_library",
        "Move the saved statement last loaded to the library",
        ActionScope::Sidebar,
        MapsTo::AppOnly,
    ))
}

/// The folder the file dialogs open in: the home folder, or the current one.
fn start_folder() -> PathBuf {
    std::env::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// Why a file to import was not read.
#[derive(Debug)]
enum ReadFailure {
    TooLarge(u64),
    Io(std::io::Error),
}

/// Reads at most [`MAX_IMPORT_BYTES`] and one more byte of `path`, so that a
/// larger file is refused without being read whole. The length on disk is
/// checked first.
fn read_bounded(path: &Path) -> Result<Vec<u8>, ReadFailure> {
    let limit = MAX_IMPORT_BYTES as u64;
    let length = std::fs::metadata(path).map_err(ReadFailure::Io)?.len();
    if length > limit {
        return Err(ReadFailure::TooLarge(length));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(ReadFailure::Io)?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(ReadFailure::Io)?;
    Ok(bytes)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn queries_words(n: usize) -> String {
    if n == 1 {
        "1 query".to_owned()
    } else {
        format!("{n} queries")
    }
}

impl Shell {
    /// The library as it is now, for the tests and the start words.
    pub(in crate::shell) fn library(&self) -> &LibraryState {
        &self.library
    }

    fn set_library_notice(&mut self, notice: Option<LibraryNotice>, cx: &mut Context<Shell>) {
        self.library.notice = notice;
        cx.notify();
    }

    /// Replaces the library, saves it, and clears what referred to a row.
    fn change_library(&mut self, queries: Vec<SavedQuery>, cx: &mut Context<Shell>) {
        if queries == self.library.queries {
            return;
        }
        self.library.queries = queries;
        self.library.confirm_delete = None;
        if let Some(store) = &self.persist.store {
            // The whole library: the last save wins.
            store.save_library(&self.library.queries);
        }
        cx.notify();
    }

    /// Whether the library can be changed now; when not, the section says
    /// why.
    fn library_ready(&mut self, cx: &mut Context<Shell>) -> bool {
        if self.library.ready() {
            return true;
        }
        let text = self
            .library
            .failed
            .clone()
            .unwrap_or_else(|| LOADING.to_owned());
        self.set_library_notice(Some(LibraryNotice::warning(text)), cx);
        false
    }

    fn loaded_from(&self, id: DatabaseId) -> Option<&LoadedFrom> {
        self.query
            .get(id)
            .and_then(|tab| tab.sidebar.loaded.as_ref())
    }

    /// The library query last loaded into database `id`'s editor, or a
    /// notice saying to load one.
    fn loaded_library_name(&mut self, id: DatabaseId) -> Option<String> {
        match self.loaded_from(id) {
            Some(LoadedFrom::Library(name)) => Some(name.clone()),
            _ => {
                self.library.notice = Some(LibraryNotice::warning(LOAD_FIRST));
                None
            }
        }
    }

    /// The saved statement last loaded into database `id`'s editor, or a
    /// notice saying to load one.
    fn loaded_saved_name(&mut self, id: DatabaseId) -> Option<String> {
        match self.loaded_from(id) {
            Some(LoadedFrom::Saved(name)) => Some(name.clone()),
            _ => {
                self.library.notice = Some(LibraryNotice::warning(LOAD_FIRST));
                None
            }
        }
    }

    /// Copies, or with `remove` moves, database `id`'s saved statement
    /// `name` into the library. A name the library has is refused with the
    /// reason; nothing changes.
    pub(in crate::shell) fn copy_saved_to_library(
        &mut self,
        id: DatabaseId,
        name: &str,
        remove: bool,
        cx: &mut Context<Shell>,
    ) {
        if !self.library_ready(cx) {
            return;
        }
        let Some(saved) = self
            .route
            .workspace()
            .get(id)
            .and_then(saved_list)
            .map(<[SavedQuery]>::to_vec)
        else {
            return;
        };
        let mut library = self.library.queries.clone();
        let mut remaining = saved.clone();
        let copied = if remove {
            rules::move_to_library(&mut remaining, &mut library, name)
        } else {
            rules::copy_to_library(&saved, &mut library, name)
        };
        match copied {
            Ok(at) => {
                let words = if remove { "Moved" } else { "Copied" };
                let notice = format!("{words} {} to the library.", library[at].name);
                self.change_library(library, cx);
                if remove {
                    self.change_preferences(id, move |prefs| prefs.saved_queries = remaining, cx);
                    if let Some(tab) = self.query.get_mut(id) {
                        tab.sidebar.confirm_delete = None;
                        tab.sidebar.editing = None;
                    }
                }
                self.set_library_notice(Some(LibraryNotice::info(notice)), cx);
            }
            Err(err) => self.set_library_notice(Some(LibraryNotice::warning(err.to_string())), cx),
        }
    }

    pub(in crate::shell) fn copy_saved_to_library_at(
        &mut self,
        id: DatabaseId,
        at: usize,
        cx: &mut Context<Shell>,
    ) {
        if let Some(name) = self.saved_name_at(id, at) {
            self.copy_saved_to_library(id, &name, false, cx);
        }
    }

    pub(in crate::shell) fn move_saved_to_library_at(
        &mut self,
        id: DatabaseId,
        at: usize,
        cx: &mut Context<Shell>,
    ) {
        if let Some(name) = self.saved_name_at(id, at) {
            self.copy_saved_to_library(id, &name, true, cx);
        }
    }

    fn saved_name_at(&self, id: DatabaseId, at: usize) -> Option<String> {
        self.route
            .workspace()
            .get(id)
            .and_then(saved_list)
            .and_then(|list| list.get(at))
            .map(|q| q.name.clone())
    }

    fn library_name_at(&self, at: usize) -> Option<String> {
        self.library.queries.get(at).map(|q| q.name.clone())
    }

    /// Copies library query `name` into database `id`'s saved statements. A
    /// name the database has is refused with the reason.
    pub(in crate::shell) fn copy_library_to_database(
        &mut self,
        id: DatabaseId,
        name: &str,
        cx: &mut Context<Shell>,
    ) {
        let Some(mut saved) = self
            .route
            .workspace()
            .get(id)
            .and_then(saved_list)
            .map(<[SavedQuery]>::to_vec)
        else {
            return;
        };
        match rules::copy_to_database(&self.library.queries, &mut saved, name) {
            Ok(at) => {
                let notice = format!(
                    "Copied {} to this database's saved queries.",
                    saved[at].name
                );
                self.change_preferences(id, move |prefs| prefs.saved_queries = saved, cx);
                self.set_library_notice(Some(LibraryNotice::info(notice)), cx);
            }
            Err(err) => self.set_library_notice(Some(LibraryNotice::warning(err.to_string())), cx),
        }
    }

    /// Loads library query `at` into database `id`'s editor, with its
    /// parameter values, or its names with no value. Nothing runs.
    pub(in crate::shell) fn load_library_query_at(
        &mut self,
        id: DatabaseId,
        at: usize,
        cx: &mut Context<Shell>,
    ) {
        let Some(query) = self.library.queries.get(at).cloned() else {
            return;
        };
        let rows = param_rows_of(&query);
        self.open_in_query_rows(id, query.statement, rows, cx);
        if let Some(tab) = self.query.get_mut(id) {
            tab.sidebar.loaded = Some(LoadedFrom::Library(query.name));
        }
    }

    pub(in crate::shell) fn run_library_query_at(
        &mut self,
        id: DatabaseId,
        at: usize,
        cx: &mut Context<Shell>,
    ) {
        if let Some(name) = self.library_name_at(at) {
            self.run_library_query(id, &name, cx);
        }
    }

    /// Loads library query `name` into database `id`'s editor, then checks
    /// it with `EXPLAIN` on the check's own runner. How the check ends
    /// decides whether it runs ([`Self::on_library_check_done`]). A
    /// parameter with no value is reported, as Run does, and nothing is
    /// checked or run.
    pub(in crate::shell) fn run_library_query(
        &mut self,
        id: DatabaseId,
        name: &str,
        cx: &mut Context<Shell>,
    ) {
        let Some(index) = find(&self.library.queries, name) else {
            self.set_library_notice(
                Some(LibraryNotice::warning(
                    rules::TransferError::NotFound.to_string(),
                )),
                cx,
            );
            return;
        };
        if self.library.is_checking() {
            self.set_query_notice(id, Some(messages::busy_notice()), cx);
            return;
        }
        let query = self.library.queries[index].clone();
        let rows = param_rows_of(&query);
        self.open_in_query_rows(id, query.statement.clone(), rows.clone(), cx);
        if let Some(tab) = self.query.get_mut(id) {
            tab.sidebar.loaded = Some(LoadedFrom::Library(query.name.clone()));
        }
        // A check left from before goes; its runner is dropped and stops.
        self.library.check = None;
        self.library.last_check = None;
        self.library.notice = None;
        let Some(tab) = self.query.get(id) else {
            return;
        };
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        if tab.is_busy(cx) {
            self.set_query_notice(id, Some(messages::busy_notice()), cx);
            return;
        }
        let params = match params_from_rows(&rows) {
            Ok(params) => params,
            Err((at, err)) => {
                let row = rows
                    .get(at)
                    .map(|row| row.clean_name().to_owned())
                    .unwrap_or_default();
                self.set_query_notice(id, Some(messages::bad_param_notice(at, &row, &err)), cx);
                return;
            }
        };
        let options = tab.guardrails.run_options(session.safe_mode());
        let request = check_request(query.statement.clone(), params, options);
        if let Err(missing) = query::check(&request) {
            if let Some(tab) = self.query.get_mut(id) {
                tab.params.set_open(true);
            }
            self.set_query_notice(id, Some(messages::missing_params_notice(&missing)), cx);
            return;
        }
        let runner = cx.new(|_| QueryRunner::<QueryOutput>::new());
        let subscription = cx.subscribe(&runner, |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                shell.on_library_check_done(cx);
            }
        });
        let sent = request.clone();
        if runner
            .update(cx, |r, cx| run_query(r, session, sent, cx))
            .is_err()
        {
            return;
        }
        self.library.check = Some(LibraryCheck {
            database: id,
            name: query.name,
            statement: query.statement,
            phase: CheckPhase::Checking,
            request,
            started: Instant::now(),
            runner,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// The check's `EXPLAIN` ended: runs a clean statement, shows the card
    /// for a warning or for safe mode, or the failure.
    fn on_library_check_done(&mut self, cx: &mut Context<Shell>) {
        let Some(check) = self.library.check.as_mut() else {
            return;
        };
        let state = check.runner.read(cx).state().clone();
        let output = check.runner.update(cx, |r, _| r.take_result());
        let id = check.database;
        let snapshot_at = self
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.session())
            .map_or_else(std::time::SystemTime::now, |s| s.snapshot_time());
        let request = check.request.clone();
        let took = check.started.elapsed();
        let outcome = match (state, output) {
            (RunState::Finished { took }, Some(output)) => check_outcome(Ok(&QueryResult {
                request,
                output,
                took,
                snapshot_at,
            })),
            (state, _) => check_outcome(Err(&QueryFailure {
                request,
                error: match state {
                    RunState::Failed(err) => err,
                    RunState::TimedOut { limit } => SessionError::TimedOut { limit },
                    RunState::Cancelled => SessionError::Cancelled,
                    _ => SessionError::Closed,
                },
                took,
            })),
        };
        self.library.last_check = Some(outcome.clone());
        match outcome {
            CheckOutcome::Clean => {
                let statement = check.statement.clone();
                self.library.check = None;
                self.run_checked(id, &statement, cx);
            }
            CheckOutcome::Warnings(warnings) => check.phase = CheckPhase::Warnings(warnings),
            CheckOutcome::CannotCheckSafeMode => check.phase = CheckPhase::CannotCheck,
            CheckOutcome::Failed(err) => {
                self.library.check = None;
                self.set_query_notice(id, Some(messages::notice_for_error(&err)), cx);
            }
        }
        cx.notify();
    }

    /// Runs database `id`'s editor through Run, if it still holds the
    /// statement that was checked.
    fn run_checked(&mut self, id: DatabaseId, statement: &str, cx: &mut Context<Shell>) {
        let same = self
            .query
            .get(id)
            .is_some_and(|tab| tab.editor.read(cx).text() == statement);
        if same {
            self.run_query(id, RunKind::Run, cx);
        } else {
            self.set_library_notice(Some(LibraryNotice::warning(CHANGED)), cx);
        }
    }

    /// Run anyway, on the card: runs the statement the engine warned about,
    /// or that could not be checked.
    pub(in crate::shell) fn run_library_anyway(&mut self, cx: &mut Context<Shell>) {
        let Some(check) = self
            .library
            .check
            .take_if(|check| check.phase != CheckPhase::Checking)
        else {
            return;
        };
        self.run_checked(check.database, &check.statement, cx);
        cx.notify();
    }

    /// Cancel, on the card: nothing runs. A check still running is stopped.
    pub(in crate::shell) fn cancel_library_check(&mut self, cx: &mut Context<Shell>) {
        if let Some(check) = self.library.check.take() {
            check.runner.update(cx, |r, cx| r.stop(cx));
        }
        cx.notify();
    }

    /// Opens the name field, in the Library section, to rename library query
    /// `at` and change its description.
    fn start_renaming_library(
        &mut self,
        id: DatabaseId,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let Some(query) = self.library.queries.get(at).cloned() else {
            return;
        };
        self.library.confirm_delete = None;
        self.open_name_field(
            id,
            SavedEdit::RenameLibrary(at),
            &query.name,
            &query.description,
            window,
            cx,
        );
    }

    /// Renames library query `index` to `typed` and sets its description. A
    /// name another library query has is refused with the reason.
    pub(in crate::shell) fn rename_library_query(
        &mut self,
        id: DatabaseId,
        index: usize,
        typed: &str,
        description: String,
        cx: &mut Context<Shell>,
    ) {
        if !self.library_ready(cx) {
            return;
        }
        let name = match check_name(&self.library.queries, typed, Some(index)) {
            Ok(name) => name,
            Err(err) => {
                let reason = err.to_string();
                self.update_query_tab(id, cx, |tab, _| tab.sidebar.name_error = Some(reason));
                return;
            }
        };
        let mut library = self.library.queries.clone();
        if let Some(query) = library.get_mut(index) {
            query.name = name;
            query.description = description;
        }
        self.change_library(library, cx);
        self.update_query_tab(id, cx, |tab, _| {
            tab.sidebar.editing = None;
            tab.sidebar.name_error = None;
        });
    }

    fn ask_to_delete_library(&mut self, id: DatabaseId, at: usize, cx: &mut Context<Shell>) {
        self.library.confirm_delete = Some(at);
        self.update_query_tab(id, cx, |tab, _| tab.sidebar.editing = None);
        cx.notify();
    }

    fn cancel_delete_library(&mut self, cx: &mut Context<Shell>) {
        self.library.confirm_delete = None;
        cx.notify();
    }

    /// Deletes the library query Delete was pressed on.
    fn delete_library_query(&mut self, cx: &mut Context<Shell>) {
        let Some(at) = self.library.confirm_delete else {
            return;
        };
        if !self.library_ready(cx) {
            return;
        }
        let mut library = self.library.queries.clone();
        if at < library.len() {
            library.remove(at);
        }
        self.change_library(library, cx);
        self.cancel_delete_library(cx);
    }

    /// Asks for a library file, reads it off the UI thread, and adds what it
    /// holds ([`Self::import_library_bytes`]).
    pub(in crate::shell) fn import_library(&mut self, cx: &mut Context<Shell>) {
        if !self.library_ready(cx) {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(err)) => {
                    let notice =
                        LibraryNotice::warning(format!("Could not open the file dialog: {err}"));
                    this.update(cx, |shell, cx| shell.set_library_notice(Some(notice), cx))
                        .ok();
                    None
                }
            };
            let Some(path) = path else {
                return;
            };
            let reading = path.clone();
            let read = cx
                .background_spawn(async move { read_bounded(&reading) })
                .await;
            this.update(cx, |shell, cx| match read {
                Ok(bytes) => shell.import_library_bytes(&bytes, cx),
                Err(ReadFailure::TooLarge(bytes)) => {
                    let err = rules::ImportError::TooLarge { bytes };
                    shell.set_library_notice(Some(LibraryNotice::warning(err.to_string())), cx);
                }
                Err(ReadFailure::Io(err)) => {
                    let text = format!("Could not read {}: {err}", file_name(&path));
                    shell.set_library_notice(Some(LibraryNotice::warning(text)), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Adds the queries a library file holds, as the core reads them, to the
    /// end of the library, and says in words what was added, renamed and
    /// left out. A file the core refuses adds nothing. Nothing runs.
    pub(in crate::shell) fn import_library_bytes(&mut self, bytes: &[u8], cx: &mut Context<Shell>) {
        if !self.library_ready(cx) {
            return;
        }
        match import_json(bytes, &self.library.queries) {
            Ok(report) => {
                let mut library = self.library.queries.clone();
                library.extend(report.added.iter().cloned());
                self.change_library(library, cx);
                let notice = LibraryNotice {
                    text: report.words(),
                    warning: !report.skipped.is_empty(),
                };
                self.set_library_notice(Some(notice), cx);
            }
            Err(err) => self.set_library_notice(Some(LibraryNotice::warning(err.to_string())), cx),
        }
    }

    /// Asks where to save, then writes the library there as `format` off the
    /// UI thread.
    pub(in crate::shell) fn export_library(
        &mut self,
        format: LibraryExport,
        cx: &mut Context<Shell>,
    ) {
        if !self.library_ready(cx) {
            return;
        }
        let contents = format.contents(&self.library.queries);
        let count = self.library.queries.len();
        let chosen = cx.prompt_for_new_path(&start_folder(), Some(format.suggested_name()));
        cx.spawn(async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(err)) => {
                    let notice =
                        LibraryNotice::warning(format!("Could not open the save dialog: {err}"));
                    this.update(cx, |shell, cx| shell.set_library_notice(Some(notice), cx))
                        .ok();
                    return;
                }
            };
            let written = path.clone();
            let outcome = cx
                .background_spawn(async move { std::fs::write(&written, contents) })
                .await;
            let notice = match outcome {
                Ok(()) => LibraryNotice::info(format!(
                    "Exported {} to {}.",
                    queries_words(count),
                    file_name(&path)
                )),
                Err(err) => LibraryNotice::warning(format!(
                    "Could not export to {}: {err}",
                    file_name(&path)
                )),
            };
            this.update(cx, |shell, cx| shell.set_library_notice(Some(notice), cx))
                .ok();
        })
        .detach();
    }
}

// --- Drawing -------------------------------------------------------------------

fn muted_line(text: impl Into<SharedString>, theme: &Theme) -> AnyElement {
    SMALL
        .apply(div())
        .px(px(12.))
        .pb(px(4.))
        .text_color(theme.muted)
        .child(text.into())
        .into_any_element()
}

/// The Library section, under Saved queries, for `db`.
pub fn section(
    shell: &Shell,
    db: &OpenDatabase,
    sidebar: Option<&SidebarState>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let id = db.id();
    let library = &shell.library;
    let ready = library.ready() && sidebar.is_some();
    let end = div()
        .flex()
        .items_center()
        .gap(px(2.))
        .child(
            MONO.apply(div())
                .child(format_count(library.queries.len() as u64)),
        )
        .child(
            div().debug_selector(|| "library-import".into()).child(
                Button::icon_only("library-import", Icon::Download, "Import…")
                    .disabled(!ready)
                    .on_click(cx.listener(|shell, _, _, cx| shell.import_library(cx))),
            ),
        )
        .child(
            div().debug_selector(|| "library-export".into()).child(
                Button::icon_only("library-export", Icon::Upload, "Export…")
                    .disabled(!ready)
                    .on_click(
                        cx.listener(|shell, _, _, cx| {
                            shell.export_library(LibraryExport::Json, cx)
                        }),
                    ),
            ),
        )
        .child(
            div()
                .debug_selector(|| "library-export-cypher".into())
                .child(
                    Button::icon_only("library-export-cypher", Icon::Code, "Export as .cypher…")
                        .disabled(!ready)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.export_library(LibraryExport::Cypher, cx)
                        })),
                ),
        );
    let caption = SectionCaption::new(TITLE).end(end);
    let mut section = div()
        .debug_selector(|| "library-section".into())
        .flex()
        .flex_col()
        .child(caption);
    if let Some(failed) = &library.failed {
        return section
            .child(notice_lines(failed, true, &theme))
            .into_any_element();
    }
    let Some(sidebar) = sidebar.filter(|_| library.loaded) else {
        return section
            .child(muted_line(LOADING, &theme))
            .into_any_element();
    };
    let keeps_values = library
        .queries
        .iter()
        .any(|q| q.keeps_values && !q.parameters.is_empty());
    if keeps_values {
        section = section.child(
            div()
                .debug_selector(|| "library-export-values-note".into())
                .child(muted_line(EXPORT_VALUES_NOTE, &theme)),
        );
    }
    if let Some(check) = library.check.as_ref().filter(|c| c.database == id) {
        section = section.child(check_card(check, &theme, cx));
    }
    if let Some(notice) = &library.notice {
        section = section.child(
            div()
                .debug_selector(|| "library-notice".into())
                .child(notice_lines(&notice.text, notice.warning, &theme)),
        );
    }
    if let Some(SavedEdit::RenameLibrary(at)) = sidebar.editing
        && at < library.queries.len()
    {
        section = section.child(name_field(
            id,
            SavedEdit::RenameLibrary(at),
            sidebar,
            &theme,
            cx,
        ));
    }
    if let Some(at) = library.confirm_delete
        && let Some(query) = library.queries.get(at)
    {
        section = section.child(confirm_delete(query, cx));
    }
    if library.queries.is_empty() {
        return section.child(muted_line(EMPTY, &theme)).into_any_element();
    }
    let rows: Vec<AnyElement> = library
        .queries
        .iter()
        .enumerate()
        .map(|(at, query)| library_row(id, at, query, &theme, cx))
        .collect();
    section.children(rows).into_any_element()
}

/// Lines of words with an icon: the warning icon for a refusal or failure,
/// the info icon otherwise.
fn notice_lines(text: &str, warning: bool, theme: &Theme) -> AnyElement {
    let (glyph, colour) = if warning {
        (Icon::Warning, theme.warn)
    } else {
        (Icon::Info, theme.muted)
    };
    div()
        .flex()
        .gap(px(4.))
        .px(px(12.))
        .pb(px(6.))
        .child(
            div()
                .flex_none()
                .pt(px(2.))
                .text_color(colour)
                .child(icon(glyph).size(px(12.))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .children(text.lines().map(|line| {
                    SMALL
                        .apply(div())
                        .text_color(theme.text)
                        .child(line.to_owned())
                })),
        )
        .into_any_element()
}

fn confirm_delete(query: &SavedQuery, cx: &mut Context<Shell>) -> AnyElement {
    div()
        .debug_selector(|| "library-confirm-delete".into())
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .pb(px(6.))
        .child(
            SMALL
                .apply(div())
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(super::saved::confirm_words(&query.name)),
        )
        .child(
            div()
                .debug_selector(|| "library-delete-confirm".into())
                .child(
                    Button::new("library-delete-confirm", "Delete")
                        .kind(ButtonKind::Danger)
                        .on_click(cx.listener(|shell, _, _, cx| shell.delete_library_query(cx))),
                ),
        )
        .child(
            Button::new("library-delete-cancel", "Cancel")
                .on_click(cx.listener(|shell, _, _, cx| shell.cancel_delete_library(cx))),
        )
        .into_any_element()
}

/// The card shown while a library query is checked, and after, when the
/// engine warned or safe mode would not plan it: what was found, and Run
/// anyway and Cancel. Nothing runs from here on its own.
fn check_card(check: &LibraryCheck, theme: &Theme, cx: &mut Context<Shell>) -> AnyElement {
    let card = div()
        .debug_selector(|| "library-check".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .mx(px(8.))
        .mb(px(8.))
        .p(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line_strong)
        .bg(theme.raised)
        .child(
            BODY.apply(div())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(check.name.clone()),
        );
    let line = |selector: &'static str, glyph: Icon, colour, text: String| {
        div()
            .debug_selector(move || selector.into())
            .flex()
            .gap(px(4.))
            .child(
                div()
                    .flex_none()
                    .pt(px(2.))
                    .text_color(colour)
                    .child(icon(glyph).size(px(12.))),
            )
            .child(SMALL.apply(div()).min_w_0().child(text))
    };
    let card = match &check.phase {
        CheckPhase::Checking => card.child(line(
            "library-check-running",
            Icon::Clock,
            theme.muted,
            CHECKING.to_owned(),
        )),
        CheckPhase::Warnings(warnings) => card
            .child(line(
                "library-check-warnings",
                Icon::Warning,
                theme.warn,
                WARNINGS_TITLE.to_owned(),
            ))
            .children(warnings.iter().enumerate().map(|(at, n)| {
                div()
                    .debug_selector(move || format!("library-check-warning-{at}"))
                    .flex()
                    .flex_col()
                    .pl(px(16.))
                    .child(SMALL.apply(div()).child(n.title.clone()))
                    .child(
                        MONO.apply(div())
                            .text_color(theme.muted)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(n.code.clone()),
                    )
                    .when(!n.description.is_empty(), |this| {
                        this.child(
                            SMALL
                                .apply(div())
                                .text_color(theme.muted)
                                .child(n.description.clone()),
                        )
                    })
            })),
        CheckPhase::CannotCheck => card.child(line(
            "library-check-cannot",
            Icon::Info,
            theme.warn,
            CANNOT_CHECK_TEXT.to_owned(),
        )),
    };
    let waiting = check.phase != CheckPhase::Checking;
    card.child(
        div()
            .flex()
            .gap(px(6.))
            .when(waiting, |this| {
                this.child(
                    div().debug_selector(|| "library-run-anyway".into()).child(
                        Button::new("library-run-anyway", "Run anyway")
                            .on_click(cx.listener(|shell, _, _, cx| shell.run_library_anyway(cx))),
                    ),
                )
            })
            .child(
                div()
                    .debug_selector(|| "library-check-cancel".into())
                    .child(
                        Button::new("library-check-cancel", "Cancel").on_click(
                            cx.listener(|shell, _, _, cx| shell.cancel_library_check(cx)),
                        ),
                    ),
            ),
    )
    .into_any_element()
}

/// One library query: its name, its description when it has one, and its
/// first line in Fira Code, muted; Run, Copy to this database, Rename and
/// Delete at the end. A click on it loads it.
fn library_row(
    id: DatabaseId,
    at: usize,
    query: &SavedQuery,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let text = div()
        .id(("library-row", at))
        .debug_selector(move || format!("library-row-{at}"))
        .flex()
        .flex_col()
        .justify_center()
        .flex_1()
        .min_w_0()
        .min_h(px(40.))
        .py(px(3.))
        .px(px(8.))
        .rounded(px(4.))
        .border_1()
        .child(
            BODY.apply(div())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(query.name.clone()),
        )
        .when(!query.description.trim().is_empty(), |this| {
            this.child(description_line(&query.description, theme))
        })
        .child(
            MONO.apply(div())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(theme.muted)
                .child(first_line(&query.statement)),
        );
    let text = Interactive::Live
        .apply(
            text,
            |state: Interaction| row_look(false, state, theme),
            theme,
        )
        .on_click(cx.listener(move |shell, _, _, cx| shell.load_library_query_at(id, at, cx)));
    let button = |name: &'static str, glyph: Icon, label: &'static str| {
        Button::icon_only((name, at), glyph, label)
    };
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .mx(px(4.))
        .child(text)
        .child(
            div()
                .debug_selector(move || format!("library-run-{at}"))
                .child(
                    button("library-run", Icon::Play, "Run, checked with EXPLAIN first").on_click(
                        cx.listener(move |shell, _, _, cx| shell.run_library_query_at(id, at, cx)),
                    ),
                ),
        )
        .child(
            div()
                .debug_selector(move || format!("library-copy-to-database-{at}"))
                .child(
                    button(
                        "library-copy-to-database",
                        Icon::Copy,
                        "Copy to this database",
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(name) = shell.library_name_at(at) {
                            shell.copy_library_to_database(id, &name, cx);
                        }
                    })),
                ),
        )
        .child(
            div()
                .debug_selector(move || format!("library-rename-{at}"))
                .child(
                    button("library-rename", Icon::Edit, "Rename").on_click(cx.listener(
                        move |shell, _, window, cx| {
                            shell.start_renaming_library(id, at, window, cx)
                        },
                    )),
                ),
        )
        .child(
            div()
                .debug_selector(move || format!("library-delete-{at}"))
                .child(button("library-delete", Icon::Trash, "Delete").on_click(
                    cx.listener(move |shell, _, _, cx| shell.ask_to_delete_library(id, at, cx)),
                )),
        )
        .into_any_element()
}
