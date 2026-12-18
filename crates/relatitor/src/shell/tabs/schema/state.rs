//! The Schema tab's state for each open database, and how its rows and
//! profiles follow the catalog.
//!
//! The rows come from the catalog the Overview loads into the workspace
//! ([`CatalogState`]); this tab never runs the catalog statements itself. It
//! rebuilds its rows when the loaded catalog, or the session's snapshot,
//! changes, and forgets its profiles then, since they described other data.
//!
//! A profile runs on the tab's own [`QueryRunner`]: one at a time, with the
//! default guardrails' timeout and the session's own safe mode, so it never
//! reopens a snapshot (ADR-0048).

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use gpui::{AppContext as _, Context, Entity, Subscription, Window};
use relatitor_core::catalog::{
    Catalog, CatalogState, Count, EntityKind, Profile, PropertyRow, filter_rows, profile,
    profile_statements, property_rows,
};
use relatitor_core::session::RunOptions;
use relatitor_core::session::{Session, SessionError};
use relatitor_core::shell::DatabaseId;

use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::ui::search_field::SearchField;
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::virtual_list::VirtualListState;

/// Minimum height of a property row. Long names and type lists wrap (#697).
pub const ROW_HEIGHT: f32 = 40.;

/// What a second Profile says while one runs: refused, not queued (#156).
pub const BUSY: &str = "A profile is running. Stop it or wait for it to end.";

/// The Schema tab of every open database, by id.
#[derive(Default)]
pub struct SchemaTabs {
    by_database: HashMap<DatabaseId, SchemaTab>,
}

impl SchemaTabs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&SchemaTab> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut SchemaTab> {
        self.by_database.get_mut(&id)
    }

    /// Forgets the Schema tab of `id`. Dropping its runner cancels a profile
    /// that is still running.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
    }
}

/// The rows, shared with the table's cell closure without copying them each
/// frame.
#[derive(Debug, Default)]
pub struct Rows {
    pub rows: Vec<PropertyRow>,
    /// How many nodes or relationships each row's owner has, for "of a
    /// sample of 10,000".
    pub counts: Vec<Count>,
}

/// One database's Schema tab.
pub struct SchemaTab {
    pub(super) rows: Rc<Rows>,
    /// The fingerprint of the catalog and snapshot the rows were built from;
    /// `None` until a catalog has loaded.
    pub(super) built_from: Option<u64>,
    /// Indexes into the rows that pass the filter and the search.
    pub(super) visible: Rc<Vec<usize>>,
    pub(super) list: VirtualListState,
    pub(super) search: Entity<TextInput>,
    /// Show only this label's or type's properties.
    pub(super) owner_filter: Option<String>,
    /// Whether the owner filter's list is open.
    pub(super) owner_open: bool,
    /// What each profiled row found, or why it did not finish, by row.
    pub(super) profiles: HashMap<usize, Result<Profile, SessionError>>,
    /// The completed profile shown in full above the table.
    pub(super) details: Option<usize>,
    pub(super) runner: Entity<QueryRunner<Profile>>,
    /// The row being profiled.
    pub(super) profiling: Option<usize>,
    /// A refusal to show above the table, such as [`BUSY`].
    pub(super) notice: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl SchemaTab {
    /// The rows, all of them.
    pub fn rows(&self) -> &[PropertyRow] {
        &self.rows.rows
    }

    /// The rows shown, as indexes into [`SchemaTab::rows`].
    pub fn visible(&self) -> &[usize] {
        &self.visible
    }
}

/// A number that changes when the catalog or the session's snapshot does.
pub fn fingerprint(catalog: &Catalog, session: Option<&Session>) -> u64 {
    let mut hasher = DefaultHasher::new();
    catalog.source.hash(&mut hasher);
    catalog.nodes.hash(&mut hasher);
    catalog.relationships.hash(&mut hasher);
    catalog.labels.hash(&mut hasher);
    catalog.relationship_types.hash(&mut hasher);
    catalog.indexes.hash(&mut hasher);
    catalog.constraints.hash(&mut hasher);
    if let Some(session) = session {
        session.snapshot_time().hash(&mut hasher);
    }
    hasher.finish()
}

/// Makes the Schema tab of `id` if it has none.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if shell.schema.get(id).is_some() {
        return;
    }
    let runner = cx.new(|_| QueryRunner::<Profile>::new());
    let search = SearchField::build("Search properties", None, cx);
    let subscriptions = vec![
        cx.observe(&runner, |_, _, cx| cx.notify()),
        cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                profile_done(shell, id, cx);
            }
        }),
        cx.subscribe(&search, move |shell, _, event: &InputEvent, cx| {
            if *event == InputEvent::Changed {
                refilter(shell, id, cx);
            }
        }),
    ];
    shell.schema.by_database.insert(
        id,
        SchemaTab {
            rows: Rc::default(),
            built_from: None,
            visible: Rc::default(),
            list: VirtualListState::measured(0),
            search,
            owner_filter: None,
            owner_open: false,
            profiles: HashMap::new(),
            details: None,
            runner,
            profiling: None,
            notice: None,
            _subscriptions: subscriptions,
        },
    );
}

/// Rebuilds the rows of `id` when its loaded catalog or snapshot changed
/// since they were built. A catalog that is not loaded (cold, reading again,
/// failed) gives no rows. A profile that is running is stopped, and the
/// profiles are forgotten.
pub(super) fn sync_rows(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    let loaded = match db.catalog() {
        CatalogState::Loaded(catalog) => Some(catalog.as_ref()),
        _ => None,
    };
    let print = loaded.map(|catalog| fingerprint(catalog, db.session()));
    let Some(tab) = shell.schema.get(id) else {
        return;
    };
    if tab.built_from == print {
        return;
    }
    let rows = match loaded {
        Some(catalog) => {
            let rows = property_rows(catalog);
            let counts = rows.iter().map(|row| owner_count(catalog, row)).collect();
            Rows { rows, counts }
        }
        None => Rows::default(),
    };
    let runner = tab.runner.clone();
    runner.update(cx, |r, cx| r.stop(cx));
    if let Some(tab) = shell.schema.get_mut(id) {
        tab.rows = Rc::new(rows);
        tab.built_from = print;
        tab.profiles.clear();
        tab.details = None;
        tab.profiling = None;
        tab.notice = None;
        let known = tab
            .owner_filter
            .as_deref()
            .is_some_and(|o| tab.rows.rows.iter().any(|r| r.owner.name() == o));
        // Kept while no catalog is loaded, so a filter set before the
        // catalog is in, or while it is read again, survives (#252).
        if print.is_some() && !known {
            tab.owner_filter = None;
        }
    }
    refilter(shell, id, cx);
}

fn owner_count(catalog: &Catalog, row: &PropertyRow) -> Count {
    let name = row.owner.name();
    let count = match row.owner.entity() {
        EntityKind::Node => catalog.label(name).map(|l| l.count),
        EntityKind::Relationship => catalog.relationship_type(name).map(|t| t.count),
    };
    count.unwrap_or(Count::Unknown)
}

/// Applies the owner filter and the search to the rows of `id`.
pub(super) fn refilter(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.schema.get_mut(id) else {
        return;
    };
    let search = tab.search.read(cx).text().to_owned();
    let visible = filter_rows(&tab.rows.rows, tab.owner_filter.as_deref(), &search);
    tab.details = tab.details.filter(|at| visible.contains(at));
    // Filtering or reloading can put a different height at the same index.
    tab.list = VirtualListState::measured(visible.len());
    tab.visible = Rc::new(visible);
    cx.notify();
}

/// Shows only the properties of `owner`, or of every owner for `None`.
pub(super) fn set_owner_filter(
    shell: &mut Shell,
    id: DatabaseId,
    owner: Option<String>,
    cx: &mut Context<Shell>,
) {
    if let Some(tab) = shell.schema.get_mut(id) {
        tab.owner_filter = owner;
        tab.owner_open = false;
    }
    refilter(shell, id, cx);
}

/// Profiles row `at` of `id`. Refused with [`BUSY`] while a profile runs.
pub(super) fn start_profile(shell: &mut Shell, id: DatabaseId, at: usize, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Some(session) = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
    else {
        return;
    };
    let Some(tab) = shell.schema.get(id) else {
        return;
    };
    let Some(row) = tab.rows.rows.get(at).cloned() else {
        return;
    };
    let options = RunOptions::for_profile(&defaults);
    let runner = tab.runner.clone();
    let started = runner.update(cx, |r, cx| r.start(cx, || profile(session, &row, options)));
    let Some(tab) = shell.schema.get_mut(id) else {
        return;
    };
    if started.is_err() {
        tab.notice = Some(BUSY);
    } else {
        tab.notice = None;
        tab.profiling = Some(at);
        tab.profiles.remove(&at);
        tab.details = None;
    }
    cx.notify();
}

/// Asks the running profile of `id` to stop. It shows as stopping until the
/// engine returns.
pub(super) fn stop_profile(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if let Some(tab) = shell.schema.get(id) {
        let runner = tab.runner.clone();
        runner.update(cx, |r, cx| r.stop(cx));
    }
}

/// A profile ended: keep what it found, or why it did not finish.
fn profile_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.schema.get_mut(id) else {
        return;
    };
    let (state, result) = tab
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    // Rows rebuilt meanwhile: the result describes a row that is gone.
    let Some(at) = tab.profiling.take() else {
        return;
    };
    let outcome = match (state, result) {
        (RunState::Finished { .. }, Some(profile)) => Ok(profile),
        (RunState::Failed(err), _) => Err(err),
        (RunState::TimedOut { limit }, _) => Err(SessionError::TimedOut { limit }),
        (RunState::Cancelled, _) => Err(SessionError::Cancelled),
        _ => return,
    };
    if outcome.is_ok() && tab.visible.contains(&at) {
        tab.details = Some(at);
    }
    tab.profiles.insert(at, outcome);
    tab.notice = None;
    cx.notify();
}

/// Loads the first statement of row `at`'s profile, with its parameters, into
/// the Query tab of `id`, and shows it, running nothing (issue #231,
/// ADR-0020). The statement and its values come from the core's
/// [`profile_statements`]. A row that is gone (the rows were rebuilt) does
/// nothing.
pub(super) fn open_profile_in_query(
    shell: &mut Shell,
    id: DatabaseId,
    at: usize,
    rendered_rows: &Rc<Rows>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let Some(tab) = shell.schema.get(id) else {
        return;
    };
    if !Rc::ptr_eq(&tab.rows, rendered_rows) || !tab.profiles.contains_key(&at) {
        return;
    }
    if let Some((statement, params)) = tab
        .rows
        .rows
        .get(at)
        .and_then(|row| profile_statements(row).into_iter().next())
    {
        shell.open_in_query_focused(id, statement, params, window, cx);
    }
}
