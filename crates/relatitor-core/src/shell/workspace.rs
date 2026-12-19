//! The open-database workspace (issue #130): every database the window has open,
//! each with its session, mode, tab, selection, result and graphs, and which one
//! is showing.
//!
//! Opening a store can take a while, so it is split in two. [`Workspace::begin_open`]
//! adds the database at once, in the [`OpenState::Opening`] state, and the caller
//! runs [`open_session`] off the UI thread, then hands the outcome to
//! [`Workspace::finish_open`]. Closing is the same: [`Workspace::close`] drops the
//! session before it returns, and [`Workspace::begin_close`] hands the session out
//! so the caller can drop it off the UI thread, then call [`Workspace::finish_close`].
//!
//! Dropping a [`Session`] cancels its running statement and releases the store
//! before `drop` returns (`docs/architecture.md`, "Sessions"). Every database
//! opens as a read-only snapshot (ADR-0006). Only an explicit change takes a writer lease.
//!
//! The workspace holds no UI type (ADR-0004). The app keeps one graph surface per
//! open database beside it, keyed by [`DatabaseId`] (ADR-0047).

use std::path::{Component, Path};

use super::route::{DatabaseRef, DatabaseTab, Mode, Selected};
use super::selection::SelectedElements;
use crate::catalog::CatalogState;
use crate::engine::Engine;
use crate::explore::ExploreState;
use crate::graph::GraphModel;
use crate::graph::provenance;
use crate::query::{QueryFailure, QueryResult};
use crate::session::{LimitChoices, Location, OpenConfig, Session, SessionError, SessionKind};
use crate::settings::{DatabasePreferences, LabelColours, Lens};

/// One open database, for as long as it is open. Ids are never reused within a
/// workspace, so a late reply for a closed database cannot reach a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DatabaseId(u64);

impl DatabaseId {
    /// The id as a number, for logs and element ids.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Where an open database stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenState {
    /// Its session is being opened, off the UI thread.
    Opening,
    /// Its session is open.
    Open,
    /// Its session could not be opened.
    Failed(SessionError),
    /// Its session is being dropped, off the UI thread.
    Closing,
}

impl OpenState {
    /// Whether its session could not be opened. Opening its path again tries
    /// again, in place ([`Workspace::begin_open`]).
    pub fn is_failed(&self) -> bool {
        matches!(self, Self::Failed(_))
    }
}

/// The result displayed in a database's query workspace.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ResultSlot {
    /// No success to display, including after Pin.
    #[default]
    Empty,
    /// The statement completed: its request, its rows or plan, how long it
    /// took and the snapshot it ran on.
    Ready(Box<QueryResult>),
}

/// One database the window has open. See the module documentation.
#[derive(Debug)]
pub struct OpenDatabase {
    id: DatabaseId,
    database: DatabaseRef,
    state: OpenState,
    session: Option<Session>,
    mode: Mode,
    tab: DatabaseTab,
    /// What the inspector shows: one element, several, or none (issue #31).
    selection: SelectedElements,
    result: ResultSlot,
    /// The latest failed attempt, independent of the displayed result.
    query_failure: Option<Box<QueryFailure>>,
    /// The graph of the Overview tab: the schema graph (issue #133 fills it).
    overview_graph: GraphModel,
    /// The graph of the Query tab: the last result (issue #131 fills it).
    query_graph: GraphModel,
    /// The last Ask answer, independent of Query and its pins.
    ask_graph: GraphModel,
    /// The graph of the Explore tab's Graph lens: a sample of the filter's
    /// nodes and the relationships among them (issue #337 fills it).
    explore_graph: GraphModel,
    /// The last valid ontology draft, independent of the data selection.
    ontology_graph: GraphModel,
    /// What the Overview read of this store (issue #18).
    catalog: CatalogState,
    /// Whether the catalog names a composed graph's properties, decided
    /// when the catalog is set.
    composed: bool,
    /// This store's saved preferences: label colours and graph style (issue #30).
    preferences: PreferencesState,
    /// What the Explore tab keeps: the type profile (issue #40).
    explore: ExploreState,
}

impl OpenDatabase {
    fn new(id: DatabaseId, database: DatabaseRef) -> Self {
        Self {
            id,
            database,
            state: OpenState::Opening,
            session: None,
            mode: Mode::ReadOnlySnapshot,
            tab: DatabaseTab::Overview,
            selection: SelectedElements::none(),
            result: ResultSlot::Empty,
            query_failure: None,
            overview_graph: GraphModel::new(),
            query_graph: GraphModel::new(),
            ask_graph: GraphModel::new(),
            explore_graph: GraphModel::new(),
            ontology_graph: GraphModel::new(),
            catalog: CatalogState::NotRead,
            composed: false,
            preferences: PreferencesState::NotLoaded,
            explore: ExploreState::new(),
        }
    }

    pub fn id(&self) -> DatabaseId {
        self.id
    }

    /// The store, as the breadcrumb names it.
    pub fn database(&self) -> &DatabaseRef {
        &self.database
    }

    pub fn state(&self) -> &OpenState {
        &self.state
    }

    /// The session, once the database is open.
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The current mode. Every database starts as a read-only snapshot (ADR-0006).
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Records the mode the database is open in.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// The tab this database shows, and returns to when it is shown again.
    pub fn tab(&self) -> DatabaseTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: DatabaseTab) {
        self.tab = tab;
    }

    /// What the inspector shows for this database: the first selected
    /// element, when there is one.
    pub fn selection(&self) -> Option<&Selected> {
        self.selection.first()
    }

    /// Selects one element, or nothing.
    pub fn select(&mut self, selection: Option<Selected>) {
        self.selection = selection.into();
    }

    /// Every selected element, in order.
    pub fn selected_elements(&self) -> &SelectedElements {
        &self.selection
    }

    /// Selects every element of `selection`.
    pub fn select_many(&mut self, selection: SelectedElements) {
        self.selection = selection;
    }

    /// The successful result the views, inspector and Pin share.
    pub fn result(&self) -> &ResultSlot {
        &self.result
    }

    /// Replacing or explicitly clearing the result retires the diagnostic.
    pub fn set_result(&mut self, result: ResultSlot) {
        self.result = result;
        self.clear_query_failure();
    }

    /// The failed request and its diagnostic, for the status line and Ask.
    pub fn query_failure(&self) -> Option<&QueryFailure> {
        self.query_failure.as_deref()
    }

    pub fn set_query_failure(&mut self, failure: QueryFailure) {
        self.query_failure = Some(Box::new(failure));
    }

    /// Loading another statement keeps the last successful result.
    pub fn clear_query_failure(&mut self) {
        self.query_failure = None;
    }

    /// Pin moves out only the displayed result, leaving any diagnostic.
    pub fn take_result(&mut self) -> ResultSlot {
        std::mem::take(&mut self.result)
    }

    /// The graph `tab` draws, for the tabs that draw one
    /// ([`DatabaseTab::shows_graph`]).
    pub fn graph(&self, tab: DatabaseTab) -> Option<&GraphModel> {
        match tab {
            DatabaseTab::Overview => Some(&self.overview_graph),
            DatabaseTab::Query => Some(&self.query_graph),
            DatabaseTab::Ask => Some(&self.ask_graph),
            DatabaseTab::Explore => Some(&self.explore_graph),
            DatabaseTab::Ontology => Some(&self.ontology_graph),
            _ => None,
        }
    }

    pub fn graph_mut(&mut self, tab: DatabaseTab) -> Option<&mut GraphModel> {
        match tab {
            DatabaseTab::Overview => Some(&mut self.overview_graph),
            DatabaseTab::Query => Some(&mut self.query_graph),
            DatabaseTab::Ask => Some(&mut self.ask_graph),
            DatabaseTab::Explore => Some(&mut self.explore_graph),
            DatabaseTab::Ontology => Some(&mut self.ontology_graph),
            _ => None,
        }
    }

    /// Whether the tab showing draws its graph on the database's graph
    /// surface now: a tab that has a graph ([`DatabaseTab::shows_graph`]),
    /// and on the Explore tab only while the Graph lens shows. The Table,
    /// Map and Time lenses draw no web view (ADR-0047).
    pub fn draws_graph(&self) -> bool {
        match self.tab {
            DatabaseTab::Explore => self.explore.frame.lens == Lens::Graph,
            tab => tab.shows_graph(),
        }
    }

    /// Replaces the graph `tab` draws. Returns false, and keeps nothing, for a
    /// tab that draws no graph.
    pub fn set_graph(&mut self, tab: DatabaseTab, model: GraphModel) -> bool {
        match self.graph_mut(tab) {
            Some(graph) => {
                *graph = model;
                true
            }
            None => false,
        }
    }

    /// What the Overview read of this store's catalog: cold, loaded through
    /// the session, or failed.
    pub fn catalog(&self) -> &CatalogState {
        &self.catalog
    }

    pub fn set_catalog(&mut self, state: CatalogState) {
        self.composed = state.catalog().is_some_and(|catalog| {
            provenance::is_composed(
                catalog
                    .labels
                    .iter()
                    .flat_map(|l| &l.properties)
                    .chain(
                        catalog
                            .relationship_types
                            .iter()
                            .flat_map(|t| &t.properties),
                    )
                    .map(|p| p.name.as_str()),
            )
        });
        self.catalog = state;
    }

    /// Whether this store is a composed graph, by its catalog's property
    /// names ([`provenance::is_composed`]); false until a catalog names them.
    pub fn is_composed(&self) -> bool {
        self.composed
    }

    /// What the Explore tab keeps about this store: the type profile and
    /// the key it was read for (issue #40).
    pub fn explore(&self) -> &ExploreState {
        &self.explore
    }

    pub fn explore_mut(&mut self) -> &mut ExploreState {
        &mut self.explore
    }

    /// Where reading this store's saved preferences stands (issue #30).
    pub fn preferences(&self) -> &PreferencesState {
        &self.preferences
    }

    pub fn set_preferences(&mut self, state: PreferencesState) {
        self.preferences = state;
    }

    /// The preferences, once they are loaded, to change them.
    pub fn preferences_mut(&mut self) -> Option<&mut DatabasePreferences> {
        match &mut self.preferences {
            PreferencesState::Loaded(prefs) => Some(prefs),
            _ => None,
        }
    }

    /// Which label has which colour slot (ADR-0017), once the preferences are
    /// loaded. Pass it to `graph::style::label_slot`.
    pub fn label_colours(&self) -> Option<&LabelColours> {
        match &self.preferences {
            PreferencesState::Loaded(prefs) => Some(&prefs.label_colours),
            _ => None,
        }
    }
}

/// Where reading a store's saved preferences stands. They are read from the
/// settings store off the UI thread when the database is first shown
/// (issue #30).
#[derive(Debug, Clone, Default, PartialEq)]
pub enum PreferencesState {
    /// Not asked for yet.
    #[default]
    NotLoaded,
    /// Being read.
    Loading,
    /// Read, or the defaults when there is no settings store or nothing was
    /// saved.
    Loaded(Box<DatabasePreferences>),
}

/// Every database the window has open, in the order they were opened, and the
/// one that is showing. See the module documentation.
#[derive(Debug, Default)]
pub struct Workspace {
    databases: Vec<OpenDatabase>,
    active: Option<DatabaseId>,
    next_id: u64,
}

impl Workspace {
    /// No database open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `database`, opening, and shows it. If a store at the same path is
    /// already in the workspace, shows that one instead and returns its id: a
    /// store is never opened twice. A database that failed to open is opened
    /// again in place: it shows as opening, keeps its id, tab, selection and
    /// graphs, and the caller runs [`open_session`] again. Check
    /// [`OpenDatabase::state`] and [`OpenDatabase::session`] to know whether an
    /// open is still to run; or use [`find`](Self::find) first.
    pub fn begin_open(&mut self, database: DatabaseRef) -> DatabaseId {
        if let Some(id) = self.find(database.path()) {
            if let Some(db) = self.get_mut(id).filter(|db| db.state.is_failed()) {
                // The failed attempt's finish_open has already arrived, so no
                // late reply can land on the new attempt.
                db.state = OpenState::Opening;
                db.database = database;
            }
            self.active = Some(id);
            return id;
        }
        self.next_id += 1;
        let id = DatabaseId(self.next_id);
        self.databases.push(OpenDatabase::new(id, database));
        self.active = Some(id);
        id
    }

    /// The database open from the store at `path`, ignoring a trailing separator
    /// and `.` parts. One that is closing does not count: its store is being
    /// released, and opening it again makes a new entry. One that failed to
    /// open counts: opening it again tries again in place
    /// ([`begin_open`](Self::begin_open)).
    pub fn find(&self, path: &Path) -> Option<DatabaseId> {
        self.databases
            .iter()
            .find(|db| db.state != OpenState::Closing && same_path(db.database.path(), path))
            .map(|db| db.id)
    }

    /// Takes the open session out for a lease change. A bundle's reader
    /// must close before its writer can open. The same workspace entry keeps
    /// its tab, selection and results while the caller changes the session
    /// off the UI thread, then calls [`Self::finish_open`] (even on failure).
    /// A second change cannot start until the first one has finished.
    #[must_use = "drop the old session off the UI thread, then call finish_open"]
    pub fn begin_session_change(&mut self, id: DatabaseId) -> Option<Session> {
        let db = self.get_mut(id).filter(|db| db.state == OpenState::Open)?;
        let session = db.session.take()?;
        db.state = OpenState::Opening;
        Some(session)
    }

    /// Records how opening `id` went. Returns the session if the database was
    /// closed, or failed, meanwhile: nobody wants it, and the caller drops it off
    /// the UI thread.
    #[must_use = "a returned session must be dropped, off the UI thread"]
    pub fn finish_open(
        &mut self,
        id: DatabaseId,
        result: Result<Session, SessionError>,
    ) -> Option<Session> {
        let Some(db) = self.get_mut(id).filter(|db| db.state == OpenState::Opening) else {
            return result.ok();
        };
        match result {
            Ok(session) => {
                db.mode = match session.kind() {
                    SessionKind::Snapshot => Mode::ReadOnlySnapshot,
                    SessionKind::Live => Mode::ReadOnlyLive,
                    SessionKind::Remote => Mode::Remote,
                    SessionKind::Writer => Mode::Editing,
                };
                db.session = Some(session);
                db.state = OpenState::Open;
            }
            Err(err) => {
                db.mode = Mode::ReadOnlySnapshot;
                db.state = OpenState::Failed(err);
            }
        }
        None
    }

    /// Closes `id` now: removes it and drops its session before returning, so
    /// its store is released. Dropping a session waits for a running statement to
    /// stop, so the app uses [`begin_close`](Self::begin_close) instead. Returns
    /// false if `id` is not open.
    pub fn close(&mut self, id: DatabaseId) -> bool {
        let Some(db) = self.remove(id) else {
            return false;
        };
        drop(db);
        true
    }

    /// Starts closing `id`: it shows as closing, and its session, if it has one,
    /// is handed out to be dropped off the UI thread. Call
    /// [`finish_close`](Self::finish_close) once it is dropped.
    #[must_use = "the returned session must be dropped, then finish_close called"]
    pub fn begin_close(&mut self, id: DatabaseId) -> Option<Session> {
        let db = self.get_mut(id)?;
        db.state = OpenState::Closing;
        db.session.take()
    }

    /// Removes `id` once its session has been dropped.
    pub fn finish_close(&mut self, id: DatabaseId) {
        self.close(id);
    }

    /// Shows `id`. Returns false, and changes nothing, if it is not open.
    pub fn activate(&mut self, id: DatabaseId) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.active = Some(id);
        true
    }

    /// The database showing.
    pub fn active(&self) -> Option<&OpenDatabase> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn active_mut(&mut self) -> Option<&mut OpenDatabase> {
        self.active.and_then(|id| self.get_mut(id))
    }

    pub fn active_id(&self) -> Option<DatabaseId> {
        self.active
    }

    pub fn get(&self, id: DatabaseId) -> Option<&OpenDatabase> {
        self.databases.iter().find(|db| db.id == id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut OpenDatabase> {
        self.databases.iter_mut().find(|db| db.id == id)
    }

    /// Every open database, in the order it was opened.
    pub fn iter(&self) -> impl Iterator<Item = &OpenDatabase> {
        self.databases.iter()
    }

    pub fn len(&self) -> usize {
        self.databases.len()
    }

    pub fn is_empty(&self) -> bool {
        self.databases.is_empty()
    }

    /// Shows the database opened after the one showing, wrapping round. Returns
    /// the one now showing.
    pub fn next_database(&mut self) -> Option<DatabaseId> {
        self.step(1)
    }

    /// Shows the database opened before the one showing, wrapping round. Returns
    /// the one now showing.
    pub fn previous_database(&mut self) -> Option<DatabaseId> {
        self.step(self.databases.len().saturating_sub(1))
    }

    fn step(&mut self, by: usize) -> Option<DatabaseId> {
        let count = self.databases.len();
        if count == 0 {
            return None;
        }
        let at = self.position(self.active?).unwrap_or(0);
        let id = self.databases[(at + by) % count].id;
        self.active = Some(id);
        Some(id)
    }

    fn position(&self, id: DatabaseId) -> Option<usize> {
        self.databases.iter().position(|db| db.id == id)
    }

    /// Takes `id` out. If it was showing, the one opened after it shows, or else
    /// the one before it, or none.
    fn remove(&mut self, id: DatabaseId) -> Option<OpenDatabase> {
        let at = self.position(id)?;
        let db = self.databases.remove(at);
        if self.active == Some(id) {
            self.active = self
                .databases
                .get(at)
                .or_else(|| self.databases.last())
                .map(|db| db.id);
        }
        Some(db)
    }

    /// Puts `session`, opened in `mode`, in place of the session of open database
    /// `id`, such as when a directory store switches between a snapshot and
    /// following its writer live. Returns the old session, which the caller drops
    /// off the UI thread. For a database that is not open (opening, failed,
    /// closing or gone) nothing changes and `session` is handed back as the error,
    /// boxed.
    #[must_use = "the session handed back must be dropped, off the UI thread"]
    pub fn swap_session(
        &mut self,
        id: DatabaseId,
        session: Session,
        mode: Mode,
    ) -> Result<Option<Session>, Box<Session>> {
        // A late switch between snapshot and live must never replace an
        // editor. Changing the lease goes through begin_session_change.
        let Some(db) = self.get_mut(id).filter(|db| {
            db.state == OpenState::Open
                && db.mode.is_read_only()
                && mode.is_read_only()
                && session.kind().is_read_only()
        }) else {
            return Err(Box::new(session));
        };
        db.mode = mode;
        Ok(db.session.replace(session))
    }
}

/// Whether `a` and `b` name the same store, without touching the disk.
fn same_path(a: &Path, b: &Path) -> bool {
    fn parts(p: &Path) -> impl Iterator<Item = Component<'_>> {
        p.components().filter(|c| *c != Component::CurDir)
    }
    parts(a).eq(parts(b))
}

/// Opens `database` as a read-only snapshot (ADR-0006) with `engine`.
///
/// This blocks while the store loads: call it off the UI thread and hand the
/// result to [`Workspace::finish_open`].
pub fn open_session(engine: &dyn Engine, database: &DatabaseRef) -> Result<Session, SessionError> {
    open_session_as(engine, database, Mode::ReadOnlySnapshot)
}

/// Opens `database` in `mode` with `engine`, with safe mode on: see
/// [`open_session_with`].
///
/// This blocks while the store loads: call it off the UI thread.
pub fn open_session_as(
    engine: &dyn Engine,
    database: &DatabaseRef,
    mode: Mode,
) -> Result<Session, SessionError> {
    open_session_with(engine, database, mode, true)
}

/// Opens `database` in `mode` with `engine` and safe mode on or off: a
/// snapshot, or read-only following its writer live, which the engine allows only for a directory store (it
/// refuses a `.rl` file with [`SessionError::Unsupported`]). Edit mode is refused
/// with [`SessionError::Unsupported`]: only [`Session::enter_edit`] may take
/// the writer lease from an open reader (ADR-0006).
///
/// This blocks while the store loads: call it off the UI thread.
pub fn open_session_with(
    engine: &dyn Engine,
    database: &DatabaseRef,
    mode: Mode,
    safe_mode: bool,
) -> Result<Session, SessionError> {
    open_session_with_limits(engine, database, mode, safe_mode, LimitChoices::default())
}

/// Read-only open with a consistent set of session guardrails and limits.
pub fn open_session_with_limits(
    engine: &dyn Engine,
    database: &DatabaseRef,
    mode: Mode,
    safe_mode: bool,
    limits: LimitChoices,
) -> Result<Session, SessionError> {
    if database.served_port().is_some() {
        return Err(SessionError::Unsupported {
            message: "A served connection cannot fall back to opening local files.".into(),
        });
    }
    let location = Location::Path(database.path.clone());
    let config = |kind| {
        OpenConfig::new(kind)
            .with_safe_mode(safe_mode)
            .with_limits(limits)
    };
    match mode {
        Mode::ReadOnlySnapshot => Session::open(engine, &location, config(SessionKind::Snapshot)),
        Mode::ReadOnlyLive => Session::open(engine, &location, config(SessionKind::Live)),
        Mode::Remote => Err(SessionError::Unsupported {
            message: "Choose a served endpoint to open a remote database.".into(),
        }),
        Mode::Editing => Err(SessionError::Unsupported {
            message: "Open read-only first, then enter edit mode (ADR-0006).".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RelateEngine;
    use crate::query::{self, QueryRequest, RunKind};
    use crate::session::{Params, RunOptions, SessionKind};

    fn memory_session() -> Session {
        Session::open_snapshot(&RelateEngine, &Location::Memory).expect("a memory store opens")
    }

    fn opened(workspace: &mut Workspace, path: &str) -> DatabaseId {
        let id = workspace.begin_open(DatabaseRef::from_path(path));
        assert!(workspace.finish_open(id, Ok(memory_session())).is_none());
        id
    }

    #[test]
    fn a_new_workspace_has_nothing_open() {
        let mut workspace = Workspace::new();
        assert!(workspace.is_empty());
        assert!(workspace.active().is_none());
        assert_eq!(workspace.next_database(), None);
        assert_eq!(workspace.previous_database(), None);
    }

    #[test]
    fn opening_shows_the_database_opening_then_open() {
        let mut workspace = Workspace::new();
        let id = workspace.begin_open(DatabaseRef::from_path("/data/movies.rl"));
        let db = workspace.active().expect("the new database shows");
        assert_eq!(db.id(), id);
        assert_eq!(db.state(), &OpenState::Opening);
        assert!(db.session().is_none());
        assert_eq!(db.mode(), Mode::ReadOnlySnapshot);
        assert_eq!(db.tab(), DatabaseTab::Overview);
        assert_eq!(db.result(), &ResultSlot::Empty);
        assert_eq!(db.database().name, "movies.rl");

        assert!(workspace.finish_open(id, Ok(memory_session())).is_none());
        let db = workspace.get(id).unwrap();
        assert_eq!(db.state(), &OpenState::Open);
        assert_eq!(db.session().map(Session::kind), Some(SessionKind::Snapshot));
    }

    #[test]
    fn a_failed_open_keeps_its_error() {
        let mut workspace = Workspace::new();
        let id = workspace.begin_open(DatabaseRef::from_path("/nowhere"));
        let err = SessionError::NotFound {
            path: "/nowhere".into(),
        };
        assert!(workspace.finish_open(id, Err(err.clone())).is_none());
        assert_eq!(workspace.get(id).unwrap().state(), &OpenState::Failed(err));
    }

    #[test]
    fn a_failed_open_is_retried_in_place() {
        let mut workspace = Workspace::new();
        let id = workspace.begin_open(DatabaseRef::from_path("/nowhere"));
        let err = SessionError::NotFound {
            path: "/nowhere".into(),
        };
        assert!(workspace.finish_open(id, Err(err)).is_none());
        assert!(workspace.get(id).unwrap().state().is_failed());
        {
            let db = workspace.get_mut(id).unwrap();
            db.set_tab(DatabaseTab::Query);
            db.select(Some(Selected::Node("n1".into())));
        }

        assert_eq!(
            workspace.begin_open(DatabaseRef::from_path("/nowhere/")),
            id
        );
        assert_eq!(workspace.len(), 1);
        assert_eq!(workspace.active_id(), Some(id));
        let db = workspace.get(id).unwrap();
        assert_eq!(db.state(), &OpenState::Opening);
        assert!(!db.state().is_failed());
        assert_eq!(db.tab(), DatabaseTab::Query);
        assert_eq!(db.selection(), Some(&Selected::Node("n1".into())));

        assert!(workspace.finish_open(id, Ok(memory_session())).is_none());
        assert_eq!(workspace.get(id).unwrap().state(), &OpenState::Open);
        assert_eq!(workspace.len(), 1);
        // An open database is shown, not opened again.
        assert_eq!(workspace.begin_open(DatabaseRef::from_path("/nowhere")), id);
        assert_eq!(workspace.get(id).unwrap().state(), &OpenState::Open);
    }

    #[test]
    fn a_store_made_after_a_failed_open_opens_on_the_second_try() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.rl");
        let database = DatabaseRef::from_path(&path);
        let mut workspace = Workspace::new();

        let id = workspace.begin_open(database.clone());
        let result = open_session(&RelateEngine, &database);
        assert!(
            matches!(result, Err(SessionError::NotFound { .. })),
            "{result:?}"
        );
        assert!(workspace.finish_open(id, result).is_none());
        assert!(workspace.get(id).unwrap().state().is_failed());

        // Fix the problem: make the store.
        let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
        writer
            .run_in_transaction(
                vec![("CREATE (:Thing)".to_owned(), Params::new())],
                RunOptions::unguarded(),
            )
            .wait()
            .unwrap();
        drop(writer);

        // Open it again, without closing the failed entry first.
        assert_eq!(workspace.begin_open(database.clone()), id);
        let result = open_session(&RelateEngine, &database);
        assert!(workspace.finish_open(id, result).is_none());
        let db = workspace.get(id).unwrap();
        assert_eq!(db.state(), &OpenState::Open);
        assert_eq!(db.session().map(Session::kind), Some(SessionKind::Snapshot));
        assert_eq!(workspace.len(), 1);
    }

    #[test]
    fn a_store_already_open_is_shown_not_opened_again() {
        let mut workspace = Workspace::new();
        let first = opened(&mut workspace, "/data/a");
        let second = opened(&mut workspace, "/data/b");
        assert_eq!(workspace.active_id(), Some(second));
        assert_eq!(
            workspace.begin_open(DatabaseRef::from_path("/data/a/")),
            first
        );
        assert_eq!(
            workspace.begin_open(DatabaseRef::from_path("/data/./a")),
            first
        );
        assert_eq!(workspace.len(), 2);
        assert_eq!(workspace.active_id(), Some(first));
        assert_eq!(workspace.find(Path::new("/data/c")), None);
    }

    #[test]
    fn a_session_that_arrives_after_close_is_handed_back() {
        let mut workspace = Workspace::new();
        let id = workspace.begin_open(DatabaseRef::from_path("/data/a"));
        assert!(workspace.close(id));
        assert!(workspace.finish_open(id, Ok(memory_session())).is_some());
        assert!(workspace.is_empty());
        // And one for a database that is closing.
        let id = workspace.begin_open(DatabaseRef::from_path("/data/a"));
        assert!(workspace.begin_close(id).is_none());
        assert!(workspace.finish_open(id, Ok(memory_session())).is_some());
        workspace.finish_close(id);
        assert!(workspace.is_empty());
    }

    #[test]
    fn begin_close_hands_out_the_session_and_shows_closing() {
        let mut workspace = Workspace::new();
        let id = opened(&mut workspace, "/data/a");
        let session = workspace.begin_close(id).expect("the open session");
        assert_eq!(workspace.get(id).unwrap().state(), &OpenState::Closing);
        assert!(workspace.get(id).unwrap().session().is_none());
        // A closing store does not count as open: opening it again is a new entry.
        assert_eq!(workspace.find(Path::new("/data/a")), None);
        drop(session);
        workspace.finish_close(id);
        assert!(workspace.get(id).is_none());
        assert!(!workspace.close(id));
    }

    #[test]
    fn each_database_keeps_its_own_tab_selection_and_graphs() {
        let mut workspace = Workspace::new();
        let a = opened(&mut workspace, "/data/a");
        let b = opened(&mut workspace, "/data/b");
        {
            let db = workspace.get_mut(a).unwrap();
            db.set_tab(DatabaseTab::Query);
            db.select(Some(Selected::Node("n1".into())));
            db.set_query_failure(cancelled("RETURN 1"));
            let mut graph = GraphModel::new();
            graph.slots_mut().slot("Person");
            assert!(db.set_graph(DatabaseTab::Query, graph.clone()));
            assert!(!db.set_graph(DatabaseTab::Schema, graph));
        }
        let db = workspace.get(b).unwrap();
        assert_eq!(db.tab(), DatabaseTab::Overview);
        assert!(db.selection().is_none());
        assert_eq!(db.result(), &ResultSlot::Empty);
        let db = workspace.get(a).unwrap();
        assert_eq!(db.tab(), DatabaseTab::Query);
        assert_eq!(db.selection(), Some(&Selected::Node("n1".into())));
        assert!(db.graph(DatabaseTab::Schema).is_none());
        assert_ne!(db.graph(DatabaseTab::Query), Some(&GraphModel::new()));
        assert_eq!(db.graph(DatabaseTab::Overview), Some(&GraphModel::new()));
        assert_eq!(
            workspace.get(b).unwrap().graph(DatabaseTab::Query),
            Some(&GraphModel::new())
        );
        assert!(workspace.get(b).unwrap().query_failure().is_none());
        assert_eq!(db.query_failure().unwrap().error, SessionError::Cancelled);
        assert_eq!(db.result(), &ResultSlot::Empty);
    }

    fn request(statement: &str) -> QueryRequest {
        QueryRequest {
            statement: statement.into(),
            params: Params::new(),
            kind: RunKind::Run,
            options: RunOptions::default(),
        }
    }

    fn success(db: &OpenDatabase, statement: &str) -> ResultSlot {
        let request = request(statement);
        let session = db.session().unwrap();
        ResultSlot::Ready(Box::new(QueryResult {
            output: query::start(session, &request).wait().unwrap(),
            request,
            took: std::time::Duration::from_millis(12),
            snapshot_at: session.snapshot_time(),
        }))
    }

    fn cancelled(statement: &str) -> QueryFailure {
        QueryFailure {
            request: request(statement),
            error: SessionError::Cancelled,
            took: std::time::Duration::ZERO,
        }
    }

    #[test]
    fn last_result_survives_repeated_failures_and_clearing_the_diagnostic() {
        let mut workspace = Workspace::new();
        let id = opened(&mut workspace, "/data/a");
        let db = workspace.get_mut(id).unwrap();
        let first = success(db, "RETURN 1");
        db.set_result(first.clone());
        for statement in ["RETURN 2", "RETURN 3"] {
            let failure = cancelled(statement);
            db.set_query_failure(failure.clone());
            assert_eq!(db.query_failure(), Some(&failure));
            assert_eq!(db.result(), &first);
        }
        db.clear_query_failure();
        assert!(db.query_failure().is_none());
        assert_eq!(db.result(), &first);

        db.set_query_failure(cancelled("RETURN 4"));
        let next = success(db, "RETURN 5");
        db.set_result(next.clone());
        assert!(db.query_failure().is_none());
        assert_eq!(db.result(), &next);
    }

    #[test]
    fn last_result_moves_to_a_pin_independently_of_the_latest_failure() {
        let mut workspace = Workspace::new();
        let id = opened(&mut workspace, "/data/a");
        let db = workspace.get_mut(id).unwrap();
        let ready = success(db, "RETURN 1");
        let failure = cancelled("RETURN 2");
        db.set_result(ready.clone());
        db.set_query_failure(failure.clone());
        assert_eq!(db.take_result(), ready);
        assert_eq!(db.take_result(), ResultSlot::Empty);
        assert_eq!(db.query_failure(), Some(&failure));
        db.set_result(ResultSlot::Empty);
        assert_eq!(db.result(), &ResultSlot::Empty);
        assert!(db.query_failure().is_none());
    }

    #[test]
    fn composed_is_decided_from_the_catalog_when_it_is_set() {
        use crate::catalog::{Catalog, CatalogSource, Count, PropertyEntry, RelationshipTypeEntry};
        let mut workspace = Workspace::new();
        let id = opened(&mut workspace, "/data/a");
        let db = workspace.get_mut(id).unwrap();
        assert!(!db.is_composed());
        let mut catalog = Catalog {
            source: CatalogSource::Open,
            nodes: Count::Unknown,
            relationships: Count::Unknown,
            labels: Vec::new(),
            relationship_types: vec![RelationshipTypeEntry {
                name: "LINKS".into(),
                count: Count::Unknown,
                properties: vec![PropertyEntry {
                    name: crate::graph::provenance::SOURCES.into(),
                    types: Vec::new(),
                    mandatory: None,
                }],
            }],
            indexes: Vec::new(),
            constraints: Vec::new(),
        };
        db.set_catalog(CatalogState::Loaded(Box::new(catalog.clone())));
        assert!(db.is_composed());
        catalog.relationship_types.clear();
        db.set_catalog(CatalogState::Cold(Box::new(catalog)));
        assert!(!db.is_composed());
        db.set_catalog(CatalogState::NotRead);
        assert!(!db.is_composed());
    }

    #[test]
    fn the_explore_tab_has_a_graph_drawn_only_on_the_graph_lens() {
        let mut workspace = Workspace::new();
        let id = opened(&mut workspace, "/data/a");
        let db = workspace.get_mut(id).unwrap();
        assert_eq!(db.graph(DatabaseTab::Explore), Some(&GraphModel::new()));
        let mut graph = GraphModel::new();
        graph.slots_mut().slot("City");
        assert!(db.set_graph(DatabaseTab::Explore, graph.clone()));
        assert_eq!(db.graph(DatabaseTab::Explore), Some(&graph));
        // The Query graph is its own.
        assert_eq!(db.graph(DatabaseTab::Query), Some(&GraphModel::new()));

        assert_eq!(db.tab(), DatabaseTab::Overview);
        assert!(db.draws_graph());
        db.set_tab(DatabaseTab::Schema);
        assert!(!db.draws_graph());
        db.set_tab(DatabaseTab::Explore);
        assert_eq!(db.explore().frame.lens, Lens::Graph);
        assert!(db.draws_graph());
        for lens in [Lens::Table, Lens::Map, Lens::Time] {
            db.explore_mut().frame.lens = lens;
            assert!(!db.draws_graph(), "{lens:?}");
        }
    }

    #[test]
    fn next_and_previous_wrap_round_in_opening_order() {
        let mut workspace = Workspace::new();
        let a = opened(&mut workspace, "/a");
        let b = opened(&mut workspace, "/b");
        let c = opened(&mut workspace, "/c");
        assert_eq!(workspace.active_id(), Some(c));
        assert_eq!(workspace.next_database(), Some(a));
        assert_eq!(workspace.next_database(), Some(b));
        assert_eq!(workspace.previous_database(), Some(a));
        assert_eq!(workspace.previous_database(), Some(c));
        assert!(workspace.activate(b));
        assert!(!workspace.activate(DatabaseId(99)));
        assert_eq!(workspace.active_id(), Some(b));
    }

    #[test]
    fn closing_the_one_showing_shows_the_next_or_the_one_before() {
        let mut workspace = Workspace::new();
        let a = opened(&mut workspace, "/a");
        let b = opened(&mut workspace, "/b");
        let c = opened(&mut workspace, "/c");
        workspace.activate(b);
        assert!(workspace.close(b));
        assert_eq!(workspace.active_id(), Some(c));
        assert!(workspace.close(c));
        assert_eq!(workspace.active_id(), Some(a));
        // Closing one that is not showing leaves the one showing alone.
        let d = opened(&mut workspace, "/d");
        workspace.activate(a);
        assert!(workspace.close(d));
        assert_eq!(workspace.active_id(), Some(a));
        assert!(workspace.close(a));
        assert_eq!(workspace.active_id(), None);
    }

    #[test]
    fn session_notices_ignore_stale_replies_and_keep_the_global_message() {
        use crate::shell::{Route, SessionNotices};

        let mut route = Route::new();
        let mut notices = SessionNotices::default();
        notices.set_global(Some("global"));
        let a = opened(route.workspace_mut(), "/a/memory.rl");
        let first = notices.begin(a, route.workspace()).unwrap();
        let b = opened(route.workspace_mut(), "/b/memory.rl");
        let second = notices.begin(b, route.workspace()).unwrap();
        notices.set(second, Some("second"));
        notices.set(first, Some("late first"));
        assert_eq!(notices.message(&route), Some(&"second"));
        route.show_fleet();
        assert_eq!(notices.message(&route), Some(&"global"));
        route.show_settings();
        assert_eq!(notices.message(&route), Some(&"global"));
        route.show_database();
        route.workspace_mut().activate(a);
        assert_eq!(notices.message(&route), Some(&"late first"));

        let retry = notices.begin(a, route.workspace()).unwrap();
        notices.set(retry, Some("retry"));
        notices.set(first, None);
        notices.set(first, Some("stale"));
        assert_eq!(notices.message(&route), Some(&"retry"));
        notices.set(retry, None);
        notices.set(retry, Some("after clear"));
        assert_eq!(notices.message(&route), Some(&"global"));

        notices.drop_for(b);
        drop(route.workspace_mut().begin_close(b));
        assert!(notices.begin(b, route.workspace()).is_none());
        let reopened = opened(route.workspace_mut(), "/b/memory.rl");
        route.workspace_mut().finish_close(b);
        assert_ne!(reopened, b);
        notices.set(second, Some("closed"));
        assert!(notices.begin(b, route.workspace()).is_none());
        assert_eq!(notices.message(&route), Some(&"global"));
    }

    #[test]
    fn ids_are_not_reused() {
        let mut workspace = Workspace::new();
        let a = opened(&mut workspace, "/a");
        workspace.close(a);
        let b = opened(&mut workspace, "/a");
        assert_ne!(a, b);
        assert!(b.get() > a.get());
    }

    #[test]
    fn changing_the_session_keeps_the_tab_and_rejects_a_second_change_or_a_late_reply() {
        let mut workspace = Workspace::new();
        let id = opened(&mut workspace, "/data/a");
        let db = workspace.get_mut(id).unwrap();
        db.set_tab(DatabaseTab::Ontology);
        db.select(Some(Selected::Node("n1".into())));
        let old = workspace.begin_session_change(id).unwrap();
        assert!(workspace.begin_session_change(id).is_none());
        let db = workspace.get(id).unwrap();
        assert_eq!(db.state(), &OpenState::Opening);
        assert!(db.session().is_none());
        assert!(workspace.finish_open(id, Ok(old)).is_none());
        let db = workspace.get(id).unwrap();
        assert_eq!(db.tab(), DatabaseTab::Ontology);
        assert_eq!(db.selection(), Some(&Selected::Node("n1".into())));
        let old = workspace.begin_session_change(id).unwrap();
        assert!(workspace.close(id));
        assert!(workspace.finish_open(id, Ok(old)).is_some());
    }

    #[test]
    fn swap_session_replaces_an_open_session_and_its_mode() {
        let mut workspace = Workspace::new();
        let id = opened(&mut workspace, "/data/a");
        let old = workspace
            .swap_session(id, memory_session(), Mode::ReadOnlyLive)
            .expect("an open database takes the new session");
        assert!(old.is_some(), "the old session is handed out");
        assert_eq!(workspace.get(id).unwrap().mode(), Mode::ReadOnlyLive);
        assert_eq!(workspace.get(id).unwrap().state(), &OpenState::Open);
        assert!(workspace.get(id).unwrap().session().is_some());
    }

    #[test]
    fn swap_session_hands_the_session_back_unless_open() {
        let mut workspace = Workspace::new();
        let opening = workspace.begin_open(DatabaseRef::from_path("/data/opening"));
        assert!(
            workspace
                .swap_session(opening, memory_session(), Mode::ReadOnlyLive)
                .is_err()
        );
        assert_eq!(
            workspace.get(opening).unwrap().mode(),
            Mode::ReadOnlySnapshot
        );
        assert!(workspace.get(opening).unwrap().session().is_none());

        let failed = workspace.begin_open(DatabaseRef::from_path("/data/failed"));
        let _ = workspace.finish_open(failed, Err(SessionError::Closed));
        assert!(
            workspace
                .swap_session(failed, memory_session(), Mode::ReadOnlyLive)
                .is_err()
        );

        let closing = opened(&mut workspace, "/data/closing");
        drop(workspace.begin_close(closing));
        assert!(
            workspace
                .swap_session(closing, memory_session(), Mode::ReadOnlyLive)
                .is_err()
        );
        assert!(
            workspace
                .swap_session(DatabaseId(99), memory_session(), Mode::ReadOnlyLive)
                .is_err()
        );
    }

    #[test]
    fn open_session_as_refuses_edit_mode() {
        let err = open_session_as(
            &RelateEngine,
            &DatabaseRef::from_path("/nowhere"),
            Mode::Editing,
        )
        .expect_err("edit mode is not built");
        assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    }

    #[test]
    fn open_session_as_opens_snapshot_and_live_for_a_directory_store() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let path = dir.path().join("store");
        // Make a small directory store with the engine, then let it go.
        {
            let options = relate::OpenOptions::with_mode(relate::OpenMode::Writable);
            let db = relate::Database::open_with(path.to_str().expect("a UTF-8 path"), options)
                .expect("a new directory store");
            let mut conn = db.connect().expect("a connection");
            conn.query("CREATE (:Thing)").expect("a write");
            drop(conn);
            db.checkpoint().expect("a checkpoint");
        }
        let database = DatabaseRef::from_path(&path);
        let snapshot = open_session_as(&RelateEngine, &database, Mode::ReadOnlySnapshot)
            .expect("a snapshot opens");
        assert_eq!(snapshot.kind(), SessionKind::Snapshot);
        drop(snapshot);
        let live = open_session_as(&RelateEngine, &database, Mode::ReadOnlyLive)
            .expect("live opens for a directory store");
        assert_eq!(live.kind(), SessionKind::Live);
    }
}
