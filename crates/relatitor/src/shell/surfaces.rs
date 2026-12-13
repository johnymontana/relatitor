//! One graph surface per open database (ADR-0047).
//!
//! A database's surface is made the first time one of its tabs has a graph to
//! show ([`DatabaseTab::shows_graph`]: the Overview's schema graph, the Query
//! result and the Explore Graph lens, which draws only while that lens shows,
//! `OpenDatabase::draws_graph`) and kept while the user moves between tabs
//! and databases, so each web view keeps its own viewport and layout. Only the
//! database showing has its surface rendered. On macOS GPUI hides the others'
//! web views. On Windows the web view is a child window GPUI knows nothing of,
//! so each frame the shell records which surface it drew and tells the others
//! ([`GraphSurfaces::end_frame`]), and they hide their child windows.
//! When the tab changes, the surface is reloaded from that tab's model in the
//! workspace, which Rust owns (ADR-0009), and given back the zoom and pan the
//! page last reported for that tab ([`Viewports`], issue #165), kept in memory
//! only. Closing the database drops its surface.
//!
//! A folder or `.rl` file dropped on a surface's web view never reaches the
//! window's own drop target, since the web view is a native view above it. The
//! surface reports it as [`DroppedPaths`], and it opens as a drop on the window
//! does (issue #181).
//!
//! Headless tests and Windows and Linux CI make no surface
//! ([`SurfacePolicy::Never`]). On Linux a surface draws its labelled
//! placeholder (ADR-0050).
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
    /// The zoom and pan each tab's graph was last left with (issue #165).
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
}

impl GraphSurfaces {
    pub fn new(policy: SurfacePolicy) -> Self {
        Self {
            policy,
            by_database: HashMap::new(),
            drawn: RefCell::default(),
        }
    }

    /// The shell starts building a frame: no surface is drawn in it yet.
    pub fn begin_frame(&self) {
        self.drawn.borrow_mut().clear();
    }

    /// The frame being built draws the surface of `id`.
    pub fn mark_drawn(&self, id: DatabaseId) {
        self.drawn.borrow_mut().insert(id);
    }

    /// The shell has built its frame: every surface it left out is told so
    /// ([`GraphSurface::not_drawn`]). On macOS GPUI hides those web views
    /// itself; on Windows nothing else would hide the child window.
    pub fn end_frame(&self, cx: &mut gpui::App) {
        let left = left_out(self.by_database.keys().copied(), &self.drawn.borrow());
        for id in left {
            if let Some(held) = self.by_database.get(&id) {
                held.surface.update(cx, |surface, _| surface.not_drawn());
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
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Entity<GraphSurface>> {
        if let Some(held) = self.by_database.get_mut(&id) {
            if held.tab != tab {
                let from = std::mem::replace(&mut held.tab, tab);
                let model = model.clone();
                // The tab comes back with the zoom and pan it was left with, shown
                // where the page would have fitted its graph (issue #165).
                let viewport = held.viewports.get(tab);
                // Each tab sets its own layout; a tab that sets none (the
                // Overview's schema graph) gets the default, never another
                // tab's (issue #33).
                let set_graph = held.surface.update(cx, |surface, _| {
                    let set_graph = surface.set_graph(model);
                    if surface.layout() != Layout::default() {
                        surface.set_layout(Layout::default());
                    }
                    if let Some(viewport) = viewport {
                        surface.set_viewport(viewport);
                    }
                    set_graph
                });
                held.viewports.switched(from, set_graph);
            }
            return Some(held.surface.clone());
        }
        if self.policy == SurfacePolicy::Never {
            return None;
        }
        let model = model.clone();
        let surface = cx.new(|cx| GraphSurface::new(SurfaceOptions::default(), model, window, cx));
        let page = cx.subscribe(&surface, move |shell, _, event: &FromPage, cx| {
            shell.on_page_event(id, event, cx);
        });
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

    /// Sends `model` to the surface of `id` if it is showing `tab`'s graph. When
    /// it is showing another tab's, `tab`'s viewport is forgotten: its graph has
    /// changed, so it is fitted when the tab shows again.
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
        if held.tab == tab {
            let model = model.clone();
            held.surface
                .update(cx, |surface, _| surface.set_graph(model));
        } else {
            held.viewports.forget(tab);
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
        note_viewport(&mut held.viewports, tab, event);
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
                self.on_node_double_click(id, tab, node, cx);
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

/// What a page message means for the viewports of a surface that holds
/// `showing`'s graph (issue #165): a reported viewport is recorded, an
/// acknowledgement may end a tab switch, and a page that loads again ends every
/// switch it had not acknowledged.
fn note_viewport(viewports: &mut Viewports, showing: DatabaseTab, event: &FromPage) {
    match event {
        FromPage::Viewport { zoom, pan_x, pan_y } => {
            viewports.record(
                showing,
                Viewport {
                    zoom: *zoom,
                    pan_x: *pan_x,
                    pan_y: *pan_y,
                },
            );
        }
        FromPage::Ack {
            req_id: Some(req_id),
            ..
        } => viewports.acked(*req_id),
        FromPage::Ready { .. } => viewports.reloaded(),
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

    fn report(zoom: f64) -> FromPage {
        FromPage::Viewport {
            zoom,
            pan_x: zoom * 3.,
            pan_y: -zoom,
        }
    }

    fn ack(req_id: u64) -> FromPage {
        FromPage::Ack {
            cmd: "setGraph".into(),
            req_id: Some(req_id),
            ok: true,
            detail: serde_json::Value::Null,
        }
    }

    fn zoom_of(viewports: &Viewports, tab: DatabaseTab) -> Option<f64> {
        viewports.get(tab).map(|v| v.zoom)
    }

    #[test]
    fn a_tab_switched_away_from_and_back_gets_its_zoom_back() {
        use DatabaseTab::{Overview, Query};
        let mut v = Viewports::default();
        // The Query graph is fitted, then zoomed.
        note_viewport(&mut v, Query, &report(0.8));
        note_viewport(&mut v, Query, &report(2.5));
        // Switch to the Overview: it has no viewport yet, so it is fitted.
        assert_eq!(v.get(Overview), None);
        v.switched(Query, 11);
        // The page's late report of the Query zoom, sent before it ran the
        // setGraph, stays with the Query tab.
        note_viewport(&mut v, Overview, &report(2.6));
        note_viewport(&mut v, Overview, &ack(11));
        // The Overview's fit.
        note_viewport(&mut v, Overview, &report(0.5));
        assert_eq!(zoom_of(&v, Overview), Some(0.5));
        // Back to Query: what get_or_create sends after the setGraph.
        assert_eq!(zoom_of(&v, Query), Some(2.6));
        v.switched(Overview, 14);
        note_viewport(&mut v, Query, &ack(14));
        note_viewport(&mut v, Query, &report(2.6));
        assert_eq!(zoom_of(&v, Overview), Some(0.5));
        assert_eq!(zoom_of(&v, Query), Some(2.6));
    }

    #[test]
    fn a_page_that_loads_again_ends_the_switch_it_never_acknowledged() {
        use DatabaseTab::{Overview, Query};
        let mut v = Viewports::default();
        v.switched(Query, 3);
        note_viewport(
            &mut v,
            Overview,
            &FromPage::Ready {
                version: relatitor_core::graph::bridge::BRIDGE_VERSION,
                width: 800.,
                height: 600.,
                webgl2: true,
                href: String::new(),
            },
        );
        note_viewport(&mut v, Overview, &report(1.5));
        assert_eq!(zoom_of(&v, Overview), Some(1.5));
        assert_eq!(zoom_of(&v, Query), None);
    }

    #[test]
    fn other_page_messages_leave_the_viewports_alone() {
        let mut v = Viewports::default();
        v.switched(DatabaseTab::Query, 5);
        note_viewport(
            &mut v,
            DatabaseTab::Overview,
            &FromPage::Ack {
                cmd: "fit".into(),
                req_id: None,
                ok: true,
                detail: serde_json::Value::Null,
            },
        );
        note_viewport(
            &mut v,
            DatabaseTab::Overview,
            &FromPage::Resized {
                width: 1.,
                height: 1.,
            },
        );
        // Still before the switch's acknowledgement.
        note_viewport(&mut v, DatabaseTab::Overview, &report(2.));
        assert_eq!(zoom_of(&v, DatabaseTab::Query), Some(2.));
        assert_eq!(zoom_of(&v, DatabaseTab::Overview), None);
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
