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

use std::time::SystemTime;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::explore::graph::{
    GRAPH_REL_LIMIT, GraphSample, LensQuery, cap_words, graph_query, sample_graph,
};
use relatitor_core::graph::result_view::{graph_of, mirror_all};
use relatitor_core::result::{self, group_thousands};
use relatitor_core::settings::{LabelColours, Lens};
use relatitor_core::shell::{DatabaseId, DatabaseTab, PreferencesState};

use super::super::query::views::graph::{
    FitGraph, ToggleSelectMode, ZOOM_STEP, ZoomIn, ZoomOut, graph_tools, restyle_in_place,
};
use super::state::profile_run_options;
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
    _subscriptions: Vec<Subscription>,
}

/// What a sample drew.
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
            _subscriptions: subscriptions,
        }
    }

    /// The query the lens last started.
    pub(super) fn ran_for(&self) -> Option<&LensQuery> {
        self.ran_for.as_ref().map(|(query, _)| query)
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
}

/// After the frame, while the Graph lens of `id` shows: reads the sample
/// again when the filter or the snapshot changed, restyles when the colours
/// changed, and brings the graph in step with the selection.
fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some((Some(filter), snapshot)) = super::lens_input(shell, id, Lens::Graph) else {
        return;
    };
    let Ok(query) = graph_query(&filter) else {
        return;
    };
    let key = (query, snapshot);
    let Some(lens) = shell.explore.get(id).map(|tab| &tab.graph) else {
        return;
    };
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
        let options = profile_run_options(session, &defaults);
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
}

/// A sample ended: its model becomes the Explore tab's graph, or the lens
/// keeps why it did not finish.
fn done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let (state, sample) = tab
        .graph
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let (RunState::Finished { .. }, Some(sample)) = (state, sample) else {
        cx.notify();
        return;
    };
    let mut elements = sample.nodes.graph();
    elements.relationships = sample.relationships.graph().relationships;
    tab.graph.counts = Some(Counts {
        nodes: sample.shown(),
        relationships: elements.relationships.len(),
        total: sample.total,
    });
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let prefs = match db.preferences() {
        PreferencesState::Loaded(prefs) => Some(prefs.as_ref().clone()),
        _ => None,
    };
    let model = graph_of(&elements, prefs.as_ref()).model;
    if let Some(tab) = shell.explore.get_mut(id) {
        tab.graph.coloured_for = prefs.map(|p| p.label_colours);
        tab.graph.elements = Some(elements);
    }
    shell.set_graph(id, DatabaseTab::Explore, model, cx);
    sync_selection(shell, id, cx);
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
    let styled = graph_of(elements, Some(prefs)).model;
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

/// The line under the graph when the sample was cut: how many nodes are
/// drawn of how many match, and the relationships when they were cut too.
pub fn cap_line(counts: &Counts) -> Option<String> {
    let nodes = cap_words(counts.nodes, counts.total);
    let rels_cut = counts.relationships >= GRAPH_REL_LIMIT;
    if nodes.is_none() && !rels_cut {
        return None;
    }
    let mut line = match nodes {
        Some(words) => format!("Showing {words} nodes"),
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
    match lens.and_then(|l| l.counts) {
        Some(c) if c.nodes > 0 => super::lens_empty(
            "explore-graph-no-surface",
            EmptyState::new(Icon::Graph, "The graph cannot be drawn here").message(format!(
                "{} and {}. The graph surface is not available in this window; the Table \
                 lens shows the nodes.",
                count(c.nodes, "node", "nodes"),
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
    let Some(filter) = frame.filter.as_ref() else {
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
        .and_then(|tab| tab.graph.counts)
        .filter(|_| has_nodes)
        .and_then(|c| cap_line(&c));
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
            cap_line(&cut).as_deref(),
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
        assert_eq!(cap_line(&whole), None);
        let rels = Counts {
            nodes: 12,
            relationships: GRAPH_REL_LIMIT,
            total: Some(12),
        };
        assert!(
            cap_line(&rels)
                .unwrap()
                .starts_with("Showing all 12 nodes and the first 5,000 relationships")
        );
        // Never framed as protection (ADR-0048).
        let line = cap_line(&cut).unwrap().to_lowercase();
        for word in ["protect", "safe", "limit"] {
            assert!(!line.contains(word), "{word}");
        }
    }
}
