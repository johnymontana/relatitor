//! The Graph view of a result (issue #24): the result drawn by NVL on the
//! database's one graph surface (ADR-0008, ADR-0047), with a tools row (zoom
//! in and out, fit, select or pan, search by caption) and a legend of the
//! labels with their counts.
//!
//! Rust owns the graph (ADR-0009). When a statement ends, [`on_result`] turns
//! the rows into the Query tab's graph model in the core workspace
//! (`relatitor_core::graph::result_view`). A result with the same nodes and
//! relationships as the graph showing keeps the model, so the viewport and
//! the moved nodes stay; only captions are refreshed. Any other result
//! replaces the model, and the page fits the whole new graph once its first
//! layout settles, as it does after every full snapshot (issue #266).
//!
//! One selection source: what the inspector shows, `db.selection()`. A click
//! on the page comes back through `Shell::on_page_event`; the legend, the
//! search and other views (the Table) set `db.selection()`, and [`prepare`]
//! brings the graph in step with it before every frame
//! (`result_view::mirror`). A new result keeps only the selected elements
//! the graph as drawn still shows (`SelectedElements::kept_in`, issue #320).
//!
//! Tools act only while the surface holds the Query graph, since the surface
//! is shared with the Overview (ADR-0047).
//!
//! Styling (issue #30). Once the database's preferences are loaded
//! (`shell::style`), labels take their saved colour slots and the saved graph
//! style draws captions, sizes, widths and colour by a property
//! (`relatitor_core::graph::style`). The Style button at the end of the tools
//! row opens the style panel ([`style_panel`]); each change there is saved and
//! [`restyle`] redraws the graph in place, keeping the viewport and the moved
//! nodes. The legend shows the labels, or the groups or amounts of the label
//! coloured by a property.
//!
//! Exploring (issue #33, [`explore`]). The graph showing is the last result
//! plus what was added, minus what was removed or hidden, worked out in the
//! core (`relatitor_core::graph::explore`): expand a node (the tools, the
//! inspector, or a double click on the page) to add its neighbours, remove
//! the selected elements from the view, hide a label from its legend chip,
//! choose a force-directed or hierarchical layout, run the layout again, and
//! reset the view to the result. A result with the same elements keeps the
//! exploration; any other result starts afresh but keeps the hidden labels
//! (issue #281). The page says where the
//! pointer rests, and the view draws a tip there.

mod explore;
mod legend;
mod style_panel;
mod tools;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use gpui::{AnyElement, Context, Entity, Subscription, Window, actions, div, prelude::*};
use relatitor_core::graph::bridge::{Layout, Mode};
use relatitor_core::graph::explore::{ExpandWarning, Exploration, explored_graph, visible};
use relatitor_core::graph::result_view::{self, ResultGraph, mirror_all, same_elements};
use relatitor_core::graph::style::Legend;
use relatitor_core::graph::{GraphModel, GraphNode, GraphRelationship, Selection};
use relatitor_core::inspect::expand::{ExpandRequest, Expansion};
use relatitor_core::query::{QueryResult, RunKind};
use relatitor_core::result;
use relatitor_core::settings::DatabasePreferences;
use relatitor_core::shell::{
    DatabaseId, DatabaseTab, PreferencesState, ResultSlot, Selected, SelectedElements,
};

use crate::icons::Icon;
use crate::query_runner::QueryRunner;
use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::ui::empty_state::EmptyState;
use crate::ui::search_field::SearchField;
use crate::ui::text_input::{InputEvent, TextInput};

pub(in crate::shell) use explore::add_to_view;
pub(in crate::shell) use tools::graph_tools;

actions!(
    result_graph,
    [
        /// Zoom the graph in one step.
        ZoomIn,
        /// Zoom the graph out one step.
        ZoomOut,
        /// Fit the whole graph into view.
        FitGraph,
        /// Switch a drag on the graph between drawing a selection box and
        /// panning.
        ToggleSelectMode,
        /// Open or close the graph style panel.
        OpenStylePanel,
        /// Expand the selected node: add its neighbours to the view.
        ExpandNeighbours,
        /// Remove the selected elements from the view, not from the data.
        RemoveFromView,
        /// Show the last result again, as it came.
        ResetView,
        /// Lay the graph out by force.
        LayoutForce,
        /// Lay the graph out as a hierarchy.
        LayoutHierarchy,
        /// Let every node go and lay the graph out again.
        Relayout,
    ]
);

/// How much one zoom step changes the scale.
pub const ZOOM_STEP: f64 = 1.25;

/// What the Graph view keeps between frames. Its entities are made in
/// [`prepare`], never while drawing.
#[derive(Default)]
pub struct GraphView {
    /// The legend of the graph showing.
    legend: Legend,
    /// Changes to graph counts before applying visibility filters.
    pending_counts: String,
    /// Each node's full caption, by id, for the search.
    pub(in crate::shell) captions: HashMap<String, String>,
    /// The search field, made once.
    search: Option<Entity<TextInput>>,
    /// How many nodes the search text finds, while there is search text.
    matches: Option<usize>,
    /// Whether a drag on the canvas draws a selection box instead of panning.
    select_mode: bool,
    /// Last stage projected over this result. A cleared lease restores the base view.
    canvas_revision: Option<u64>,
    _subscriptions: Vec<Subscription>,
    /// Whether the style panel is open (issue #30).
    style_open: bool,
    /// What the style panel shows: a label or a relationship type.
    style_target: Option<style_panel::StyleTarget>,
    /// The last result's nodes and relationships, which the exploration
    /// starts from (issue #33). None before the first result.
    base: Option<result::Graph>,
    /// What was added, removed, hidden and pinned since that result.
    exploration: Exploration,
    /// How many nodes and relationships the graph holds with hidden labels
    /// shown.
    full_counts: (usize, usize),
    /// The Query graph's layout. The Overview keeps its own.
    layout: Layout,
    /// The tip over the element under the pointer.
    hover: Option<explore::HoverTip>,
    /// Reads the neighbours of an expansion, made on first need.
    expand: Option<Entity<QueryRunner<Expansion>>>,
    /// An expansion that could pass the node limit, waiting for Expand
    /// anyway.
    pending: Option<(ExpandRequest, ExpandWarning)>,
    /// What the last expansion did, when it is worth saying.
    notice: Option<String>,
    /// A node limit for the tests, instead of `VIEW_NODE_LIMIT`.
    view_limit: Option<usize>,
}

impl GraphView {
    pub fn legend(&self) -> &Legend {
        &self.legend
    }

    /// Whether the style panel is open.
    #[cfg_attr(not(test), allow(dead_code))] // Read by the tests.
    pub fn style_open(&self) -> bool {
        self.style_open
    }

    /// What was changed in the graph since the last result.
    pub fn exploration(&self) -> &Exploration {
        &self.exploration
    }

    /// What the notice under the tools says, if anything.
    #[cfg_attr(not(test), allow(dead_code))] // Read by the tests.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Whether an expansion has run and ended, and none is reading.
    #[cfg_attr(not(test), allow(dead_code))] // Read by the tests.
    pub fn expansion_ended(&self, cx: &gpui::App) -> bool {
        self.expand
            .as_ref()
            .is_some_and(|runner| !runner.read(cx).is_busy())
    }
}

/// The nodes and relationships of a finished statement: those in the rows of
/// a Run or a Profile; an Explain runs nothing and has none.
fn base_of(result: &QueryResult) -> result::Graph {
    match result.output.rows() {
        Some(rows) if result.request.kind != RunKind::Explain => rows.graph(),
        _ => result::Graph::default(),
    }
}

/// The preferences of `state`, once they are loaded.
fn loaded(state: &PreferencesState) -> Option<&DatabasePreferences> {
    match state {
        PreferencesState::Loaded(prefs) => Some(prefs),
        _ => None,
    }
}

/// Database `id` has a new result in `db.result()`. A result replaces the
/// Query graph, unless it holds the same elements as the last one, which
/// keeps the graph and what was explored in it (issue #33); a failed
/// statement leaves the graph as it is. A replaced graph also empties the
/// search field and hides its count (issue #214), and starts a new
/// exploration that keeps only the hidden labels (issue #281): what was
/// added, removed and pinned belonged to the graph before.
pub fn on_result(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let base = match db.result() {
        ResultSlot::Ready(result) => base_of(result),
        // Pin moves the rows out of the main view. Retire its graph and
        // exploration too, just as for a replacement result with no nodes.
        ResultSlot::Empty => result::Graph::default(),
        ResultSlot::Failed(_) => return,
    };
    let Some(tab) = shell.query.get(id) else {
        return;
    };
    let view = &tab.views.graph;
    let same = !base.nodes.is_empty()
        && view.base.as_ref().is_some_and(|old| {
            same_elements(
                &GraphModel::from_result(old),
                &GraphModel::from_result(&base),
            )
        });
    let kept = view.exploration.for_new_result();
    let exploration = if same { &view.exploration } else { &kept };
    let ResultGraph {
        model,
        captions,
        legend,
    } = explored_graph(&base, exploration, loaded(db.preferences()));
    let full_counts = (model.nodes().len(), model.relationships().len());
    let model = visible(&model, exploration);
    let search = view.search.clone();
    // The selection keeps only what the graph as drawn still shows (issue
    // #320); for the same elements that is all of it.
    // Empty also means a replacement statement has only been loaded.
    // Only a completed result can invalidate the inspector's selection.
    if let Some(db) = shell.route.workspace_mut().get_mut(id)
        && matches!(db.result(), ResultSlot::Ready(_))
    {
        let shown = db.selected_elements().kept_in(&model);
        if &shown != db.selected_elements() {
            db.select_many(shown);
        }
    }
    // The same elements keep the graph and the search text, so the count is
    // worked out again against the new captions; the selection was kept
    // above. Any other result clears the text: it was typed for another graph.
    let matches = if same {
        let text = search
            .as_ref()
            .map(|search| search.read(cx).text().to_owned())
            .unwrap_or_default();
        let count = match_count(&model, &captions, &text);
        explore::apply_view(shell, id, &model, cx);
        count
    } else {
        // Any expansion still reading was for the old graph.
        if let Some(runner) = shell
            .query
            .get(id)
            .and_then(|tab| tab.views.graph.expand.clone())
        {
            runner.update(cx, |runner, cx| runner.stop(cx));
        }
        shell.set_graph(id, DatabaseTab::Query, model, cx);
        None
    };
    if let Some(tab) = shell.query.get_mut(id) {
        let view = &mut tab.views.graph;
        view.legend = legend;
        view.captions = captions;
        view.matches = matches;
        view.full_counts = full_counts;
        view.base = Some(base);
        view.canvas_revision = None;
        view.pending_counts.clear();
        if !same {
            view.exploration = kept;
            view.pending = None;
            view.notice = None;
            view.hover = None;
        }
    }
    if !same && let Some(search) = search {
        search.update(cx, |input, cx| input.set_text("", cx));
    }
}

/// Gives the elements of database `id`'s graph of `tab` the captions,
/// colours, sizes and widths of the same elements in `styled`, so the
/// viewport and the moved nodes stay. Elements `styled` does not hold are
/// left as they are. The Query graph and the Overview's schema graph use it.
pub(in crate::shell) fn restyle_in_place(
    shell: &mut Shell,
    id: DatabaseId,
    tab: DatabaseTab,
    styled: &GraphModel,
    cx: &mut Context<Shell>,
) {
    let shows_tab = shell.surfaces.tab_of(id) == Some(tab);
    let Some(model) = shell
        .route
        .workspace_mut()
        .get_mut(id)
        .and_then(|db| db.graph_mut(tab))
    else {
        return;
    };
    let nodes: Vec<GraphNode> = styled
        .nodes()
        .iter()
        .filter_map(|new| {
            let old = model.node(&new.id)?;
            let restyled = GraphNode {
                caption: new.caption.clone(),
                slot: new.slot,
                size: new.size,
                amount: new.amount,
                ..old.clone()
            };
            (&restyled != old).then_some(restyled)
        })
        .collect();
    let relationships: Vec<GraphRelationship> = styled
        .relationships()
        .iter()
        .filter_map(|new| {
            let old = model.relationship(&new.id)?;
            let restyled = GraphRelationship {
                caption: new.caption.clone(),
                width: new.width,
                ..old.clone()
            };
            (&restyled != old).then_some(restyled)
        })
        .collect();
    if (nodes.is_empty() && relationships.is_empty())
        || model.update(nodes.clone(), relationships.clone()).is_err()
    {
        return;
    }
    if shows_tab && let Some(surface) = shell.surfaces.get(id).cloned() {
        surface.update(cx, |surface, _| {
            if let Err(err) = surface.update(nodes, relationships) {
                log::warn!("graph view: could not restyle the graph: {err}");
            }
        });
    }
}

/// Draws database `id`'s Query graph again with its preferences, in place:
/// after they load, after the slots are assigned, and after each change in
/// the style panel. The legend and the captions for the search follow.
///
/// What was explored stays: the graph is worked out again from the last
/// result and the exploration ([`explore::refresh`]).
pub(in crate::shell) fn restyle(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    explore::refresh(shell, id, cx);
}

/// A discard or undo from another tab must retire temporary elements
/// and their selections before another writer lease can reuse their ids.
pub(in crate::shell) fn sync_preview(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let stamp = shell
        .edits
        .stage(id)
        .filter(|s| !s.is_empty())
        .map(|s| s.revision());
    if let Some(tab) = shell.query.get_mut(id)
        && tab.views.graph.canvas_revision != stamp
    {
        tab.views.graph.canvas_revision = stamp;
        if tab.views.graph.base.is_none() {
            tab.views.graph.base = Some(result::Graph::default());
        }
        explore::refresh(shell, id, cx);
    }
}

/// Before the Query tab of database `id` is drawn: makes the search field
/// once, brings the graph in step with what the inspector shows, and gives
/// the surface the Query view's drag mode.
pub(in crate::shell) fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.query.get_mut(id) else {
        return;
    };
    let view = &mut tab.views.graph;
    if view.search.is_none() {
        let search = SearchField::build("Search captions", None, cx);
        let changed = cx.subscribe(&search, move |shell, input, event: &InputEvent, cx| {
            if *event == InputEvent::Changed {
                let text = input.read(cx).text().to_owned();
                shell.search_graph(id, &text, cx);
            }
        });
        view.search = Some(search);
        view._subscriptions.push(changed);
    }
    let mode = if shell.edits.canvas(id).is_some_and(|c| c.drawing) {
        Mode::Draw
    } else if view.select_mode {
        Mode::Select
    } else {
        Mode::Pan
    };
    let layout = view.layout;
    sync_selection(shell, id, cx);
    match query_surface(shell, id) {
        Some(surface) => {
            let (now_mode, now_layout) = {
                let s = surface.read(cx);
                (s.mode(), s.layout())
            };
            if now_mode != mode {
                surface.update(cx, |surface, _| surface.set_mode(mode));
            }
            if now_layout != layout {
                surface.update(cx, |surface, _| surface.set_layout(layout));
            }
        }
        // The surface shows another tab: no tip. (With no surface at all
        // there is no page to draw a tip over, and `hover_layer` draws none.)
        None if shell.surfaces.tab_of(id).is_some() => {
            if let Some(tab) = shell.query.get_mut(id) {
                tab.views.graph.hover = None;
            }
        }
        None => {}
    }
}

/// The surface of database `id`, while it holds the Query graph.
fn query_surface(shell: &Shell, id: DatabaseId) -> Option<Entity<crate::graph::GraphSurface>> {
    (shell.surfaces.tab_of(id) == Some(DatabaseTab::Query))
        .then(|| shell.surfaces.get(id).cloned())
        .flatten()
}

/// Brings database `id`'s Query graph, and the page when it shows it, in step
/// with what the inspector shows.
pub(in crate::shell) fn sync_selection(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let surface = query_surface(shell, id);
    let Some(db) = shell.route.workspace_mut().get_mut(id) else {
        return;
    };
    let selected = db.selected_elements().clone();
    let Some(model) = db.graph_mut(DatabaseTab::Query) else {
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

/// Sets what the inspector shows for database `id` and brings the graph in
/// step with it. For the legend, and for the inspector (issue #30).
pub(in crate::shell) fn show_selection(
    shell: &mut Shell,
    id: DatabaseId,
    selected: Option<Selected>,
    cx: &mut Context<Shell>,
) {
    let Some(db) = shell.route.workspace_mut().get_mut(id) else {
        return;
    };
    db.select(selected);
    sync_selection(shell, id, cx);
    cx.notify();
}

/// Selects exactly `selection` on database `id`'s Query graph, and shows its
/// elements in the inspector.
fn select_on_graph(
    shell: &mut Shell,
    id: DatabaseId,
    selection: Selection,
    cx: &mut Context<Shell>,
) {
    let surface = query_surface(shell, id);
    let Some(db) = shell.route.workspace_mut().get_mut(id) else {
        return;
    };
    db.select_many(SelectedElements::from_graph(&selection));
    if let Some(model) = db.graph_mut(DatabaseTab::Query) {
        model.select(selection.clone());
    }
    if let Some(surface) = surface {
        surface.update(cx, |surface, _| surface.select(selection));
    }
    cx.notify();
}

/// How many nodes of `model` the search `text` finds against `captions`, or
/// None when there is no search text. The search field's count shows it.
fn match_count(
    model: &GraphModel,
    captions: &HashMap<String, String>,
    text: &str,
) -> Option<usize> {
    (!text.trim().is_empty()).then(|| result_view::search(model, captions, text).nodes.len())
}

impl Shell {
    /// Zooms database `id`'s graph by `factor`, while its surface shows `tab`.
    pub(in crate::shell) fn zoom_graph(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        factor: f64,
        cx: &mut Context<Self>,
    ) {
        if let Some(surface) = self.surface_showing(id, tab) {
            surface.update(cx, |surface, _| surface.zoom_by(factor));
        }
    }

    /// Fits database `id`'s graph into view, while its surface shows `tab`.
    pub(in crate::shell) fn fit_graph(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        cx: &mut Context<Self>,
    ) {
        if let Some(surface) = self.surface_showing(id, tab) {
            surface.update(cx, |surface, _| surface.fit());
        }
    }

    /// Whether a drag on `tab`'s graph draws a selection box.
    pub(in crate::shell) fn graph_select_mode(
        &self,
        id: DatabaseId,
        tab: DatabaseTab,
        cx: &gpui::App,
    ) -> bool {
        match tab {
            DatabaseTab::Query => self
                .query
                .get(id)
                .is_some_and(|t| t.views.graph.select_mode),
            _ => self
                .surface_showing(id, tab)
                .is_some_and(|s| s.read(cx).mode() == Mode::Select),
        }
    }

    /// Sets whether a drag on `tab`'s graph draws a selection box or pans.
    pub(in crate::shell) fn set_graph_select_mode(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        select: bool,
        cx: &mut Context<Self>,
    ) {
        if tab == DatabaseTab::Query
            && let Some(t) = self.query.get_mut(id)
        {
            t.views.graph.select_mode = select;
            if let Some(c) = self.edits.canvas_mut(id) {
                c.drawing = false;
            }
        }
        if let Some(surface) = self.surface_showing(id, tab) {
            let mode = if select { Mode::Select } else { Mode::Pan };
            surface.update(cx, |surface, _| surface.set_mode(mode));
        }
        cx.notify();
    }

    fn toggle_graph_select_mode(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        cx: &mut Context<Self>,
    ) {
        let select = !self.graph_select_mode(id, tab, cx);
        self.set_graph_select_mode(id, tab, select, cx);
    }

    /// The surface of database `id`, while it holds `tab`'s graph.
    fn surface_showing(
        &self,
        id: DatabaseId,
        tab: DatabaseTab,
    ) -> Option<Entity<crate::graph::GraphSurface>> {
        (self.surfaces.tab_of(id) == Some(tab))
            .then(|| self.surfaces.get(id).cloned())
            .flatten()
    }

    /// Selects the nodes of database `id`'s Query graph whose caption holds
    /// `text`. Empty text finds nothing and leaves the selection alone.
    fn search_graph(&mut self, id: DatabaseId, text: &str, cx: &mut Context<Self>) {
        let Some(found) = self.query.get(id).and_then(|tab| {
            let model = self.route.workspace().get(id)?.graph(DatabaseTab::Query)?;
            Some(result_view::search(model, &tab.views.graph.captions, text))
        }) else {
            return;
        };
        let empty = text.trim().is_empty();
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.matches = (!empty).then_some(found.nodes.len());
        }
        if empty {
            cx.notify();
            return;
        }
        select_on_graph(self, id, found, cx);
    }

    /// A legend chip was clicked: shows that label's nodes, or clears the
    /// selection when the label is already showing.
    fn toggle_graph_label(&mut self, id: DatabaseId, label: &str, cx: &mut Context<Self>) {
        let selected = Selected::Label(label.to_owned());
        let showing = self
            .route
            .workspace()
            .get(id)
            .is_some_and(|db| db.selection() == Some(&selected));
        show_selection(self, id, (!showing).then_some(selected), cx);
    }
}

/// What the Graph view shows when the surface does not: a result with no
/// nodes says so; one whose every node is hidden says so; one with nodes
/// says the surface is not available here.
fn empty_state(shell: &Shell, id: DatabaseId) -> AnyElement {
    let (nodes, relationships) = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.graph(DatabaseTab::Query))
        .map_or((0, 0), |m| (m.nodes().len(), m.relationships().len()));
    let all_hidden = shell
        .query
        .get(id)
        .is_some_and(|t| t.views.graph.full_counts.0 > 0);
    let state = if nodes == 0 && all_hidden {
        EmptyState::new(Icon::Eye, "Every node in view is hidden")
            .message("Show a label again with its eye in the legend, or reset the view.")
    } else if nodes == 0 {
        EmptyState::new(Icon::Graph, "This result has no nodes or relationships")
            .message("The Table view shows its rows.")
    } else {
        EmptyState::new(Icon::Graph, "The graph cannot be drawn here").message(format!(
            "{} and {}. The graph surface is not available in this window.",
            count(nodes, "node", "nodes"),
            count(relationships, "relationship", "relationships"),
        ))
    };
    crate::shell::pages::placeholder(state)
}

/// `1 node`, `2,048 nodes`.
fn count(n: usize, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        relatitor_core::result::group_thousands(n),
        if n == 1 { one } else { many }
    )
}

pub fn render(
    shell: &Shell,
    id: DatabaseId,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let has_nodes = shell.edits.stage(id).is_some()
        || shell
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Query))
            .is_some_and(|m| !m.nodes().is_empty())
        || shell
            .query
            .get(id)
            .is_some_and(|t| t.views.graph.full_counts.0 > 0);
    let graph = crate::shell::tabs::graph_or(shell, DatabaseTab::Query, || empty_state(shell, id));
    div()
        .id("graph-view")
        .debug_selector(|| "graph-view".into())
        .size_full()
        .flex()
        .flex_col()
        .min_h_0()
        .on_action(cx.listener(move |shell, _: &ZoomIn, _, cx| {
            shell.zoom_graph(id, DatabaseTab::Query, ZOOM_STEP, cx)
        }))
        .on_action(cx.listener(move |shell, _: &ZoomOut, _, cx| {
            shell.zoom_graph(id, DatabaseTab::Query, 1. / ZOOM_STEP, cx)
        }))
        .on_action(cx.listener(move |shell, _: &FitGraph, _, cx| {
            shell.fit_graph(id, DatabaseTab::Query, cx)
        }))
        .on_action(cx.listener(move |shell, _: &ToggleSelectMode, _, cx| {
            shell.toggle_graph_select_mode(id, DatabaseTab::Query, cx)
        }))
        .on_action(
            cx.listener(move |shell, _: &OpenStylePanel, _, cx| shell.toggle_style_panel(id, cx)),
        )
        .on_action(
            cx.listener(move |shell, _: &ExpandNeighbours, _, cx| shell.expand_selected(id, cx)),
        )
        .on_action(
            cx.listener(move |shell, _: &RemoveFromView, _, cx| shell.remove_from_view(id, cx)),
        )
        .on_action(cx.listener(move |shell, _: &ResetView, _, cx| shell.reset_graph_view(id, cx)))
        .on_action(cx.listener(move |shell, _: &LayoutForce, _, cx| {
            shell.set_graph_layout(id, Layout::ForceDirected, cx)
        }))
        .on_action(cx.listener(move |shell, _: &LayoutHierarchy, _, cx| {
            shell.set_graph_layout(id, Layout::Hierarchical, cx)
        }))
        .on_action(cx.listener(move |shell, _: &Relayout, _, cx| shell.relayout_graph(id, cx)))
        .when(has_nodes, |this| {
            this.child(graph_tools(shell, id, DatabaseTab::Query, cx))
                .children(explore::notice_row(shell, id, cx))
                .child(legend::legend_row(shell, id, cx))
        })
        .child(div().flex_1().min_h_0().child(graph))
        .children(explore::hover_layer(shell, id, cx))
        .into_any_element()
}

/// Registers the Graph view's actions. Listed in `shell::registry::PROVIDERS`.
/// Expand reads a node's neighbours with a bounded statement; each of the
/// others changes only what the graph surface shows, so none maps to a
/// Relate command. None has a shortcut yet (the shortcut map is issue #36).
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Database;
    use MapsTo::AppOnly;

    r.register(ActionEntry::new::<ZoomIn>(
        "graph.zoom_in",
        "Zoom the graph in",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<ZoomOut>(
        "graph.zoom_out",
        "Zoom the graph out",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<FitGraph>(
        "graph.fit",
        "Fit the graph into view",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<ToggleSelectMode>(
        "graph.toggle_select",
        "Switch between box select and pan on the graph",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<OpenStylePanel>(
        "graph.style",
        "Open the graph style panel",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<ExpandNeighbours>(
        "graph.expand",
        "Expand the selected node's neighbours",
        Database,
        MapsTo::Relate("MATCH … WHERE id(n) = $id · bounded neighbours"),
    ))?;
    r.register(ActionEntry::new::<RemoveFromView>(
        "graph.remove_from_view",
        "Remove the selected elements from the view",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<ResetView>(
        "graph.reset_view",
        "Show the last result again",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<LayoutForce>(
        "graph.layout_force",
        "Lay the graph out by force",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<LayoutHierarchy>(
        "graph.layout_hierarchy",
        "Lay the graph out as a hierarchy",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<Relayout>(
        "graph.relayout",
        "Unpin every node and lay the graph out again",
        Database,
        AppOnly,
    ))
}

impl GraphView {
    /// Include expanded nodes when applying the same vector restrictions as the inspector.
    pub(in crate::shell) fn canvas_property(
        &self,
        target: &relatitor_core::graph::bridge::Target,
        key: &str,
    ) -> Option<&relatitor_core::result::Value> {
        use relatitor_core::graph::bridge::Target;
        [Some(self.exploration.added()), self.base.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|graph| match target {
                Target::Node { id } => {
                    let id = id.parse::<i64>().ok()?;
                    graph.nodes.iter().find(|n| n.id == id)?.properties.get(key)
                }
                Target::Relationship { id } => {
                    let id = id.parse::<i64>().ok()?;
                    graph
                        .relationships
                        .iter()
                        .find(|n| n.id == id)?
                        .properties
                        .get(key)
                }
            })
    }
}
