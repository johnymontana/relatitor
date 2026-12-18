//! One graph surface per open database (ADR-0047).
//!
//! A database's surface is made the first time one of its tabs has a graph to
//! show ([`DatabaseTab::shows_graph`]: the Overview's schema graph, the Query
//! result and the Explore Graph lens, which draws only while that lens shows,
//! `OpenDatabase::draws_graph`) and kept while the user moves between tabs
//! and databases, so each web view keeps its own viewport and layout. Only the
//! database showing has its surface rendered. On macOS GPUI hides the others'
//! web views. On Windows and Linux the web view is a child window GPUI knows nothing of,
//! so each frame the shell records which surface it drew and tells the others
//! ([`GraphSurfaces::end_frame`]), and they hide their child windows.
//! When the tab changes, the surface is reloaded from that tab's model in the
//! workspace, which Rust owns (ADR-0009), and given back its last viewport and node
//! positions ([`Viewports`], issues #165 and #408), kept in memory
//! only. Closing the database drops its surface.
//!
//! A folder or `.rl` file dropped on a surface's web view never reaches the
//! window's own drop target, since the web view is a native view above it. The
//! surface reports it as [`DroppedPaths`], and it opens as a drop on the window
//! does (issue #181).
//!
//! Headless GPUI tests use [`SurfacePolicy::Never`]. Linux graph smoke tests
//! use virtual displays to run the real child host.
//!
//! This module also registers the actions that move between open databases.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use gpui::{AppContext as _, Context, Entity, Subscription, Window, actions};
use relatitor_core::graph::bridge::Layout;
use relatitor_core::graph::{GraphModel, Selection};
use relatitor_core::shell::{DatabaseId, DatabaseTab, Viewport, Viewports, selected_from_page};

use super::Shell;
use super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::graph::bridge::FromPage;
use crate::graph::{DroppedPaths, GraphSurface, SurfaceOptions};

actions!(
    database,
    [
        /// Close the database showing.
        CloseDatabase,
        /// Show the next open database.
        NextDatabase,
        /// Show the previous open database.
        PreviousDatabase,
    ]
);

/// Whether the shell makes graph surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfacePolicy {
    /// Make one per open database, on first need. The main window.
    Create,
    /// Never make one: a graph tab shows its empty state. Headless tests.
    Never,
}

/// A database's surface, and the tab whose graph it holds.
struct Held {
    surface: Entity<GraphSurface>,
    tab: DatabaseTab,
    /// The last viewport and settled layout of each tab's graph.
    viewports: Viewports,
    /// The page's events and drops on the web view.
    _subscriptions: [Subscription; 2],
}

/// The graph surfaces of the open databases. See the module documentation.
pub struct GraphSurfaces {
    policy: SurfacePolicy,
    by_database: HashMap<DatabaseId, Held>,
    /// The databases whose surface the frame being built draws.
    drawn: RefCell<HashSet<DatabaseId>>,
    child_hosts_suspended: bool,
}

impl GraphSurfaces {
    pub fn new(policy: SurfacePolicy) -> Self {
        Self {
            policy,
            by_database: HashMap::new(),
            drawn: RefCell::default(),
            child_hosts_suspended: false,
        }
    }

    /// An overlay cannot cover a native child window. Leave those surfaces
    /// out for this frame so `end_frame` hides them until the overlay closes.
    pub fn begin_frame(&mut self, overlay: bool) {
        self.drawn.borrow_mut().clear();
        self.child_hosts_suspended =
            overlay && cfg!(any(target_os = "windows", target_os = "linux"));
    }

    /// Mount a surface for this frame if its host can be shown.
    pub(super) fn surface_for_frame(&self, id: DatabaseId) -> Option<Entity<GraphSurface>> {
        if self.child_hosts_suspended {
            return None;
        }
        let surface = self.get(id)?.clone();
        self.drawn.borrow_mut().insert(id);
        Some(surface)
    }

    pub(super) fn drawn_this_frame(&self, id: DatabaseId) -> bool {
        self.drawn.borrow().contains(&id)
    }

    /// The shell has built its frame: every surface it left out is told so
    /// ([`GraphSurface::not_drawn`]). On macOS GPUI hides those web views
    /// itself; on Windows and Linux nothing else would hide the child window.
    pub fn end_frame(&self, cx: &mut gpui::App) {
        let left = left_out(self.by_database.keys().copied(), &self.drawn.borrow());
        for id in left {
            if let Some(held) = self.by_database.get(&id) {
                held.surface.read(cx).not_drawn();
            }
        }
    }

    /// The surface of `id`, if it has one.
    pub fn get(&self, id: DatabaseId) -> Option<&Entity<GraphSurface>> {
        self.by_database.get(&id).map(|held| &held.surface)
    }

    /// The tab whose graph the surface of `id` holds.
    pub fn tab_of(&self, id: DatabaseId) -> Option<DatabaseTab> {
        self.by_database.get(&id).map(|held| held.tab)
    }

    /// The zoom and pan the page last reported for `tab`'s graph on the surface
    /// of `id` (issue #165).
    pub fn viewport(&self, id: DatabaseId, tab: DatabaseTab) -> Option<Viewport> {
        self.by_database
            .get(&id)
            .and_then(|held| held.viewports.get(tab))
    }

    /// The surface of `id` showing `tab`'s graph, `model`. Made on first need
    /// (none with [`SurfacePolicy::Never`]); reloaded from `model` when it last
    /// showed another tab.
    pub fn get_or_create(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        model: &GraphModel,
        layout: Layout,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Entity<GraphSurface>> {
        if let Some(held) = self.by_database.get_mut(&id) {
            if held.tab != tab {
                held.tab = tab;
                let (viewport, positions) = held
                    .viewports
                    .restore(tab, model)
                    .map_or_else(|| (None, Vec::new()), |(v, positions)| (Some(v), positions));
                // Give NVL the layout choice with the graph. Changing layout
                // afterwards would move the restored nodes and fit again.
                let set_graph = held.surface.update(cx, |surface, _| {
                    let request = surface.set_graph(model.clone(), layout, positions);
                    if let Some(viewport) = viewport {
                        surface.set_viewport(viewport);
                    }
                    request
                });
                held.viewports.shown(tab, set_graph);
            }
            return Some(held.surface.clone());
        }
        if self.policy == SurfacePolicy::Never {
            return None;
        }
        let model = model.clone();
        let surface = cx.new(|cx| GraphSurface::new(SurfaceOptions::default(), model, window, cx));
        let page = cx.subscribe_in(
            &surface,
            window,
            move |shell, _, event: &FromPage, window, cx| {
                shell.graph_popup_event(id, event, window, cx);
                shell.on_page_event(id, event, cx);
            },
        );
        let drops = cx.subscribe(&surface, |shell, _, DroppedPaths(paths), cx| {
            shell.on_paths_dropped_over_graph(paths.clone(), cx);
        });
        self.by_database.insert(
            id,
            Held {
                surface: surface.clone(),
                tab,
                viewports: Viewports::default(),
                _subscriptions: [page, drops],
            },
        );
        Some(surface)
    }

    /// A replacement graph is always fitted, even when the tab is hidden.
    /// Forget the old request before the page flushes its last reports.
    pub fn reload(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        model: &GraphModel,
        cx: &mut Context<Shell>,
    ) {
        let Some(held) = self.by_database.get_mut(&id) else {
            return;
        };
        held.viewports.forget(tab);
        if held.tab == tab {
            let request = held.surface.update(cx, |surface, _| {
                surface.set_graph(model.clone(), surface.layout(), Vec::new())
            });
            held.viewports.shown(tab, request);
        }
    }

    /// Drops the surface of `id`, and its web view, when the database closes.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
    }
}

impl Shell {
    /// Paths dropped on a graph surface's web view open as a drop on the window
    /// does: folders and `.rl` files open, anything else is turned away with a
    /// message on the status bar.
    pub(super) fn on_paths_dropped_over_graph(
        &mut self,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Vec<DatabaseId> {
        self.open_paths(paths, cx)
    }

    /// Asks the surface of `id` to centre node `node` where it would next fit
    /// the graph (issue #436), when it holds `tab`'s graph. Returns whether it
    /// was sent: false with no surface (headless tests, a database whose graph
    /// was never drawn) or when the surface holds another tab's graph.
    pub(in crate::shell) fn focus_graph_node(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        node: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.surfaces.tab_of(id) != Some(tab) {
            return false;
        }
        let Some(surface) = self.surfaces.get(id).cloned() else {
            return false;
        };
        let node = node.to_owned();
        surface.update(cx, |surface, _| surface.focus(node));
        true
    }

    /// What a database's graph page reports, for the tab whose graph the
    /// surface holds. See [`Self::handle_page_event`].
    fn on_page_event(&mut self, id: DatabaseId, event: &FromPage, cx: &mut Context<Self>) {
        let Some(held) = self.surfaces.by_database.get_mut(&id) else {
            return;
        };
        let tab = held.tab;
        if matches!(event, FromPage::Ready { .. }) {
            // Initial load or a page reload sends its own snapshot.
            held.viewports
                .shown(tab, held.surface.read(cx).graph_request());
        }
        note_viewport(&mut held.viewports, event);
        // A native web view can handle input without GPUI seeing a click.
        if self.route.workspace().active_id() == Some(id)
            && matches!(
                event,
                FromPage::SelectionChanged { .. }
                    | FromPage::NodesMoved { .. }
                    | FromPage::NodeDoubleClick { .. }
                    | FromPage::Viewport { .. }
            )
        {
            self.edit_activity(cx);
        }
        self.handle_page_event(id, tab, event, cx);
    }

    /// What the graph page of `tab` reports: a selection becomes that
    /// database's selection, for the inspector, and is recorded in the model of
    /// `tab`, as are moved nodes, so a reload keeps both. On the Query graph
    /// (issue #33) a double click on a node expands it, the pointer resting on
    /// an element shows its tip, and moved nodes keep their place when hidden
    /// and shown again.
    pub(super) fn handle_page_event(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        event: &FromPage,
        cx: &mut Context<Self>,
    ) {
        match event {
            FromPage::SelectionChanged { selection, .. } => {
                self.record_page_selection(id, tab, selection.clone(), cx);
            }
            FromPage::NodesMoved { positions, .. } => {
                if let Some(model) = self
                    .route
                    .workspace_mut()
                    .get_mut(id)
                    .and_then(|db| db.graph_mut(tab))
                {
                    model.record_moves(positions);
                }
                if tab == DatabaseTab::Query {
                    self.record_query_pins(id, positions);
                }
            }
            FromPage::NodeDoubleClick { id: node, .. } => {
                if self.edits.stage(id).is_none() {
                    self.on_node_double_click(id, tab, node, cx);
                }
            }
            FromPage::Hover { target, at } => {
                self.on_graph_hover(id, tab, target.as_ref(), *at, cx);
            }
            _ => {}
        }
    }

    /// A selection made on the graph page of `tab`: every element it stands
    /// for becomes database `id`'s selection ([`selected_from_page`]: on the
    /// Overview's schema graph a node is a label), and the model of `tab`
    /// records it.
    pub(super) fn record_page_selection(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        selection: Selection,
        cx: &mut Context<Self>,
    ) {
        if tab == DatabaseTab::Ontology {
            self.ontology_page_selection(id, selection, cx);
            return;
        }
        let Some(db) = self.route.workspace_mut().get_mut(id) else {
            return;
        };
        let selected = db
            .graph(tab)
            .map(|model| selected_from_page(tab, &selection, model))
            .unwrap_or_default();
        db.select_many(selected);
        if let Some(model) = db.graph_mut(tab) {
            model.record_selection(selection);
        }
        cx.notify();
    }
}

/// The actions that move between open databases and close one. Each changes
/// only what the window shows, or drops a session the app opened, so none maps
/// to a Relate command. None has a shortcut yet (the shortcut map is issue #36).
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Database;
    use MapsTo::AppOnly;

    r.register(ActionEntry::new::<CloseDatabase>(
        "database.close",
        "Close this database",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<NextDatabase>(
        "database.next",
        "Show the next open database",
        Database,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<PreviousDatabase>(
        "database.previous",
        "Show the previous open database",
        Database,
        AppOnly,
    ))?;
    Ok(())
}

/// A report can arrive while another tab holds the surface. Both reports
/// identify the graph the page actually showed, by its setGraph request.
fn note_viewport(viewports: &mut Viewports, event: &FromPage) {
    match event {
        FromPage::Viewport {
            set_graph,
            zoom,
            pan_x,
            pan_y,
        } => {
            viewports.record(
                *set_graph,
                Viewport {
                    zoom: *zoom,
                    pan_x: *pan_x,
                    pan_y: *pan_y,
                },
            );
        }
        FromPage::LayoutPositions {
            set_graph,
            positions,
        } => {
            viewports.record_positions(*set_graph, positions);
        }
        _ => {}
    }
}

/// The databases among `held` whose surface `drawn` does not hold: those whose
/// web view a frame left out, in `held`'s order.
fn left_out<Id: Copy + Eq + std::hash::Hash>(
    held: impl IntoIterator<Item = Id>,
    drawn: &HashSet<Id>,
) -> Vec<Id> {
    held.into_iter().filter(|id| !drawn.contains(id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoomed_and_panned_query_restores_its_layout_after_overview() {
        use DatabaseTab::{Overview, Query};
        use relatitor_core::graph::NodePosition;

        let model = crate::graph::page::sample_graph();
        let positions: Vec<_> = model
            .nodes()
            .iter()
            .enumerate()
            .map(|(i, n)| NodePosition {
                id: n.id.clone(),
                x: i as f64 * 30.,
                y: -50.,
            })
            .collect();
        let mut v = Viewports::default();
        v.shown(Query, 1);
        note_viewport(
            &mut v,
            &FromPage::LayoutPositions {
                set_graph: 1,
                positions: positions.clone(),
            },
        );
        v.shown(Overview, 11);
        // Query's last pan was still waiting when the page got the next graph.
        note_viewport(
            &mut v,
            &FromPage::Viewport {
                set_graph: 1,
                zoom: 2.5,
                pan_x: 75.,
                pan_y: -50.,
            },
        );
        assert_eq!(v.get(Overview), None);
        let (viewport, layout) = v.restore(Query, &model).unwrap();
        assert_eq!(
            viewport,
            Viewport {
                zoom: 2.5,
                pan_x: 75.,
                pan_y: -50.
            }
        );
        assert_eq!(layout, positions);
        let snapshot = model.snapshot_with_layout(Layout::default(), layout);
        let crate::graph::bridge::ToPage::SetGraph {
            positions: sent,
            nodes,
            ..
        } = snapshot
        else {
            panic!("a tab switch must send a graph");
        };
        assert_eq!(sent, positions);
        assert_eq!(nodes, model.nodes());
    }

    #[test]
    fn guard_quit_suspends_child_hosts_only_during_the_overlay() {
        let mut surfaces = GraphSurfaces::new(SurfacePolicy::Never);
        surfaces.begin_frame(true);
        assert_eq!(
            surfaces.child_hosts_suspended,
            cfg!(any(target_os = "windows", target_os = "linux"))
        );
        surfaces.begin_frame(false);
        assert!(!surfaces.child_hosts_suspended);
    }

    #[test]
    fn a_frame_leaves_out_every_surface_it_did_not_draw() {
        let drawn = HashSet::from([2]);
        assert_eq!(left_out([1, 2, 3], &drawn), [1, 3]);
        assert_eq!(left_out([1, 2, 3], &HashSet::new()), [1, 2, 3]);
        assert!(left_out([2], &drawn).is_empty());
        assert!(left_out([], &drawn).is_empty());
    }
}
