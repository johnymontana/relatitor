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
//! opens as a read-only snapshot (ADR-0006); nothing here takes a writer lease.
//!
//! The workspace holds no UI type (ADR-0004). The app keeps one graph surface per
//! open database beside it, keyed by [`DatabaseId`] (ADR-0047).

use std::path::{Component, Path};

use super::route::{DatabaseRef, DatabaseTab, Mode, Selected};
use crate::engine::Engine;
use crate::graph::GraphModel;
use crate::result::ResultSet;
use crate::session::{Location, Session, SessionError};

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

/// The last result of a database's query workspace. The query runner (issue
/// #131) fills it.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ResultSlot {
    /// Nothing has run yet.
    #[default]
    Empty,
    /// The statement's result. Boxed: a result set is large beside the other
    /// variants.
    Ready(Box<ResultSet>),
    /// Why the statement did not complete.
    Failed(SessionError),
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
    selection: Option<Selected>,
    result: ResultSlot,
    /// The graph of the Overview tab: the schema graph (issue #133 fills it).
    overview_graph: GraphModel,
    /// The graph of the Query tab: the last result (issue #131 fills it).
    query_graph: GraphModel,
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
            selection: None,
            result: ResultSlot::Empty,
            overview_graph: GraphModel::new(),
            query_graph: GraphModel::new(),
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

    /// The mode the database is open in: a read-only snapshot until edit mode
    /// exists (ADR-0006).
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

    /// What the inspector shows for this database.
    pub fn selection(&self) -> Option<&Selected> {
        self.selection.as_ref()
    }

    pub fn select(&mut self, selection: Option<Selected>) {
        self.selection = selection;
    }

    /// The last result of the query workspace.
    pub fn result(&self) -> &ResultSlot {
        &self.result
    }

    pub fn set_result(&mut self, result: ResultSlot) {
        self.result = result;
    }

    /// The graph `tab` draws, for the tabs that draw one
    /// ([`DatabaseTab::shows_graph`]).
    pub fn graph(&self, tab: DatabaseTab) -> Option<&GraphModel> {
        match tab {
            DatabaseTab::Overview => Some(&self.overview_graph),
            DatabaseTab::Query => Some(&self.query_graph),
            _ => None,
        }
    }

    pub fn graph_mut(&mut self, tab: DatabaseTab) -> Option<&mut GraphModel> {
        match tab {
            DatabaseTab::Overview => Some(&mut self.overview_graph),
            DatabaseTab::Query => Some(&mut self.query_graph),
            _ => None,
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
                db.session = Some(session);
                db.state = OpenState::Open;
            }
            Err(err) => db.state = OpenState::Failed(err),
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
    Session::open_snapshot(engine, &Location::Path(database.path.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RelateEngine;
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
            db.set_result(ResultSlot::Failed(SessionError::Cancelled));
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
    fn ids_are_not_reused() {
        let mut workspace = Workspace::new();
        let a = opened(&mut workspace, "/a");
        workspace.close(a);
        let b = opened(&mut workspace, "/a");
        assert_ne!(a, b);
        assert!(b.get() > a.get());
    }
}
