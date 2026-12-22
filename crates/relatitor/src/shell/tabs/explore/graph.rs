//! The Explore tab's Graph lens (issue #337, ADR-0020, story L1): a bounded
//! sample of the filter's nodes and the relationships among them, drawn on
//! the database's one graph surface (ADR-0047), which Rust owns (ADR-0009).
//!
//! The core reads the sample ([`sample_graph`]: at most [`GRAPH_SAMPLE`]
//! nodes, the relationships among them, and the count) in one job with the
//! session's safe mode and the default guardrails' timeout. The lens builds
//! the model with the database's label colours (ADR-0017) and puts it in the
//! workspace as the Explore tab's graph; the surface reloads from it. When
//! fewer nodes are drawn than match, a line under the graph says so in words,
//! "1,000 of 3,965", never as protection (ADR-0048).
//!
//! Selection is the database's one selection: a click on the page goes
//! through `record_page_selection`, and each frame the lens brings the graph
//! in step with what is selected (`mirror_all`), so a row picked in the
//! Table lens or the inspector shows here.
//!
//! A search hit of the palette opens here (issue #420,
//! [`Shell::show_node_on_graph_lens`]): the filter's label becomes the hit's
//! label, the hit's node is kept in the sample while that label is chosen
//! (the core reads it by its id when the sample does not hold it), and the
//! node is selected, so the inspector shows it. The cap line then says the
//! node was added. Once the sample holds the node, the lens asks the surface
//! to centre it at a readable zoom in the place of the sample's fit
//! (`ToPage::Focus`, issue #436).

use std::time::SystemTime;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::explore::filter::{Filter, FilterError};
use relatitor_core::explore::graph::{
    GRAPH_REL_LIMIT, GraphSample, LensQuery, graph_query, graph_query_with, include_words,
    sample_graph,
};
use relatitor_core::graph::result_view::{graph_of, mirror_all};
use relatitor_core::graph::style::Colouring;
use relatitor_core::inspect::parse_element_id;
use relatitor_core::result::{self, group_thousands};
use relatitor_core::session::RunOptions;
use relatitor_core::settings::{LabelColours, Lens};
use relatitor_core::shell::{DatabaseId, DatabaseTab, PreferencesState, Selected};

use super::super::query::views::graph::{
    FitGraph, ToggleSelectMode, ZOOM_STEP, ZoomIn, ZoomOut, graph_tools, restyle_in_place,
};
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::empty_state::EmptyState;
use crate::ui::progress::InlineProgress;

/// What the Graph lens keeps between frames, for one open database.
pub struct GraphLens {
    runner: Entity<QueryRunner<GraphSample>>,
    /// The query last started and the snapshot it ran on (the re-run rule).
    ran_for: Option<(LensQuery, SystemTime)>,
    /// The elements of the last sample, to restyle when the colours change.
    elements: Option<result::Graph>,
    /// The label colours the model was built with.
    coloured_for: Option<LabelColours>,
    /// What the last sample drew, and how many nodes match in all.
    counts: Option<Counts>,
    /// A node that must be in the sample while the filter's label is this
    /// label: a search hit's label and engine id (issue #420).
    include: Option<(String, i64)>,
    /// The last sample added the node to include: it was not in the sample.
    added: bool,
    /// A search hit's node (its element id) waiting for the sample that holds
    /// it, to be brought into view then (issue #436).
    focus: Option<String>,
    /// A node the sample holds that the surface is to centre, not sent yet
    /// because the surface did not hold the Explore graph; sent once it does.
    focus_unsent: Option<String>,
    /// The node the lens last asked the surface to bring into view, and how
    /// many times it has asked, sent or not (for tests).
    focus_requested: Option<(String, usize)>,
    _subscriptions: Vec<Subscription>,
}

/// What a sample drew. `nodes` counts the filter's sample, not a node added
/// to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub nodes: usize,
    pub relationships: usize,
    pub total: Option<u64>,
}

impl GraphLens {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let runner = cx.new(|_| QueryRunner::<GraphSample>::new());
        let subscriptions = vec![
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    done(shell, id, cx);
                }
            }),
        ];
        Self {
            runner,
            ran_for: None,
            elements: None,
            coloured_for: None,
            counts: None,
            include: None,
            added: false,
            focus: None,
            focus_unsent: None,
            focus_requested: None,
            _subscriptions: subscriptions,
        }
    }

    /// The query the lens reads for `filter`: its sample, with the node to
    /// include while the filter's label is the one it was chosen under.
    pub(crate) fn query_for(&self, filter: &Filter) -> Result<LensQuery, FilterError> {
        let include = self
            .include
            .as_ref()
            .filter(|(label, _)| *label == filter.label)
            .map(|(_, id)| *id);
        graph_query_with(filter, include)
    }

    /// The query the lens last started.
    pub(super) fn ran_for(&self) -> Option<&LensQuery> {
        self.ran_for.as_ref().map(|(query, _)| query)
    }

    pub(super) fn match_count(&self, snapshot: SystemTime, cx: &gpui::App) -> Option<u64> {
        super::ready_snapshot(
            self.ran_for.as_ref()?.1,
            snapshot,
            self.runner.read(cx).state(),
        )
        .then(|| self.counts()?.total)
        .flatten()
    }

    /// Whether a read is running.
    pub(super) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    /// The runner that reads the sample.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn runner(&self) -> &Entity<QueryRunner<GraphSample>> {
        &self.runner
    }

    /// What the last sample drew.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn counts(&self) -> Option<Counts> {
        self.counts
    }

    /// Drops the node to include unless it was chosen under `label`: called
    /// whenever the filter's label changes, whichever lens shows (issue
    /// #437).
    pub(super) fn forget_include_unless(&mut self, label: &str) {
        if self.include.as_ref().is_some_and(|(l, _)| l != label) {
            self.include = None;
        }
    }
}

/// After the frame, while the Graph lens of `id` shows: reads the sample
/// again when the filter or the snapshot changed, restyles when the colours
/// changed, and brings the graph in step with the selection.
pub(super) fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some((Some(filter), snapshot)) = super::lens_input(shell, id, Lens::Graph) else {
        return;
    };
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    // Another label chosen drops the node to include: the person's own
    // label choice is never overridden.
    if tab
        .graph
        .include
        .as_ref()
        .is_some_and(|(label, _)| *label != filter.label)
    {
        tab.graph.include = None;
        // So is a hit's node still waiting to be brought into view.
        tab.graph.focus = None;
        tab.graph.focus_unsent = None;
    }
    let Ok(query) = tab.graph.query_for(&filter) else {
        return;
    };
    let key = (query, snapshot);
    let lens = &tab.graph;
    if lens.ran_for.as_ref() != Some(&key) {
        let runner = lens.runner.clone();
        if runner.read(cx).is_busy() {
            // A read for an older filter: stop it; the next frame starts
            // this one once it has stopped.
            runner.update(cx, |r, cx| r.stop(cx));
            return;
        }
        let defaults = shell.default_guardrails();
        let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let options = RunOptions::for_profile(&defaults);
        let query = key.0.clone();
        let started = runner.update(cx, |r, cx| {
            r.start(cx, || sample_graph(session, query, options))
        });
        if started.is_ok()
            && let Some(tab) = shell.explore.get_mut(id)
        {
            tab.graph.ran_for = Some(key);
        }
        cx.notify();
        return;
    }
    restyle(shell, id, cx);
    sync_selection(shell, id, cx);
    // The sample already matches (the same hit chosen again): a hit waiting is
    // brought into view now, unless a read for it is still running.
    if !lens_busy(shell, id, cx) {
        ask_focus(shell, id);
    }
    send_focus(shell, id, cx);
}

fn lens_busy(shell: &Shell, id: DatabaseId, cx: &gpui::App) -> bool {
    shell
        .explore
        .get(id)
        .is_some_and(|tab| tab.graph.is_busy(cx))
}

/// When the Explore graph of `id` holds the search hit's node waiting to be
/// brought into view (issue #436), asks for it: the request is recorded, and
/// sent by [`send_focus`].
fn ask_focus(shell: &mut Shell, id: DatabaseId) {
    let holds = |node: &str| {
        shell
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Explore))
            .is_some_and(|model| model.node(node).is_some())
    };
    let Some(node) = shell
        .explore
        .get(id)
        .and_then(|tab| tab.graph.focus.clone())
        .filter(|node| holds(node))
    else {
        return;
    };
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let lens = &mut tab.graph;
    lens.focus = None;
    let asked = match lens.focus_requested.take() {
        Some((_, times)) => times + 1,
        None => 1,
    };
    lens.focus_requested = Some((node.clone(), asked));
    lens.focus_unsent = Some(node);
}

/// Sends the focus asked for to the surface of `id` once it holds the
/// Explore graph. The page centres the node where it would have fitted the
/// sample just sent, so the hit wins over that fit (issue #315) and over a
/// viewport the tab kept (issue #165), once; the page then reports the
/// focused viewport, and the tab keeps that.
fn send_focus(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(node) = shell
        .explore
        .get(id)
        .and_then(|tab| tab.graph.focus_unsent.clone())
    else {
        return;
    };
    if shell.focus_graph_node(id, DatabaseTab::Explore, &node, cx)
        && let Some(tab) = shell.explore.get_mut(id)
    {
        tab.graph.focus_unsent = None;
    }
}

/// A sample ended: its model becomes the Explore tab's graph, or the lens
/// keeps why it did not finish.
fn done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(runner) = shell.explore.get(id).map(|tab| tab.graph.runner().clone()) else {
        return;
    };
    let (state, sample) = runner.update(cx, |r, _| (r.state().clone(), r.take_result()));
    let (RunState::Finished { .. }, Some(sample)) = (state, sample) else {
        cx.notify();
        return;
    };
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let prefs = match db.preferences() {
        PreferencesState::Loaded(prefs) => Some(prefs.as_ref().clone()),
        _ => None,
    };
    let elements = result::Graph::from_values(
        sample
            .nodes
            .rows
            .iter()
            .chain(&sample.relationships.rows)
            .flatten(),
    );
    let colouring = Colouring::Auto.resolve(db.is_composed());
    let model = graph_of(&elements, prefs.as_ref(), colouring).model;
    if let Some(tab) = shell.explore.get_mut(id) {
        tab.graph.counts = Some(Counts {
            nodes: sample.sampled(),
            relationships: elements.relationships.len(),
            total: sample.total,
        });
        tab.graph.added = sample.added;
        tab.graph.coloured_for = prefs.map(|p| p.label_colours);
        tab.graph.elements = Some(elements);
        // A focus not sent was for the sample this one replaces.
        tab.graph.focus_unsent = None;
    }
    shell.set_graph(id, DatabaseTab::Explore, model, cx);
    sync_selection(shell, id, cx);
    // The hit's node arrived: bring it into view (issue #436).
    ask_focus(shell, id);
    send_focus(shell, id, cx);
}

/// Gives the drawn sample the database's label colours when they changed
/// since it was built, in place, so the layout stays.
fn restyle(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let PreferencesState::Loaded(prefs) = db.preferences() else {
        return;
    };
    let Some(lens) = shell.explore.get(id).map(|tab| &tab.graph) else {
        return;
    };
    if lens.coloured_for.as_ref() == Some(&prefs.label_colours) {
        return;
    }
    let Some(elements) = lens.elements.as_ref() else {
        return;
    };
    let colouring = Colouring::Auto.resolve(db.is_composed());
    let styled = graph_of(elements, Some(prefs), colouring).model;
    let colours = prefs.label_colours.clone();
    if let Some(tab) = shell.explore.get_mut(id) {
        tab.graph.coloured_for = Some(colours);
    }
    restyle_in_place(shell, id, DatabaseTab::Explore, &styled, cx);
    cx.notify();
}

/// Brings database `id`'s Explore graph, and the page when it shows it, in
/// step with what is selected.
pub(super) fn sync_selection(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let surface = (shell.surfaces.tab_of(id) == Some(DatabaseTab::Explore))
        .then(|| shell.surfaces.get(id).cloned())
        .flatten();
    let Some(db) = shell.route.workspace_mut().get_mut(id) else {
        return;
    };
    let selected = db.selected_elements().clone();
    let Some(model) = db.graph_mut(DatabaseTab::Explore) else {
        return;
    };
    let Some(selection) = mirror_all(&selected, model) else {
        return;
    };
    model.select(selection.clone());
    if let Some(surface) = surface {
        surface.update(cx, |surface, _| surface.select(selection));
    }
}

/// The line under the graph when the sample was cut, or a chosen node was
/// `added` to it: how many nodes are drawn of how many match, the node
/// added, and the relationships when they were cut too.
pub fn cap_line(counts: &Counts, added: bool) -> Option<String> {
    let nodes = include_words(counts.nodes, counts.total, added);
    let rels_cut = counts.relationships >= GRAPH_REL_LIMIT;
    if nodes.is_none() && !rels_cut {
        return None;
    }
    let mut line = match nodes {
        Some(words) => format!("Showing {words}"),
        None => format!("Showing all {} nodes", group_thousands(counts.nodes)),
    };
    if rels_cut {
        line.push_str(&format!(
            " and the first {} relationships among them",
            group_thousands(GRAPH_REL_LIMIT)
        ));
    }
    line.push_str(". Narrow the filter, or page through every node in the Table lens.");
    Some(line)
}

/// `1 node`, `2,048 nodes`.
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", group_thousands(n), if n == 1 { one } else { many })
}

/// What the lens shows when the surface does not.
fn empty(shell: &Shell, id: DatabaseId, cx: &gpui::App) -> AnyElement {
    let lens = shell.explore.get(id).map(|tab| &tab.graph);
    let state = lens.map(|l| l.runner.read(cx).state().clone());
    if lens.is_some_and(|l| l.is_busy(cx)) || lens.is_some_and(|l| l.ran_for.is_none()) {
        return super::super::placeholder_element(
            div()
                .debug_selector(|| "explore-graph-reading".into())
                .child(InlineProgress::new(
                    "explore-graph-progress",
                    "Reading a sample of the nodes…",
                ))
                .into_any_element(),
        );
    }
    if let Some(reason) = state.as_ref().and_then(super::read_failure) {
        return super::lens_empty(
            "explore-graph-failed",
            EmptyState::new(Icon::Warning, "The sample could not be read").message(reason),
        );
    }
    let added = lens.is_some_and(|l| l.added);
    match lens.and_then(|l| l.counts) {
        Some(c) if c.nodes > 0 || added => super::lens_empty(
            "explore-graph-no-surface",
            EmptyState::new(Icon::Graph, "The graph cannot be drawn here").message(format!(
                "{} and {}. The graph surface is not available in this window; the Table \
                 lens shows the nodes.",
                count(c.nodes + usize::from(added), "node", "nodes"),
                count(c.relationships, "relationship", "relationships"),
            )),
        ),
        _ => super::lens_empty(
            "explore-graph-no-nodes",
            EmptyState::new(Icon::Graph, "No nodes match the filter")
                .message("Remove a condition, or choose another label."),
        ),
    }
}

pub(super) fn render(
    shell: &Shell,
    id: DatabaseId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    cx.defer_in(window, move |shell, _, cx| prepare(shell, id, cx));
    let Some(frame) = shell.explore_frame(id) else {
        return super::choose_a_label(Lens::Graph);
    };
    let Some(filter) = frame.filter() else {
        return super::choose_a_label(Lens::Graph);
    };
    if let Err(err) = graph_query(filter) {
        return super::filter_failed(&err);
    }
    let has_nodes = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.graph(DatabaseTab::Explore))
        .is_some_and(|m| !m.nodes().is_empty());
    let theme = cx.theme().clone();
    let cap = shell
        .explore
        .get(id)
        .and_then(|tab| tab.graph.counts.map(|c| (c, tab.graph.added)))
        .filter(|_| has_nodes)
        .and_then(|(c, added)| cap_line(&c, added));
    let graph = super::super::graph_or(shell, DatabaseTab::Explore, || empty(shell, id, cx));
    div()
        .id("explore-graph-lens")
        .debug_selector(|| "explore-graph-lens".into())
        .size_full()
        .flex()
        .flex_col()
        .min_h_0()
        .on_action(cx.listener(move |shell, _: &ZoomIn, _, cx| {
            shell.zoom_graph(id, DatabaseTab::Explore, ZOOM_STEP, cx)
        }))
        .on_action(cx.listener(move |shell, _: &ZoomOut, _, cx| {
            shell.zoom_graph(id, DatabaseTab::Explore, 1. / ZOOM_STEP, cx)
        }))
        .on_action(cx.listener(move |shell, _: &FitGraph, _, cx| {
            shell.fit_graph(id, DatabaseTab::Explore, cx)
        }))
        .on_action(cx.listener(move |shell, _: &ToggleSelectMode, _, cx| {
            let select = !shell.graph_select_mode(id, DatabaseTab::Explore, cx);
            shell.set_graph_select_mode(id, DatabaseTab::Explore, select, cx)
        }))
        .when(has_nodes, |this| {
            this.child(graph_tools(shell, id, DatabaseTab::Explore, cx))
        })
        .child(div().flex_1().min_h_0().child(graph))
        .when_some(cap, |this, line| {
            this.child(
                div()
                    .debug_selector(|| "explore-graph-cap".into())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(12.))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(theme.line)
                    .text_color(theme.muted)
                    .child(icon(Icon::Info).size(px(14.)))
                    .child(SMALL.apply(div()).min_w_0().child(line)),
            )
        })
        .into_any_element()
}

impl Shell {
    /// Shows node `node`, listed under `label`, on the Explore tab's Graph
    /// lens of database `id` (issue #420): shows the database and the tab,
    /// picks the Graph lens, sets the filter's label to `label` when it
    /// differs (which drops the other conditions, as the label pill does),
    /// keeps the node in the sample while that label is chosen, and selects
    /// it, so the inspector shows it and the lens marks it once the sample
    /// arrives.
    ///
    /// Provisional: whether a hit should change the filter's label is an
    /// open question for the owner (issue #324, item 41).
    pub(crate) fn show_node_on_graph_lens(
        &mut self,
        id: DatabaseId,
        node: &str,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        self.activate_database(id, cx);
        self.navigate(cx, |route| route.show_database());
        self.select_tab(DatabaseTab::Explore, cx);
        super::state::ensure(self, id, cx);
        // The Graph lens is always offered.
        self.select_lens(id, Lens::Graph, cx);
        self.set_explore_label(id, label, cx);
        if let Some(tab) = self.explore.get_mut(id) {
            tab.graph.include = parse_element_id(node).map(|n| (label.to_owned(), n));
            // Brought into view once the sample holds it (issue #436).
            tab.graph.focus = Some(node.to_owned());
        }
        self.select_result_element(id, Some(Selected::Node(node.to_owned().into())), cx);
        cx.notify();
    }

    /// Whether the Graph lens's last sample of `id` added the node to
    /// include, because the sample did not hold it.
    pub(crate) fn explore_graph_added(&self, id: DatabaseId) -> bool {
        self.explore.get(id).is_some_and(|tab| tab.graph.added)
    }

    /// The node the Graph lens of `id` last asked the surface to bring into
    /// view after a search hit (issue #436), sent or not: none before any.
    pub(crate) fn explore_graph_focus_requested(&self, id: DatabaseId) -> Option<&str> {
        self.explore_graph_focus_requests(id).map(|(node, _)| node)
    }

    /// That node, and how many times the lens has asked to bring a hit into
    /// view.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn explore_graph_focus_requests(&self, id: DatabaseId) -> Option<(&str, usize)> {
        self.explore
            .get(id)
            .and_then(|tab| tab.graph.focus_requested.as_ref())
            .map(|(node, times)| (node.as_str(), *times))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relatitor_core::explore::graph::GRAPH_SAMPLE;

    #[test]
    fn the_cap_line_says_what_was_cut_in_words() {
        let cut = Counts {
            nodes: GRAPH_SAMPLE,
            relationships: 1_200,
            total: Some(3_965),
        };
        assert_eq!(
            cap_line(&cut, false).as_deref(),
            Some(
                "Showing 1,000 of 3,965 nodes. Narrow the filter, or page through every \
                 node in the Table lens."
            )
        );
        let whole = Counts {
            nodes: 12,
            relationships: 14,
            total: Some(12),
        };
        assert_eq!(cap_line(&whole, false), None);
        let rels = Counts {
            nodes: 12,
            relationships: GRAPH_REL_LIMIT,
            total: Some(12),
        };
        assert!(
            cap_line(&rels, false)
                .unwrap()
                .starts_with("Showing all 12 nodes and the first 5,000 relationships")
        );
        // Never framed as protection (ADR-0048).
        let line = cap_line(&cut, false).unwrap().to_lowercase();
        for word in ["protect", "safe", "limit"] {
            assert!(!line.contains(word), "{word}");
        }
    }

    #[test]
    fn the_cap_line_says_a_chosen_node_was_added() {
        let cut = Counts {
            nodes: GRAPH_SAMPLE,
            relationships: 1_200,
            total: Some(2_000),
        };
        assert_eq!(
            cap_line(&cut, true).as_deref(),
            Some(
                "Showing 1,000 of 2,000 nodes and the node you chose. Narrow the filter, or \
                 page through every node in the Table lens."
            )
        );
        // Nothing cut, yet a node added (it did not match the conditions).
        let whole = Counts {
            nodes: 12,
            relationships: 14,
            total: Some(12),
        };
        assert!(
            cap_line(&whole, true)
                .unwrap()
                .starts_with("Showing all 12 nodes and the node you chose.")
        );
    }
}
