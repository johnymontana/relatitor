//! Exploring the Query graph (issue #33): expanding a node, removing elements
//! from the view, hiding labels from the legend, the layout, and the tip over
//! the element under the pointer.
//!
//! The graph showing is worked out in the core from the last result and the
//! view's [`Exploration`] (`relatitor_core::graph::explore`), and brought to
//! the workspace's model and the surface by the smallest change ([`refresh`]),
//! so nodes in both keep their places and their selection. Removing from the
//! view and hiding a label read and write nothing in the store. An expansion
//! reads the node's neighbours through the session, bounded by a `LIMIT`, with
//! the Query tab's timeout and the session's safe mode (ADR-0048), on its own
//! runner beside the Query tab's; before one that could take the view past
//! [`VIEW_NODE_LIMIT`] nodes, the view asks first.
//!
//! The tip over the graph is a GPUI element drawn in a deferred layer over
//! the page on macOS (ADR-0011). On a child surface, the page draws the
//! same text from Rust at the reported pointer position (#69).
//!
//! Every control acts on the Query graph only, and reaches the surface only
//! while it holds the Query graph (ADR-0047).

use gpui::{
    AnyElement, AppContext as _, Context, Entity, anchored, deferred, div, point, prelude::*, px,
};
use relatitor_core::edit::{
    ElementId, Target as EditTarget,
    canvas::{parse_id, pending_properties},
};
use relatitor_core::graph::bridge::{Layout, Target};
use relatitor_core::graph::explore::{
    VIEW_NODE_LIMIT, changes, expand_warning_above, explored_graph, hover_tip, merged, visible,
};
use relatitor_core::graph::result_view::ResultGraph;
use relatitor_core::graph::style::Colouring;
use relatitor_core::graph::{GraphModel, NodePosition, Point};
use relatitor_core::inspect::expand::{ExpandRequest, Expansion, load_expansion};
use relatitor_core::inspect::parse_element_id;
use relatitor_core::result;
use relatitor_core::result::group_thousands;
use relatitor_core::shell::{DatabaseId, DatabaseTab, Selected, SelectedElements};

use super::{loaded, match_count, query_surface, restyle_in_place};
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::{Button, ButtonKind};
use crate::ui::interaction::overlay_shadow;

/// How far the tip sits from where the pointer met the element, in pixels,
/// so it never lies under the pointer.
pub const TIP_OFFSET: f32 = 14.;

/// The tip over the element the pointer rests on: the element, and where the
/// pointer met it, in CSS pixels from the page's top left corner.
#[derive(Debug, Clone, PartialEq)]
pub struct HoverTip {
    pub target: Target,
    pub at: Point,
}

/// What the notice under the tools says when an expansion reads `limit`
/// relationships and there may be more.
pub fn capped_text(limit: usize) -> String {
    format!(
        "Showing the first {} neighbours. Expand a relationship group in the inspector for others.",
        group_thousands(limit)
    )
}

/// What the notice says when an expansion is asked for while one runs.
pub const BUSY_TEXT: &str = "An expansion is still reading. Expand again when it ends.";

/// What the notice says when an expansion added nothing new.
pub const NOTHING_NEW_TEXT: &str = "Every neighbour is already in view.";

/// The Query graph of database `id` as its last result and its exploration
/// say, before hidden labels are left out. None before the Query tab has a
/// result.
fn target_graph(shell: &Shell, id: DatabaseId) -> Option<(ResultGraph, String)> {
    let view = &shell.query.get(id)?.views.graph;
    let base = view.base.as_ref()?;
    let db = shell.route.workspace().get(id);
    let prefs = db.and_then(|db| loaded(db.preferences()));
    let composed = db.is_some_and(|db| db.is_composed());
    if let Some(stage) = shell.edits.stage(id).filter(|stage| !stage.is_empty())
        && let Some(canvas) = shell.edits.canvas(id)
    {
        return Some(relatitor_core::edit::preview::projected_graph(
            base,
            &view.exploration,
            prefs,
            composed,
            stage,
            &canvas.positions,
        ));
    }
    Some((
        explored_graph(base, &view.exploration, prefs, composed),
        String::new(),
    ))
}

/// Brings database `id`'s Query graph, and its surface when it shows it, to
/// what the last result and the exploration say, with the legend, the
/// captions for the search and the search's match count. Returns false, and changes nothing, before the
/// Query tab has a result.
pub(in crate::shell) fn refresh(
    shell: &mut Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> bool {
    let Some((full, pending_counts)) = target_graph(shell, id) else {
        return false;
    };
    let Some(tab) = shell.query.get(id) else {
        return false;
    };
    let mut target = visible(&full.model, &tab.views.graph.exploration);
    // A composed graph can show one store's contribution only.
    if let Some(letter) = shell.composed.get(&id).and_then(|c| c.filter.as_deref())
        && let Some(base) = &tab.views.graph.base
    {
        let shown = merged(base, &tab.views.graph.exploration);
        let (nodes, relationships) = relatitor_core::fleet::compose::not_from(&shown, letter);
        target.remove(&nodes, &relationships);
    }
    // An undone or discarded creation cannot stay in the inspector. A
    // later lease may reuse that temporary id. Keep stored selections,
    // including those hidden by the legend or Remove from view.
    let stage = shell.edits.stage(id);
    if let Some(db) = shell.route.workspace_mut().get_mut(id) {
        let gone = |item: &Selected| {
            let target = match item {
                Selected::Node(key) => parse_id(key).map(EditTarget::Node),
                Selected::Relationship(key) => parse_id(key).map(EditTarget::Relationship),
                _ => return false,
            };
            let Ok(
                target @ (EditTarget::Node(ElementId::Temporary(_))
                | EditTarget::Relationship(ElementId::Temporary(_))),
            ) = target
            else {
                return false;
            };
            stage
                .and_then(|stage| pending_properties(stage, target))
                .is_none()
        };
        let items = db.selected_elements().items();
        if items.iter().any(gone) {
            db.select_many(SelectedElements::from_items(
                items.iter().filter(|i| !gone(i)).cloned(),
            ));
        }
    }
    // Recalculate the search count against the current captions (issue #250).
    let text = tab
        .views
        .graph
        .search
        .as_ref()
        .map(|search| search.read(cx).text().to_owned())
        .unwrap_or_default();
    let matches = match_count(&target, &full.captions, &text);
    apply_view(shell, id, &target, cx);
    if let Some(tab) = shell.query.get_mut(id) {
        let view = &mut tab.views.graph;
        view.full_counts = (full.model.nodes().len(), full.model.relationships().len());
        view.legend = full.legend;
        view.pending_counts = pending_counts;
        view.captions = full.captions;
        view.matches = matches;
    }
    cx.notify();
    true
}

/// Takes database `id`'s Query graph to `target` by the smallest change
/// (`explore::changes`): removals, then additions, in the workspace's model
/// first and then on the surface when it shows the Query graph. The elements
/// left take `target`'s captions, colours and sizes, and keep their places.
pub(super) fn apply_view(
    shell: &mut Shell,
    id: DatabaseId,
    target: &GraphModel,
    cx: &mut Context<Shell>,
) {
    let surface = query_surface(shell, id);
    let Some(model) = shell
        .route
        .workspace_mut()
        .get_mut(id)
        .and_then(|db| db.graph_mut(DatabaseTab::Query))
    else {
        return;
    };
    let change = changes(model, target);
    if !change.is_empty() {
        let removes = !change.remove_nodes.is_empty() || !change.remove_relationships.is_empty();
        let adds = !change.add_nodes.is_empty() || !change.add_relationships.is_empty();
        if removes {
            model.remove(&change.remove_nodes, &change.remove_relationships);
        }
        if adds
            && let Err(err) = model.add(change.add_nodes.clone(), change.add_relationships.clone())
        {
            log::warn!("graph view: could not add to the graph: {err}");
        }
        if let Some(surface) = surface {
            surface.update(cx, |surface, _| {
                if removes {
                    surface.remove(&change.remove_nodes, &change.remove_relationships);
                }
                if adds && let Err(err) = surface.add(change.add_nodes, change.add_relationships) {
                    log::warn!("graph view: could not add to the graph page: {err}");
                }
            });
        }
    }
    restyle_in_place(shell, id, DatabaseTab::Query, target, cx);
}

/// Adds `nodes` and `relationships` to database `id`'s Query graph through
/// its exploration, so they stay through a restyle and hiding a label.
/// Returns false, and adds nothing, before the Query tab has a result: the
/// caller adds them to the graph as it is.
pub(in crate::shell) fn add_to_view(
    shell: &mut Shell,
    id: DatabaseId,
    nodes: &[result::Node],
    relationships: &[result::Relationship],
    cx: &mut Context<Shell>,
) -> bool {
    let Some(tab) = shell.query.get_mut(id) else {
        return false;
    };
    let view = &mut tab.views.graph;
    if view.base.is_none() {
        return false;
    }
    view.exploration.add(nodes, relationships);
    refresh(shell, id, cx)
}

/// The expansion runner of database `id`'s Graph view, made on first need.
pub(super) fn expand_runner(
    shell: &mut Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> Option<Entity<QueryRunner<Expansion>>> {
    let view = &mut shell.query.get_mut(id)?.views.graph;
    if let Some(runner) = &view.expand {
        return Some(runner.clone());
    }
    let runner = cx.new(|_| QueryRunner::new());
    view._subscriptions
        .push(cx.observe(&runner, |_, _, cx| cx.notify()));
    view._subscriptions.push(
        cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                shell.on_expansion_done(id, cx);
            }
        }),
    );
    view.expand = Some(runner.clone());
    Some(runner)
}

impl Shell {
    /// Expands a node of database `id`'s Query graph: reads the neighbours
    /// `request` asks for and adds them to the view. Refused, with a notice,
    /// while an expansion reads. When the view could pass its node limit, the
    /// tools ask first and nothing runs until Expand anyway.
    pub(in crate::shell) fn expand_node(
        &mut self,
        id: DatabaseId,
        request: ExpandRequest,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_query_tab(id, cx) {
            return;
        }
        let Some(runner) = expand_runner(self, id, cx) else {
            return;
        };
        if runner.read(cx).is_busy() {
            if let Some(tab) = self.query.get_mut(id) {
                tab.views.graph.notice = Some(BUSY_TEXT.to_owned());
            }
            cx.notify();
            return;
        }
        // The most nodes it can add: the inspector's count of the groups it
        // follows, when it has read them, and never more than the cap.
        let at_most = self
            .inspector
            .expansion_size(id, &request)
            .map_or(request.limit, |n| {
                usize::try_from(n).unwrap_or(usize::MAX).min(request.limit)
            });
        let in_view = self
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Query))
            .map_or(0, |m| m.nodes().len());
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        let view = &mut tab.views.graph;
        let limit = view.view_limit.unwrap_or(VIEW_NODE_LIMIT);
        if let Some(warning) = expand_warning_above(in_view, at_most, limit) {
            view.pending = Some((request, warning));
            view.notice = None;
            cx.notify();
            return;
        }
        self.start_expansion(id, request, cx);
    }

    /// Expands the one node selected on database `id`'s Query graph, every
    /// relationship either way. Does nothing unless exactly one node, and no
    /// relationship, is selected.
    pub(in crate::shell) fn expand_selected(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(node) = self.selected_node(id) {
            self.expand_node(id, ExpandRequest::all(node), cx);
        }
    }

    /// The node selected alone on database `id`'s Query graph, by its id.
    pub(in crate::shell) fn selected_node(&self, id: DatabaseId) -> Option<i64> {
        let model = self.route.workspace().get(id)?.graph(DatabaseTab::Query)?;
        let selection = model.selection();
        match (
            selection.nodes.as_slice(),
            selection.relationships.is_empty(),
        ) {
            ([one], true) => parse_element_id(one),
            _ => None,
        }
    }

    /// Runs the expansion the tools asked about.
    pub(in crate::shell) fn confirm_expand(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(pending) = self
            .query
            .get_mut(id)
            .and_then(|tab| tab.views.graph.pending.take())
        else {
            return;
        };
        self.start_expansion(id, pending.0, cx);
    }

    /// Drops the expansion the tools asked about; nothing runs.
    pub(in crate::shell) fn cancel_expand(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.pending = None;
        }
        cx.notify();
    }

    /// Sends `request` to database `id`'s session on the expansion runner,
    /// with the Query tab's timeout and the session's safe mode.
    fn start_expansion(&mut self, id: DatabaseId, request: ExpandRequest, cx: &mut Context<Self>) {
        let Some(runner) = expand_runner(self, id, cx) else {
            return;
        };
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let Some(tab) = self.query.get(id) else {
            return;
        };
        let options = tab.guardrails.run_options();
        let started = runner.update(cx, |runner, cx| {
            runner.start(cx, || load_expansion(session, request, options))
        });
        if let Some(tab) = self.query.get_mut(id) {
            let view = &mut tab.views.graph;
            view.pending = None;
            view.notice = started.is_err().then(|| BUSY_TEXT.to_owned());
        }
        cx.notify();
    }

    /// An expansion ended: what it read joins the view, and the notice says
    /// when it stopped at its cap, added nothing, or did not complete.
    fn on_expansion_done(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(runner) = self
            .query
            .get(id)
            .and_then(|tab| tab.views.graph.expand.clone())
        else {
            return;
        };
        let (state, result) = runner.update(cx, |runner, _| {
            (runner.state().clone(), runner.take_result())
        });
        let notice = match result {
            Some(expansion) => {
                let count = |shell: &Shell| {
                    shell
                        .route
                        .workspace()
                        .get(id)
                        .and_then(|db| db.graph(DatabaseTab::Query))
                        .map_or((0, 0), |m| (m.nodes().len(), m.relationships().len()))
                };
                let before = count(self);
                self.add_to_query_graph(id, &expansion.nodes(), &expansion.relationships(), cx);
                if expansion.node.is_none() {
                    Some("The node is not in the store.".to_owned())
                } else if expansion.capped {
                    Some(capped_text(expansion.request.limit))
                } else if count(self) == before {
                    Some(NOTHING_NEW_TEXT.to_owned())
                } else {
                    None
                }
            }
            None => match state {
                RunState::Failed(err) => Some(format!("The expansion did not complete: {err}")),
                RunState::TimedOut { limit } => Some(format!(
                    "The expansion stopped after {} s, the timeout.",
                    limit.as_secs()
                )),
                _ => None,
            },
        };
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.notice = notice;
        }
        cx.notify();
    }

    /// Removes the selected elements of database `id`'s Query graph from the
    /// view. Nothing is read or written in the store.
    pub(in crate::shell) fn remove_from_view(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(selection) = self
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Query))
            .map(|m| m.selection().clone())
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        let view = &mut tab.views.graph;
        if view.base.is_none() {
            return;
        }
        view.exploration.remove(&selection);
        view.hover = None;
        if let Some(db) = self.route.workspace_mut().get_mut(id) {
            db.select(None);
        }
        refresh(self, id, cx);
    }

    /// Shows database `id`'s last result again, as it came: what was added
    /// leaves, what was removed or hidden comes back, and every pin goes.
    pub(in crate::shell) fn reset_graph_view(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        let view = &mut tab.views.graph;
        view.exploration.clear();
        view.pending = None;
        view.notice = None;
        view.hover = None;
        let Some((full, pending_counts)) = target_graph(self, id) else {
            return;
        };
        if let Some(tab) = self.query.get_mut(id) {
            let view = &mut tab.views.graph;
            view.full_counts = (full.model.nodes().len(), full.model.relationships().len());
            view.legend = full.legend;
            view.pending_counts = pending_counts;
            view.captions = full.captions;
        }
        self.set_graph(id, DatabaseTab::Query, full.model, cx);
        cx.notify();
    }

    /// Hides the nodes of `label` on database `id`'s Query graph, or shows
    /// them again when hidden. Its chip stays in the legend.
    pub(in crate::shell) fn toggle_label_hidden(
        &mut self,
        id: DatabaseId,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        let exploration = &mut tab.views.graph.exploration;
        if !exploration.show_label(label) {
            exploration.hide_label(label);
        }
        tab.views.graph.hover = None;
        refresh(self, id, cx);
    }

    /// Colours database `id`'s Query graph by status or by label, for this
    /// session only.
    pub(in crate::shell) fn set_status_colouring(
        &mut self,
        id: DatabaseId,
        colouring: Colouring,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.exploration.set_status_colouring(colouring);
        }
        refresh(self, id, cx);
    }

    /// Shows only what the store with `letter` contributed to composed
    /// database `id`'s Query graph, or every store with None.
    pub(in crate::shell) fn set_store_filter(
        &mut self,
        id: DatabaseId,
        letter: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(opened) = self.composed.get_mut(&id) {
            opened.filter = letter;
        }
        refresh(self, id, cx);
        cx.notify();
    }

    /// The layout of database `id`'s Query graph.
    pub(in crate::shell) fn graph_layout(&self, id: DatabaseId) -> Layout {
        self.query
            .get(id)
            .map_or(Layout::default(), |tab| tab.views.graph.layout)
    }

    /// Lays database `id`'s Query graph out with `layout`, force-directed or
    /// hierarchical. Kept for the Query tab; the Overview keeps its own.
    pub(in crate::shell) fn set_graph_layout(
        &mut self,
        id: DatabaseId,
        layout: Layout,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.layout = layout;
        }
        if let Some(surface) = query_surface(self, id) {
            surface.update(cx, |surface, _| surface.set_layout(layout));
        }
        cx.notify();
    }

    /// Lets every node of database `id`'s Query graph go and lays it out
    /// again.
    pub(in crate::shell) fn relayout_graph(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.exploration.unpin_all();
        }
        if let Some(canvas) = self.edits.canvas_mut(id) {
            canvas.positions.clear();
        }
        if let Some(model) = self
            .route
            .workspace_mut()
            .get_mut(id)
            .and_then(|db| db.graph_mut(DatabaseTab::Query))
        {
            model.unpin_all();
        }
        if let Some(surface) = query_surface(self, id) {
            surface.update(cx, |surface, _| surface.relayout());
        }
        cx.notify();
    }

    /// The page reports the pointer on an element, or off every element.
    pub(in crate::shell) fn on_graph_hover(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        target: Option<&Target>,
        at: Option<Point>,
        cx: &mut Context<Self>,
    ) {
        if tab != DatabaseTab::Query || self.graph_menu_open() {
            return;
        }
        let Some(view) = self.query.get_mut(id).map(|t| &mut t.views.graph) else {
            return;
        };
        let tip = target
            .cloned()
            .zip(at)
            .map(|(target, at)| HoverTip { target, at });
        if view.hover != tip {
            view.hover = tip;
            if !cfg!(target_os = "macos") {
                let text = view.hover.as_ref().and_then(|tip| {
                    let graph = self.route.workspace().get(id)?.graph(tab)?;
                    let (title, detail) = hover_tip(graph, &view.captions, &tip.target)?;
                    Some((tip.at, format!("{title}\n{detail}")))
                });
                self.graph_tip(id, text, cx);
            }
            cx.notify();
        }
    }

    /// The page reports a double click on a node: on the Query graph it
    /// expands the node, every relationship either way.
    pub(in crate::shell) fn on_node_double_click(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        node: &str,
        cx: &mut Context<Self>,
    ) {
        if tab != DatabaseTab::Query {
            return;
        }
        if let Some(node) = parse_element_id(node) {
            self.expand_node(id, ExpandRequest::all(node), cx);
        }
    }

    /// Nodes dropped on the Query graph keep their place through a restyle,
    /// and when hidden and shown again.
    pub(in crate::shell) fn record_query_pins(
        &mut self,
        id: DatabaseId,
        positions: &[NodePosition],
    ) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.exploration.record_pins(positions);
        }
    }
}

/// The notice under the tools: the question before a large expansion, an
/// expansion reading, or what the last one did. None when there is nothing
/// to say.
pub(super) fn notice_row(
    shell: &Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let view = &shell.query.get(id)?.views.graph;
    let running = view
        .expand
        .as_ref()
        .is_some_and(|runner| runner.read(cx).is_busy());
    let row = SMALL
        .apply(div())
        .id("graph-notice")
        .debug_selector(|| "graph-notice".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(4.))
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
        .text_color(theme.text);
    if let Some((_, warning)) = &view.pending {
        return Some(
            row.child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(13.))),
            )
            .child(div().flex_1().min_w_0().child(warning.text()))
            .child(
                div().debug_selector(|| "graph-expand-anyway".into()).child(
                    Button::new("graph-expand-anyway", "Expand anyway")
                        .kind(ButtonKind::Primary)
                        .on_click(cx.listener(move |shell, _, _, cx| shell.confirm_expand(id, cx))),
                ),
            )
            .child(
                div().debug_selector(|| "graph-expand-cancel".into()).child(
                    Button::new("graph-expand-cancel", "Cancel")
                        .on_click(cx.listener(move |shell, _, _, cx| shell.cancel_expand(id, cx))),
                ),
            )
            .into_any_element(),
        );
    }
    if running {
        return Some(
            row.child(
                div()
                    .text_color(theme.muted)
                    .child(icon(Icon::Expand).size(px(13.))),
            )
            .child("Reading the neighbours…")
            .into_any_element(),
        );
    }
    let notice = view.notice.clone()?;
    Some(
        row.child(
            div()
                .text_color(theme.muted)
                .child(icon(Icon::Info).size(px(13.))),
        )
        .child(div().flex_1().min_w_0().child(notice))
        .child(
            Button::icon_only("graph-notice-close", Icon::Close, "Dismiss").on_click(cx.listener(
                move |shell, _, _, cx| {
                    if let Some(tab) = shell.query.get_mut(id) {
                        tab.views.graph.notice = None;
                    }
                    cx.notify();
                },
            )),
        )
        .into_any_element(),
    )
}

/// The tip over the element under the pointer on database `id`'s Query
/// graph, in a deferred layer over the page beside the pointer (ADR-0011).
/// None when nothing is under the pointer or the surface does not show the
/// Query graph.
pub(super) fn hover_layer(
    shell: &Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    if !cfg!(target_os = "macos") || shell.graph_menu_open() {
        return None;
    }
    let view = &shell.query.get(id)?.views.graph;
    let tip = view.hover.as_ref()?;
    let surface = query_surface(shell, id)?;
    let slot = surface.read(cx).slot()?;
    let model = shell.route.workspace().get(id)?.graph(DatabaseTab::Query)?;
    let (title, detail) = hover_tip(model, &view.captions, &tip.target)?;
    let theme = cx.theme().clone();
    let at = point(
        slot.origin.x + px(tip.at.x as f32 + TIP_OFFSET),
        slot.origin.y + px(tip.at.y as f32 + TIP_OFFSET),
    );
    let body = SMALL
        .apply(div())
        .debug_selector(|| "graph-hover-tip".into())
        .flex()
        .flex_col()
        .gap(px(2.))
        .max_w(px(320.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(5.))
        .bg(theme.chrome)
        .border_1()
        .border_color(theme.line_strong)
        .shadow(overlay_shadow(&theme))
        .child(div().text_color(theme.text).child(title))
        .child(div().text_color(theme.muted).child(detail));
    Some(
        deferred(anchored().position(at).snap_to_window().child(body))
            .with_priority(1)
            .into_any_element(),
    )
}
