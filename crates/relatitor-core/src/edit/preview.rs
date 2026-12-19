//! The Query graph is an immutable result plus exploration plus a reversible
//! stage projection. Nothing in this projection changes the result (#70).
use std::collections::{BTreeMap, BTreeSet};

use super::{
    Change, ElementId, Stage, Target, TempId,
    canvas::{graph_id, parse_id},
};
use crate::graph::{
    DEFAULT_NODE_SIZE, GraphModel, GraphNode, GraphRelationship, LABEL_SLOTS, Point,
    explore::{Exploration, before_visibility, keep_hidden_chips},
    result_view::{ResultGraph, truncate_caption},
};
use crate::result::{self, Value, group_thousands};
use crate::settings::DatabasePreferences;

#[derive(Default)]
struct Marks {
    pending: BTreeSet<String>,
    removed: BTreeSet<String>,
    names: BTreeMap<String, String>,
}

impl Marks {
    fn caption(&self, id: &str, caption: &str) -> Option<String> {
        let text = if caption.is_empty() { id } else { caption };
        if self.removed.contains(id) {
            let mut strike = String::from("Delete · ");
            for c in text.chars() {
                strike.push(c);
                strike.push('\u{336}');
            }
            Some(strike)
        } else if self.pending.contains(id) {
            let name = self.names.get(id).map_or(text, String::as_str);
            Some(format!("Pending · {name}"))
        } else {
            None
        }
    }
}

/// Count the whole projection before a label eye or Remove from view
/// hides any elements. The toolbar counts what remains after those filters.
/// `composed` is as for [`crate::graph::explore::explored_graph`].
pub fn projected_graph(
    base: &result::Graph,
    exploration: &Exploration,
    prefs: Option<&DatabasePreferences>,
    composed: bool,
    stage: &Stage,
    positions: &BTreeMap<TempId, Point>,
) -> (ResultGraph, String) {
    let mut graph = before_visibility(base, exploration, prefs, composed);
    let before = graph.model.nodes().len();
    let pending = project(stage, positions, &mut graph.model);
    let appended = before..graph.model.nodes().len();
    graph
        .legend
        .include_unstyled_nodes(&mut graph.model, appended);
    keep_hidden_chips(&mut graph.legend, exploration.hidden_labels(), prefs);
    (graph, pending)
}

/// Group by the same first label as the legend, then by relationship type.
/// A stored deletion remains drawn struck through. Creating and deleting
/// the same temporary element has no net effect.
fn deltas<'a>(
    items: impl Iterator<Item = (&'a str, &'a str)>,
    removed: &BTreeSet<String>,
) -> Vec<String> {
    let mut counts = BTreeMap::new();
    for (id, name) in items {
        let sign = match (
            matches!(parse_id(id), Ok(ElementId::Temporary(_))),
            removed.contains(id),
        ) {
            (true, false) => "+",
            (false, true) => "−",
            _ => continue,
        };
        *counts.entry((sign, name)).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .map(|((sign, name), count)| format!("{sign}{} {name}", group_thousands(count)))
        .collect()
}

/// Project over a fresh copy of the committed view each time. Updating the
/// model with this projection is the same operation as an expansion or a
/// style change. Removing the stage therefore restores the original text,
/// ids, labels, sizes and widths without a compensating database read.
/// Returns signed counts of additions and deletions in this graph.
pub fn project(
    stage: &Stage,
    positions: &BTreeMap<TempId, Point>,
    model: &mut GraphModel,
) -> String {
    if stage.is_empty() {
        return String::new();
    }
    let (mut projection, detached) = Projection::collect(stage, positions);
    projection.insert_creations(model);
    projection.mark_detached_edges(model, &detached);
    projection.apply_captions(model);
    projection.summary(model)
}

#[derive(Default)]
struct Projection {
    nodes: Marks,
    edges: Marks,
    created: Vec<GraphNode>,
    connected: Vec<GraphRelationship>,
}

impl Projection {
    fn collect(stage: &Stage, positions: &BTreeMap<TempId, Point>) -> (Self, BTreeSet<String>) {
        let mut detached = BTreeSet::new();
        let mut projection = Self::default();
        for change in stage.changes() {
            match change {
                Change::CreateNode {
                    temporary,
                    labels,
                    properties,
                } => {
                    let id = graph_id(ElementId::Temporary(*temporary));
                    let name = ["name", "title", "caption"]
                        .iter()
                        .find_map(|key| match properties.get(*key) {
                            Some(Value::String(s)) => Some(s.as_str()),
                            _ => None,
                        })
                        .or_else(|| labels.first().map(String::as_str))
                        .unwrap_or("Node");
                    projection.nodes.pending.insert(id.clone());
                    projection.created.push(GraphNode {
                        id,
                        labels: labels.clone(),
                        caption: truncate_caption(name, 48),
                        slot: LABEL_SLOTS,
                        size: DEFAULT_NODE_SIZE,
                        pinned: positions.get(temporary).copied(),
                        amount: None,
                    });
                }
                Change::CreateRelationship {
                    temporary,
                    start,
                    end,
                    kind,
                    ..
                } => {
                    let id = graph_id(ElementId::Temporary(*temporary));
                    projection.edges.pending.insert(id.clone());
                    projection.connected.push(GraphRelationship {
                        id,
                        from: graph_id(*start),
                        to: graph_id(*end),
                        rel_type: kind.clone(),
                        caption: kind.clone(),
                        width: 2.,
                    });
                }
                Change::DeleteNode { id, detach } => {
                    if *detach {
                        detached.insert(graph_id(*id));
                    }
                    projection.nodes.removed.insert(graph_id(*id));
                }
                Change::DeleteRelationship { id } => {
                    projection.edges.removed.insert(graph_id(*id));
                }
                Change::AddLabel { id, .. } | Change::RemoveLabel { id, .. } => {
                    projection.nodes.pending.insert(graph_id(*id));
                }
                Change::SetProperty { target, .. } | Change::RemoveProperty { target, .. } => {
                    match target {
                        Target::Node(id) => {
                            projection.nodes.pending.insert(graph_id(*id));
                            if let Change::SetProperty {
                                key,
                                value: Value::String(text),
                                ..
                            } = change
                                && matches!(key.as_str(), "name" | "title" | "caption")
                            {
                                projection
                                    .nodes
                                    .names
                                    .insert(graph_id(*id), truncate_caption(text, 48));
                            }
                        }
                        Target::Relationship(id) => {
                            projection.edges.pending.insert(graph_id(*id));
                        }
                    }
                }
            }
        }
        (projection, detached)
    }

    fn insert_creations(&mut self, model: &mut GraphModel) {
        // An edge can still be staged after a different query hid an endpoint.
        // Only draw it while both ends are in this view.
        if !self.created.is_empty() {
            for node in &mut self.created {
                node.slot = model.slots_mut().slot_for(&node.labels);
            }
            model
                .add(std::mem::take(&mut self.created), Vec::new())
                .expect("temporary ids are unique");
        }
        self.connected
            .retain(|r| model.node(&r.from).is_some() && model.node(&r.to).is_some());
        if !self.connected.is_empty() {
            model
                .add(Vec::new(), std::mem::take(&mut self.connected))
                .expect("both endpoints are visible");
        }
    }

    fn mark_detached_edges(&mut self, model: &GraphModel, detached: &BTreeSet<String>) {
        // A self-loop, an edge between two detached nodes or an explicit
        // delete of the same edge still removes just one relationship.
        if !detached.is_empty() {
            for edge in model.relationships() {
                if detached.contains(&edge.from) || detached.contains(&edge.to) {
                    self.edges.removed.insert(edge.id.clone());
                }
            }
        }
    }

    fn summary(&self, model: &GraphModel) -> String {
        let mut pending = deltas(
            model.nodes().iter().map(|n| {
                (
                    n.id.as_str(),
                    n.labels.first().map_or("unlabelled", String::as_str),
                )
            }),
            &self.nodes.removed,
        );
        pending.extend(deltas(
            model
                .relationships()
                .iter()
                .map(|r| (r.id.as_str(), r.rel_type.as_str())),
            &self.edges.removed,
        ));
        pending.join(" · ")
    }

    fn apply_captions(&self, model: &mut GraphModel) {
        let changed_nodes = model
            .nodes()
            .iter()
            .filter_map(|node| {
                self.nodes
                    .caption(&node.id, &node.caption)
                    .map(|caption| GraphNode {
                        caption,
                        ..node.clone()
                    })
            })
            .collect();
        let changed_edges = model
            .relationships()
            .iter()
            .filter_map(|edge| {
                self.edges
                    .caption(&edge.id, &edge.caption)
                    .map(|caption| GraphRelationship {
                        caption,
                        ..edge.clone()
                    })
            })
            .collect();
        model
            .update(changed_nodes, changed_edges)
            .expect("only visible elements were marked");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::canvas::{Connection, ConnectionDraft, propose_connection, propose_delete};
    use crate::graph::Selection;

    fn result() -> GraphModel {
        let mut graph = GraphModel::new();
        graph
            .add(
                ["1", "2"]
                    .map(|id| GraphNode {
                        id: id.into(),
                        caption: format!("Person {id}"),
                        labels: vec!["Person".into()],
                        slot: 0,
                        size: 25.,
                        amount: None,
                        pinned: Some(Point { x: 20., y: 10. }),
                    })
                    .to_vec(),
                Vec::new(),
            )
            .unwrap();
        graph
    }

    #[test]
    fn detach_marks_each_present_edge_once_and_ignores_a_missing_endpoint() {
        let mut model = result();
        let edge = |id: &str, to: &str| GraphRelationship {
            id: id.into(),
            from: "1".into(),
            to: to.into(),
            rel_type: "KNOWS".into(),
            caption: "KNOWS".into(),
            width: 2.,
        };
        model
            .add(vec![], vec![edge("10", "1"), edge("11", "2")])
            .unwrap();
        let mut stage = Stage::new();
        stage.push(Change::DeleteRelationship {
            id: ElementId::Stored(10),
        });
        stage.push(Change::DeleteNode {
            id: ElementId::Stored(1),
            detach: true,
        });
        stage.create_relationship(
            ElementId::Stored(1),
            ElementId::Stored(2),
            "PENDING".into(),
            Default::default(),
        );
        stage.create_relationship(
            ElementId::Stored(2),
            ElementId::Stored(3),
            "MISSING".into(),
            Default::default(),
        );

        let summary = project(&stage, &BTreeMap::new(), &mut model);
        assert_eq!(summary, "−1 Person · −2 KNOWS");
        assert_eq!(model.relationships().len(), 3);
        for edge in model.relationships() {
            assert!(edge.caption.starts_with("Delete · "));
        }
    }

    #[test]
    fn draw_and_discard_restore_the_exact_graph() {
        let base = result();
        let mut stage = propose_connection(
            &Stage::new(),
            &base,
            &Connection::Existing(["1".into(), "2".into()]),
            &ConnectionDraft {
                kind: "KNOWS".into(),
                properties: "{}".into(),
                node: None,
            },
        )
        .unwrap()
        .stage;
        assert_eq!(stage.len(), 1);
        let mut view = base.clone();
        project(&stage, &BTreeMap::new(), &mut view);
        assert_eq!(view.relationships().len(), 1);
        assert_eq!(view.relationships()[0].caption, "Pending · KNOWS");
        assert!(base.relationships().is_empty());
        stage.clear();
        let mut restored = base.clone();
        project(&stage, &BTreeMap::new(), &mut restored);
        assert_eq!(restored.snapshot(), base.snapshot());
        let stage = propose_delete(&stage, &base, &Selection::of_nodes(["2"]))
            .unwrap()
            .stage;
        project(&stage, &BTreeMap::new(), &mut restored);
        assert!(restored.node("2").unwrap().caption.contains('\u{336}'));
        assert_eq!(restored.node("1"), base.node("1"));
    }
}
