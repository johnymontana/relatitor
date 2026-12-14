//! The viewport and settled layout of each graph tab (issues #165 and #408).
//!
//! Each open database owns one surface and one record, kept in memory only
//! (ADR-0047). Reports carry the request id of the setGraph the page was
//! showing. A late report still reaches the tab being left, but cannot
//! overwrite a replacement graph, even one with exactly the same node ids.

use std::collections::HashMap;

use super::DatabaseTab;
use crate::graph::{GraphModel, NodePosition, Point};

/// The page's zoom and pan: NVL's scale (1 is its natural size) and the point, in
/// layout coordinates, shown at the centre of the graph view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

impl Viewport {
    /// Whether the page could be given this viewport: every number finite and the
    /// zoom above zero.
    pub fn is_usable(&self) -> bool {
        self.zoom.is_finite() && self.zoom > 0. && self.pan_x.is_finite() && self.pan_y.is_finite()
    }
}

#[derive(Debug, Default, Clone)]
struct TabView {
    set_graph: u64,
    viewport: Option<Viewport>,
    positions: HashMap<String, Point>,
}

/// One record per open database. See the module documentation.
#[derive(Debug, Default, Clone)]
pub struct Viewports {
    by_tab: HashMap<DatabaseTab, TabView>,
}

impl Viewports {
    /// Bind the tab to its latest setGraph request. Keep its view when
    /// returning to it, even if the user immediately switches away again.
    pub fn shown(&mut self, tab: DatabaseTab, set_graph: u64) {
        self.by_tab.entry(tab).or_default().set_graph = set_graph;
    }

    fn reported(&mut self, set_graph: u64) -> Option<&mut TabView> {
        self.by_tab.values_mut().find(|v| v.set_graph == set_graph)
    }

    /// Record zoom and pan only for a graph we still hold.
    pub fn record(&mut self, set_graph: u64, viewport: Viewport) {
        if viewport.is_usable()
            && let Some(view) = self.reported(set_graph)
        {
            view.viewport = Some(viewport);
        }
    }

    /// A settled layout never creates a pin. The model remains the source of
    /// truth for user moves, including a drag after the layout settled.
    pub fn record_positions(&mut self, set_graph: u64, positions: &[NodePosition]) {
        let Some(view) = self.reported(set_graph) else {
            return;
        };
        let mut points = HashMap::with_capacity(positions.len());
        for p in positions {
            if !p.x.is_finite()
                || !p.y.is_finite()
                || points
                    .insert(p.id.clone(), Point { x: p.x, y: p.y })
                    .is_some()
            {
                return;
            }
        }
        view.positions = points;
    }

    /// The viewport last reported for the tab.
    pub fn get(&self, tab: DatabaseTab) -> Option<Viewport> {
        self.by_tab.get(&tab)?.viewport
    }

    /// Return the viewport with positions for exactly the current nodes.
    /// Additions or removals can change the model without a new setGraph.
    /// Fit afresh if the layout is missing or no longer matches.
    pub fn restore(
        &self,
        tab: DatabaseTab,
        model: &GraphModel,
    ) -> Option<(Viewport, Vec<NodePosition>)> {
        let view = self.by_tab.get(&tab)?;
        let viewport = view.viewport?;
        if view.positions.is_empty() || view.positions.len() != model.nodes().len() {
            return None;
        }
        let mut positions = Vec::with_capacity(view.positions.len());
        for node in model.nodes() {
            let point = node.pinned.unwrap_or(*view.positions.get(&node.id)?);
            positions.push(NodePosition {
                id: node.id.clone(),
                x: point.x,
                y: point.y,
            });
        }
        Some((viewport, positions))
    }

    /// Forget a replaced graph whether or not its tab currently shows.
    pub fn forget(&mut self, tab: DatabaseTab) {
        self.by_tab.remove(&tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DatabaseTab::{Explore, Overview, Query};

    fn at(zoom: f64) -> Viewport {
        Viewport {
            zoom,
            pan_x: zoom * 10.,
            pan_y: -zoom,
        }
    }

    fn positions() -> Vec<NodePosition> {
        vec![
            NodePosition {
                id: "a".into(),
                x: 42.5,
                y: -2.,
            },
            NodePosition {
                id: "b".into(),
                x: -90.,
                y: 3.25,
            },
        ]
    }

    fn graph() -> GraphModel {
        use crate::graph::GraphNode;
        let nodes = positions()
            .into_iter()
            .map(|p| GraphNode {
                id: p.id,
                labels: vec![],
                caption: String::new(),
                slot: 0,
                size: 25.,
                pinned: None,
                amount: None,
            })
            .collect();
        let mut graph = GraphModel::new();
        graph.add(nodes, vec![]).unwrap();
        graph
    }

    #[test]
    fn reports_follow_the_graph_across_quick_switches_and_databases() {
        let mut v = Viewports::default();
        v.shown(Query, 1);
        v.record(1, at(0.8));
        v.shown(Overview, 3);
        v.shown(Explore, 5);
        // A late report for the tab being left, in a different node order.
        let mut layout = positions();
        layout.reverse();
        v.record_positions(1, &layout);
        v.record(1, at(2.5));
        v.record(3, at(0.5));
        v.record(5, at(3.));
        assert_eq!(v.restore(Query, &graph()), Some((at(2.5), positions())));
        assert_eq!(v.get(Overview), Some(at(0.5)));
        assert_eq!(v.get(Explore), Some(at(3.)));
        assert!(v.restore(Overview, &graph()).is_none());

        let mut other = Viewports::default();
        other.shown(Query, 1);
        other.record(1, at(4.));
        assert!(other.restore(Query, &graph()).is_none());
        assert_eq!(v.get(Query), Some(at(2.5)));
    }

    #[test]
    fn a_replaced_graph_ignores_old_reports_even_with_the_same_nodes() {
        let mut v = Viewports::default();
        v.shown(Query, 1);
        v.record(1, at(2.));
        v.record_positions(1, &positions());
        v.shown(Overview, 3);
        v.record(3, at(0.5));
        v.forget(Query);
        v.record(1, at(2.5));
        assert!(v.get(Query).is_none());
        v.shown(Query, 6);
        v.record(1, at(4.));
        assert!(v.get(Query).is_none());
        v.record(6, at(1.));
        v.record_positions(1, &positions());
        assert!(v.restore(Query, &graph()).is_none());
        assert_eq!(v.get(Overview), Some(at(0.5)));
    }

    #[test]
    fn a_later_drag_takes_precedence_without_pinning_other_nodes() {
        let mut v = Viewports::default();
        let mut model = graph();
        v.shown(Query, 1);
        v.record(1, at(2.));
        v.record_positions(1, &positions());
        let mut moved = positions();
        moved[0].x += 20.;
        model.record_moves(&moved[..1]);
        v.shown(Query, 10);
        let (viewport, restored) = v.restore(Query, &model).unwrap();
        assert_eq!((viewport, restored), (at(2.), moved));
        assert_eq!(model.unpin_all(), ["a"]);
    }

    #[test]
    fn missing_duplicate_unknown_or_invalid_positions_never_restore() {
        let mut v = Viewports::default();
        let mut model = graph();
        v.shown(Query, 1);
        v.record(1, at(2.));
        let mut entries = positions();
        v.record_positions(1, &entries[..1]);
        assert!(v.restore(Query, &model).is_none());
        entries[1].id = "a".into();
        v.record_positions(1, &entries);
        assert!(v.restore(Query, &model).is_none());
        entries[1].id = "z".into();
        v.record_positions(1, &entries);
        assert!(v.restore(Query, &model).is_none());
        entries[1].id = "b".into();
        entries[1].y = f64::NAN;
        v.record_positions(1, &entries);
        assert!(v.restore(Query, &model).is_none());
        v.record_positions(1, &positions());
        model.remove(&["a".into()], &[]);
        assert!(v.restore(Query, &model).is_none());
    }

    #[test]
    fn a_viewport_the_page_could_not_be_given_is_refused() {
        let mut v = Viewports::default();
        v.shown(Query, 1);
        v.record(1, at(2.));
        for bad in [
            at(0.),
            at(-1.),
            at(f64::NAN),
            at(f64::INFINITY),
            Viewport {
                zoom: 1.,
                pan_x: f64::NAN,
                pan_y: 0.,
            },
            Viewport {
                zoom: 1.,
                pan_x: 0.,
                pan_y: f64::NEG_INFINITY,
            },
        ] {
            v.record(1, bad);
            assert_eq!(v.get(Query), Some(at(2.)), "{bad:?}");
        }
    }
}
