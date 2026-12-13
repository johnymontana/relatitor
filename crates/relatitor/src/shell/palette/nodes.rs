//! The palette's Nodes group (issue #53): the text typed into the title-bar
//! search field also searches the nodes of the database showing.
//!
//! The search is the core's (`relatitor_core::search`): through the store's
//! fulltext indexes when it has any, else a bounded `CONTAINS` scan of
//! name-like properties, which the group marks as slower. This module builds
//! no Cypher.
//!
//! Typing never waits on the search. Each change of the text only re-ranks
//! the palette's own entries and (re)arms a timer of [`SEARCH_DEBOUNCE`]; the
//! search starts when the timer fires. One runner holds the search: while a
//! search runs, a newer text stops it and waits as `pending`, keeping only
//! the newest, and starts when the running one is done. So no more than one
//! search is ever running or queued on the session. Closing the palette
//! drops the timer and the runner, which cancels a running search.
//!
//! Choosing a hit selects the node through the database's selection
//! ([`Shell::open_search_hit`]), so the inspector shows it and the Query graph
//! marks it when it holds the node. A row under each label pins the search as
//! the text filter of the Explore tab, through the core's frame.

use std::time::Duration;

use gpui::{AppContext as _, Context, Entity, Subscription, Task};
use relatitor_core::explore::filter::TextMatch;
use relatitor_core::graph::{LABEL_SLOTS, style};
use relatitor_core::search::{
    self, FALLBACK_HITS, HITS_PER_INDEX, SEARCH_MIN_CHARS, SearchOutcome, SearchPlan,
};
use relatitor_core::session::RunOptions;
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, PreferencesState, Selected};

use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;

/// How long the text must stay unchanged before a search starts.
/// Provisional.
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);

/// What the group says while a search runs.
pub const SEARCHING: &str = "Searching…";

/// What the group says when the store has no fulltext index.
pub const FALLBACK_NOTICE: &str = "No fulltext index: searching name-like properties, slower";

/// What the group says when there is nothing to search.
pub const NOTHING_NOTICE: &str = "No fulltext index, and no name-like property to search";

/// What the group says while the catalog it plans from is read.
pub const CATALOG_NOTICE: &str = "Reading the catalog…";

/// What the group says when a search finds nothing.
pub const NO_HITS: &str = "No nodes match";

/// One row of the Nodes group.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeRow {
    /// The group's heading; `searching` while a search runs.
    Heading { searching: bool },
    /// A line of words with an icon: the fallback, nothing to search, no
    /// hits, a failure.
    Notice { warning: bool, text: String },
    /// A label's header: its chip, in the label's colour slot (ADR-0017).
    Label { label: String, slot: u32 },
    /// Hit `hit` of the outcome shown.
    Hit { hit: usize },
    /// Pins the search as the Explore tab's text filter on `label`.
    Pin {
        label: String,
        filter: TextMatch,
        words: String,
    },
    /// The hits stop at a cap: there may be more.
    Capped(String),
}

impl NodeRow {
    /// Whether the row can be picked.
    pub fn pickable(&self) -> bool {
        matches!(self, Self::Hit { .. } | Self::Pin { .. })
    }
}

/// The search behind the Nodes group, kept by the palette.
#[derive(Default)]
pub struct NodeSearch {
    /// The runner, made at the first search.
    runner: Option<Entity<QueryRunner<SearchOutcome>>>,
    _subscriptions: Vec<Subscription>,
    /// The timer armed by the last change of the text.
    debounce: Option<Task<()>>,
    /// The newest text, waiting for the running search to end.
    pending: Option<String>,
    /// The database and text of the running search.
    running: Option<(DatabaseId, String)>,
    /// The database, text and outcome the group shows.
    shown: Option<(DatabaseId, String, SearchOutcome)>,
    /// The catalog was not loaded when the timer fired: it is being read.
    waiting_for_catalog: bool,
    /// The store has nothing to search.
    nothing: bool,
    /// Why the last search failed, when it did.
    failed: Option<String>,
    /// The rows, rebuilt after every change.
    rows: Vec<NodeRow>,
    /// How many searches have started since the palette opened.
    started: usize,
}

// The readers are for the tests.
#[cfg_attr(not(test), allow(dead_code))]
impl NodeSearch {
    /// How many searches have started since the palette opened.
    pub fn started(&self) -> usize {
        self.started
    }

    pub fn rows(&self) -> &[NodeRow] {
        &self.rows
    }

    /// The outcome shown, if a search has ended.
    pub fn outcome(&self) -> Option<&SearchOutcome> {
        self.shown.as_ref().map(|(_, _, outcome)| outcome)
    }

    /// The text of the outcome shown.
    pub fn shown_for(&self) -> Option<&str> {
        self.shown.as_ref().map(|(_, text, _)| text.as_str())
    }

    pub fn pending(&self) -> Option<&str> {
        self.pending.as_deref()
    }

    pub fn is_armed(&self) -> bool {
        self.debounce.is_some()
    }

    /// The runner, once a search has started.
    pub fn runner(&self) -> Option<&Entity<QueryRunner<SearchOutcome>>> {
        self.runner.as_ref()
    }

    /// The database the outcome shown is from.
    pub fn shown_db(&self) -> Option<DatabaseId> {
        self.shown.as_ref().map(|(db, _, _)| *db)
    }

    /// Whether a search runs, is armed or waits: nothing more will change by
    /// itself once this is false.
    pub fn is_settled(&self, cx: &gpui::App) -> bool {
        self.debounce.is_none()
            && self.pending.is_none()
            && self.running.is_none()
            && !self.waiting_for_catalog
            && self
                .runner
                .as_ref()
                .is_none_or(|runner| !runner.read(cx).is_busy())
    }

    /// Forgets everything: the timer, the runner (dropping it cancels a
    /// running search), the outcome.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The hit at `at` of the outcome shown.
    pub fn hit(&self, at: usize) -> Option<&search::NodeHit> {
        self.outcome().and_then(|outcome| outcome.hits.get(at))
    }
}

impl Shell {
    /// The text in the search field changed while the palette is open: (re)arms
    /// the timer. Nothing else happens on the way of the keys.
    pub(super) fn arm_node_search(&mut self, cx: &mut Context<Self>) {
        let nodes = &mut self.palette.nodes;
        nodes.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            this.update(cx, |shell, cx| shell.fire_node_search(cx)).ok();
        }));
    }

    /// The timer fired: searches for the text in the field, or waits for the
    /// running search to end.
    fn fire_node_search(&mut self, cx: &mut Context<Self>) {
        self.palette.nodes.debounce = None;
        if !self.palette.open {
            return;
        }
        let text = self.search.read(cx).text().trim().to_owned();
        let busy = self
            .palette
            .nodes
            .runner
            .as_ref()
            .is_some_and(|runner| runner.read(cx).is_busy());
        if text.chars().count() < SEARCH_MIN_CHARS {
            // Too short to search: no hits, and whatever runs is not wanted.
            self.stop_node_search(cx);
            let nodes = &mut self.palette.nodes;
            nodes.pending = None;
            nodes.shown = None;
            nodes.failed = None;
            nodes.nothing = false;
            nodes.waiting_for_catalog = false;
            self.refresh_node_rows(cx);
            return;
        }
        if busy {
            // Never a second search: stop this one and keep only the newest
            // text, started when it is done. A search still running for this
            // very text is left to finish.
            let still_running =
                self.palette.nodes.runner.as_ref().is_some_and(|runner| {
                    matches!(runner.read(cx).state(), RunState::Running { .. })
                });
            let same = self
                .palette
                .nodes
                .running
                .as_ref()
                .is_some_and(|(_, running)| *running == text);
            if same && still_running {
                self.palette.nodes.pending = None;
            } else {
                self.stop_node_search(cx);
                self.palette.nodes.pending = Some(text);
            }
            self.refresh_node_rows(cx);
            return;
        }
        self.start_node_search(text, cx);
    }

    /// Stops the running search, if one runs. Its Done comes later.
    pub(super) fn stop_node_search(&mut self, cx: &mut Context<Self>) {
        if let Some(runner) = self.palette.nodes.runner.clone() {
            runner.update(cx, |runner, cx| runner.stop(cx));
        }
    }

    /// Starts a search for `text` on the database showing. The runner is not
    /// busy.
    fn start_node_search(&mut self, text: String, cx: &mut Context<Self>) {
        let nodes = &mut self.palette.nodes;
        nodes.pending = None;
        nodes.failed = None;
        nodes.nothing = false;
        nodes.waiting_for_catalog = false;
        let Some(db) = self
            .route
            .workspace()
            .active()
            .filter(|db| db.state() == &OpenState::Open)
        else {
            self.palette.nodes.shown = None;
            self.refresh_node_rows(cx);
            return;
        };
        let id = db.id();
        if !db.catalog().is_loaded() && db.catalog().error().is_none() {
            // The plan needs the catalog: read it, and try again after the
            // next wait.
            self.palette.nodes.waiting_for_catalog = true;
            crate::shell::tabs::ensure_catalog(self, id, cx);
            self.palette.nodes.pending = Some(text);
            self.refresh_node_rows(cx);
            let nodes = &mut self.palette.nodes;
            nodes.debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SEARCH_DEBOUNCE).await;
                this.update(cx, |shell, cx| shell.retry_node_search(cx))
                    .ok();
            }));
            return;
        }
        let runner = self.node_runner(cx);
        let Some(db) = self.route.workspace().get(id) else {
            return;
        };
        let prefs = match db.preferences() {
            PreferencesState::Loaded(prefs) => Some(&**prefs),
            _ => None,
        };
        let plan = db
            .catalog()
            .catalog()
            .map_or(SearchPlan::Nothing, |catalog| search::plan(catalog, prefs));
        let captions = search::chosen_captions(prefs);
        let Some(session) = db.session() else {
            return;
        };
        if plan == SearchPlan::Nothing {
            let nodes = &mut self.palette.nodes;
            nodes.nothing = true;
            nodes.shown = Some((id, text, SearchOutcome::default()));
            self.refresh_node_rows(cx);
            return;
        }
        // A background read: the default timeout and the session's safe
        // mode, so the store is never opened again (ADR-0048).
        let options = RunOptions::background(session.safe_mode());
        let to_search = text.clone();
        let started = runner.update(cx, |runner, cx| {
            runner.start(cx, || {
                search::search_nodes(session, plan, to_search, captions, options)
            })
        });
        let nodes = &mut self.palette.nodes;
        match started {
            Ok(()) => {
                nodes.running = Some((id, text));
                nodes.started += 1;
            }
            Err(_) => nodes.pending = Some(text),
        }
        self.refresh_node_rows(cx);
    }

    /// The timer after a catalog read fired: searches for the newest text.
    fn retry_node_search(&mut self, cx: &mut Context<Self>) {
        self.palette.nodes.debounce = None;
        if !self.palette.open {
            return;
        }
        if let Some(text) = self.palette.nodes.pending.take() {
            self.palette.nodes.waiting_for_catalog = false;
            self.start_node_search(text, cx);
        }
    }

    /// The palette's runner, made the first time.
    fn node_runner(&mut self, cx: &mut Context<Self>) -> Entity<QueryRunner<SearchOutcome>> {
        if let Some(runner) = &self.palette.nodes.runner {
            return runner.clone();
        }
        let runner = cx.new(|_| QueryRunner::<SearchOutcome>::new());
        self.palette.nodes._subscriptions = vec![
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    shell.node_search_done(cx);
                }
            }),
        ];
        self.palette.nodes.runner = Some(runner.clone());
        runner
    }

    /// The running search ended: shows what it found, then starts the
    /// pending text, if any.
    fn node_search_done(&mut self, cx: &mut Context<Self>) {
        let Some(runner) = self.palette.nodes.runner.clone() else {
            return;
        };
        let (outcome, state) = runner.update(cx, |runner, _| {
            (runner.take_result(), runner.state().clone())
        });
        let running = self.palette.nodes.running.take();
        let nodes = &mut self.palette.nodes;
        match (outcome, running) {
            (Some(outcome), Some((id, text))) => {
                nodes.shown = Some((id, text, outcome));
                nodes.failed = None;
            }
            _ => match state {
                RunState::Failed(err) => nodes.failed = Some(format!("The search failed: {err}")),
                RunState::TimedOut { limit } => {
                    nodes.failed = Some(format!(
                        "The search stopped after its {} s timeout",
                        limit.as_secs()
                    ))
                }
                _ => {}
            },
        }
        if self.palette.open
            && let Some(text) = self.palette.nodes.pending.take()
            && self.palette.nodes.debounce.is_none()
        {
            self.start_node_search(text, cx);
        } else {
            self.refresh_node_rows(cx);
        }
    }

    /// Rebuilds the Nodes group's rows and keeps the selection on a row that
    /// can be picked.
    pub(super) fn refresh_node_rows(&mut self, cx: &mut Context<Self>) {
        let rows = self.node_rows(cx);
        self.palette.nodes.rows = rows;
        self.palette.rows_changed();
        cx.notify();
    }

    /// The rows of the Nodes group, from the search's state.
    fn node_rows(&self, cx: &gpui::App) -> Vec<NodeRow> {
        let nodes = &self.palette.nodes;
        let text = self.search.read(cx).text().trim().to_owned();
        let open = self
            .route
            .workspace()
            .active()
            .is_some_and(|db| db.state() == &OpenState::Open);
        if text.chars().count() < SEARCH_MIN_CHARS || !open {
            return Vec::new();
        }
        let searching = nodes.running.is_some()
            || nodes.pending.is_some()
            || nodes.debounce.is_some()
            || nodes
                .runner
                .as_ref()
                .is_some_and(|runner| runner.read(cx).is_busy());
        let mut rows = vec![NodeRow::Heading { searching }];
        if nodes.waiting_for_catalog {
            rows.push(NodeRow::Notice {
                warning: false,
                text: CATALOG_NOTICE.into(),
            });
            return rows;
        }
        if nodes.nothing {
            rows.push(NodeRow::Notice {
                warning: true,
                text: NOTHING_NOTICE.into(),
            });
            return rows;
        }
        if let Some(failed) = &nodes.failed {
            rows.push(NodeRow::Notice {
                warning: true,
                text: failed.clone(),
            });
        }
        let Some((id, shown_text, outcome)) = &nodes.shown else {
            return rows;
        };
        if outcome.fallback {
            rows.push(NodeRow::Notice {
                warning: true,
                text: FALLBACK_NOTICE.into(),
            });
        }
        if outcome.hits.is_empty() {
            if !searching {
                rows.push(NodeRow::Notice {
                    warning: false,
                    text: NO_HITS.into(),
                });
            }
            return rows;
        }
        let colours = self
            .route
            .workspace()
            .get(*id)
            .and_then(|db| db.label_colours());
        for (label, members) in search::group_by_label(&outcome.hits) {
            let slot = colours.map_or(LABEL_SLOTS, |colours| {
                style::label_slot(Some(colours), std::slice::from_ref(&label))
            });
            rows.push(NodeRow::Label {
                label: label.clone(),
                slot,
            });
            rows.extend(members.iter().map(|&hit| NodeRow::Hit { hit }));
            let first = &outcome.hits[members[0]];
            let filter = match &first.index {
                Some(index) => search::index_match(shown_text, index),
                None => search::contains_match(shown_text, &first.property),
            };
            rows.push(NodeRow::Pin {
                words: format!("Filter Explore by ‘{shown_text}’ on {label}"),
                label,
                filter,
            });
        }
        if outcome.capped {
            rows.push(NodeRow::Capped(if outcome.fallback {
                format!("First {FALLBACK_HITS} per label")
            } else {
                format!("First {HITS_PER_INDEX} per index")
            }));
        }
        rows
    }

    /// Opens a hit of the palette's search: shows database `id` and selects
    /// node `node`, so the inspector shows it and the Query graph marks it
    /// when it holds the node.
    ///
    /// The seam for the Explore tab's Graph lens (#337): opening the node
    /// there is not connected yet; today this only selects it.
    pub(crate) fn open_search_hit(
        &mut self,
        id: DatabaseId,
        node: &str,
        _label: &str,
        cx: &mut Context<Self>,
    ) {
        self.activate_database(id, cx);
        let node = node.to_owned();
        self.navigate(cx, move |route| {
            route.show_database();
            route.select(Some(Selected::Node(node)));
        });
    }

    /// Pins a search as the Explore tab's text filter on `label` of database
    /// `id`, through the core's frame, and shows the Explore tab.
    pub(super) fn pin_search_filter(
        &mut self,
        id: DatabaseId,
        label: &str,
        filter: TextMatch,
        cx: &mut Context<Self>,
    ) {
        let Some(db) = self.route.workspace_mut().get_mut(id) else {
            return;
        };
        let frame = &mut db.explore_mut().frame;
        frame.set_label(label);
        if let Some(shared) = frame.filter.as_mut() {
            shared.text = Some(filter);
        }
        self.activate_database(id, cx);
        self.navigate(cx, |route| route.show_database());
        self.select_tab(DatabaseTab::Explore, cx);
    }
}
