//! The Overview's state for each open database, and how its catalog loads.
//!
//! Loading has two parts, both off the UI thread:
//!
//! 1. The cold read: [`Catalog::cold`] and [`size_on_disk`], on a background
//!    task. They read the store's metadata and file sizes without opening it
//!    (ADR-0037), so the totals of a Parquet store show at once.
//! 2. The load through the session: [`Catalog::load`] on a [`QueryRunner`],
//!    so it shows as running and Stop cancels it. Counts are full scans; the
//!    timeout is always on (ADR-0048). Then the findings scan,
//!    [`scan_findings`], on a second runner, and the schema's patterns,
//!    [`load_observed_patterns`], for the schema graph (issue #19), on a third.
//!
//! The result goes into the workspace as a [`CatalogState`], where other tabs
//! read it. The Overview keeps only what is its own: the runners, the size and
//! the findings.

use std::collections::HashMap;
use std::time::SystemTime;

use gpui::{AppContext as _, Context, Entity, Subscription, px};
use relatitor_core::catalog::{
    Catalog, CatalogState, FINDINGS_BUDGET, Finding, FindingsReport, SchemaPattern,
    load_observed_patterns, scan_findings, size_on_disk,
};
use relatitor_core::engine::RelateEngine;
use relatitor_core::session::{RunOptions, Session, SessionError};
use relatitor_core::shell::{DatabaseId, OpenDatabase};

use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::ui::virtual_list::VirtualListState;

/// The height of one label or relationship type row.
pub const ROW_HEIGHT: f32 = 26.;

/// The Overview of every open database, by id.
#[derive(Default)]
pub struct OverviewTabs {
    by_database: HashMap<DatabaseId, OverviewTab>,
}

impl OverviewTabs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&OverviewTab> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut OverviewTab> {
        self.by_database.get_mut(&id)
    }

    /// Only share metadata read for this snapshot. Ask never starts a load.
    pub fn cached_schema<'a>(
        &'a self,
        db: &'a OpenDatabase,
    ) -> Option<(&'a Catalog, &'a [SchemaPattern])> {
        let tab = self.get(db.id())?;
        let CatalogState::Loaded(catalog) = db.catalog() else {
            return None;
        };
        let patterns = tab.patterns.as_deref()?;
        (tab.loaded_for == Some(db.session()?.snapshot_time())).then_some((catalog, patterns))
    }

    fn insert(&mut self, id: DatabaseId, tab: OverviewTab) {
        self.by_database.insert(id, tab);
    }

    /// Forgets the Overview of `id`. Dropping its runners cancels a load that
    /// is still running.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
    }
}

/// One database's Overview.
pub struct OverviewTab {
    /// Loads the catalog through the session.
    pub(super) runner: Entity<QueryRunner<Catalog>>,
    /// Checks the data and catalog once the catalog is in.
    pub(super) checks: Entity<QueryRunner<FindingsReport>>,
    /// Reads the schema's patterns once the catalog is in, for the schema
    /// graph.
    pub(super) schema: Entity<QueryRunner<Vec<SchemaPattern>>>,
    /// Preferred height in logical pixels, kept until this database closes.
    pub(super) graph_height: f32,
    /// The schema's patterns, once read.
    pub(super) patterns: Option<Vec<SchemaPattern>>,
    /// What the schema graph in the workspace was last built from
    /// (`schema_graph::fingerprint`), so it is built again only when that
    /// changes. A new Overview starts with none and builds it again.
    pub(super) schema_built_for: Option<u64>,
    /// The label colours the schema graph was last drawn with
    /// (`schema_graph::colour_print`); a change restyles it in place.
    pub(super) schema_coloured_for: Option<u64>,
    /// Bytes on disk, from the cold read.
    pub(super) size: Option<u64>,
    pub(super) findings: Vec<Finding>,
    /// Page of the grouped, non-dismissed findings (#571).
    pub(super) findings_page: usize,
    /// Whether the findings scan has run to the end.
    pub(super) checked: bool,
    pub(super) skipped: Vec<String>,
    pub(super) show_skipped: bool,
    /// The session's snapshot time ([`Session::snapshot_time`]) when the load
    /// started. A safe-mode reopen loads the store again, and a switch between
    /// a snapshot and live opens a new session: either gives a new time, so
    /// the Overview loads again.
    loaded_for: Option<SystemTime>,
    pub(super) labels: VirtualListState,
    pub(super) types: VirtualListState,
    _subscriptions: Vec<Subscription>,
}

impl OverviewTab {
    /// Whether the catalog load, the findings scan or the schema's patterns
    /// are running.
    pub fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
            || self.checks.read(cx).is_busy()
            || self.schema.read(cx).is_busy()
    }

    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }
}

/// Makes the Overview of database `id` if it has none, or a new one if the
/// database's session changed since it loaded, and starts loading it.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    let now = db.session().map(Session::snapshot_time);
    if shell
        .overview
        .get(id)
        .is_some_and(|tab| tab.loaded_for == now)
    {
        return;
    }
    start(shell, id, cx);
}

/// Starts the Overview of `id` again: the cold read, then the load.
pub(super) fn start(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    let Some(session) = db.session() else {
        return;
    };
    let loaded_for = Some(session.snapshot_time());
    let location = session.store().location.clone();
    // A background read: the default timeout, never the Query tab's, and the
    // session's own safe mode, which the Query tab's pill can change. Loading
    // with the session's own setting never reopens the store, which would
    // refresh a snapshot (ADR-0048).
    let options = RunOptions::background();

    let runner = cx.new(|_| QueryRunner::<Catalog>::new());
    let checks = cx.new(|_| QueryRunner::<FindingsReport>::new());
    let schema = cx.new(|_| QueryRunner::<Vec<SchemaPattern>>::new());
    let subscriptions = vec![
        cx.observe(&runner, |_, _, cx| cx.notify()),
        cx.observe(&checks, |_, _, cx| cx.notify()),
        cx.observe(&schema, |_, _, cx| cx.notify()),
        cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                catalog_done(shell, id, cx);
            }
        }),
        cx.subscribe(&checks, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                checks_done(shell, id, cx);
            }
        }),
        cx.subscribe(&schema, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                schema_done(shell, id, cx);
            }
        }),
    ];
    // A new Overview replaces the old one, whose drop cancels its load.
    shell.overview.insert(
        id,
        OverviewTab {
            graph_height: shell
                .overview
                .get(id)
                .map_or(super::resize::DEFAULT_HEIGHT, |tab| tab.graph_height),
            runner: runner.clone(),
            checks,
            schema,
            patterns: None,
            schema_built_for: None,
            schema_coloured_for: None,
            size: None,
            findings: Vec::new(),
            findings_page: 0,
            checked: false,
            skipped: Vec::new(),
            show_skipped: false,
            loaded_for,
            labels: VirtualListState::fixed(0, px(ROW_HEIGHT)),
            types: VirtualListState::fixed(0, px(ROW_HEIGHT)),
            _subscriptions: subscriptions,
        },
    );
    if let Some(db) = shell.route.workspace_mut().get_mut(id) {
        db.set_catalog(CatalogState::NotRead);
    }

    // The cold read, off the UI thread. It never opens the store.
    let reading = cx.background_spawn(async move {
        let cold = Catalog::cold(&RelateEngine, &location).ok();
        (cold, size_on_disk(&location))
    });
    let started = runner.clone();
    cx.spawn(async move |this, cx| {
        let (cold, size) = reading.await;
        this.update(cx, |shell, cx| {
            // A newer Overview may have replaced this one meanwhile.
            let Some(tab) = shell.overview.get_mut(id).filter(|t| t.runner == started) else {
                return;
            };
            tab.size = size;
            if let (Some(cold), Some(db)) = (cold, shell.route.workspace_mut().get_mut(id)) {
                let state = match db.catalog().clone() {
                    CatalogState::NotRead | CatalogState::Cold(_) => {
                        CatalogState::Cold(Box::new(cold))
                    }
                    CatalogState::Failed { cold: None, error } => CatalogState::Failed {
                        cold: Some(Box::new(cold)),
                        error,
                    },
                    // The load got there first.
                    other => other,
                };
                db.set_catalog(state);
            }
            cx.notify();
        })
        .ok();
    })
    .detach();

    // The load through the session.
    let Some(session) = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
    else {
        return;
    };
    let refused = runner.update(cx, |runner, cx| {
        runner.start(cx, || Catalog::load(session, options))
    });
    if refused.is_err() {
        log::warn!("overview: a new runner refused to start");
    }
    cx.notify();
}

/// The catalog load ended: keep the catalog and compute the findings, or keep
/// the cold catalog and the reason.
fn catalog_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.overview.get(id) else {
        return;
    };
    let (state, result) = tab.runner.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    let Some(db) = shell.route.workspace_mut().get_mut(id) else {
        return;
    };
    let cold = match db.catalog() {
        CatalogState::Cold(cold) => Some(cold.clone()),
        CatalogState::Failed { cold, .. } => cold.clone(),
        _ => None,
    };
    let error = match state {
        RunState::Finished { .. } => {
            let Some(catalog) = result else {
                return;
            };
            let (labels, types) = (catalog.labels.len(), catalog.relationship_types.len());
            db.set_catalog(CatalogState::Loaded(Box::new(catalog)));
            if let Some(tab) = shell.overview.get_mut(id) {
                tab.labels.set_count(labels);
                tab.types.set_count(types);
            }
            start_schema(shell, id, cx);
            start_checks(shell, id, cx);
            cx.notify();
            return;
        }
        RunState::Failed(err) => err,
        RunState::TimedOut { limit } => SessionError::TimedOut { limit },
        RunState::Cancelled => SessionError::Cancelled,
        RunState::Idle | RunState::Running { .. } | RunState::Stopping { .. } => return,
    };
    db.set_catalog(CatalogState::Failed { cold, error });
    cx.notify();
}

/// Starts reading the schema's patterns, for the schema graph.
fn start_schema(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    let Some(session) = db.session() else {
        return;
    };
    let Some(tab) = shell.overview.get(id) else {
        return;
    };
    let options = RunOptions::background();
    let refused = tab.schema.update(cx, |runner, cx| {
        runner.start(cx, || load_observed_patterns(session, options))
    });
    if refused.is_err() {
        log::warn!("overview: the schema's patterns were already being read");
    }
}

/// The schema's patterns are in: keep them. A read that failed or was
/// stopped leaves none; the schema graph's slot says why.
fn schema_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.overview.get_mut(id) else {
        return;
    };
    let patterns = tab.schema.update(cx, |runner, _| runner.take_result());
    if patterns.is_some() {
        tab.patterns = patterns;
        cx.notify();
    }
}

/// Starts the findings scan on the loaded catalog.
fn start_checks(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    let (Some(session), Some(catalog)) = (db.session(), db.catalog().catalog()) else {
        return;
    };
    let Some(tab) = shell.overview.get(id) else {
        return;
    };
    let options = RunOptions::background();
    let refused = tab.checks.update(cx, |runner, cx| {
        runner.start(cx, || {
            scan_findings(session, catalog, options, FINDINGS_BUDGET)
        })
    });
    if refused.is_err() {
        log::warn!("overview: the findings scan was already running");
    }
}

/// Keep the partial report even when the overall deadline expired.
fn checks_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.overview.get_mut(id) else {
        return;
    };
    let (state, result) = tab.checks.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    if let Some(report) = result {
        tab.findings = report.findings;
        tab.skipped = report.skipped;
    } else {
        tab.skipped.push(match state {
            RunState::Cancelled => "Checks stopped".into(),
            _ => "Checks could not finish".into(),
        });
    }
    tab.checked = true;
    cx.notify();
}
