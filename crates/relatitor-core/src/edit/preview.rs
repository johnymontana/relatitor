//! The Query graph is an immutable result plus exploration plus a reversible
//! stage projection. Nothing in this projection changes the result (#70).
use std::collections::{BTreeMap, BTreeSet};

use super::{Change, ElementId, Stage, Target, TempId, canvas::graph_id};
use crate::graph::{
    DEFAULT_NODE_SIZE, GraphModel, GraphNode, GraphRelationship, Point,
    result_view::truncate_caption,
};
use crate::result::Value;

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

/// Project over a fresh copy of the committed view each time. Updating the
/// model with this projection is the same operation as an expansion or a
/// style change. Removing the stage therefore restores the original text,
/// ids, labels, sizes and widths without a compensating database read.
pub fn project(stage: &Stage, positions: &BTreeMap<TempId, Point>, model: &mut GraphModel) {
    if stage.is_empty() {
        return;
    }
    let mut nodes = Marks::default();
    let mut edges = Marks::default();
    let mut created = Vec::new();
    let mut connected = Vec::new();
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
                let slot = model.slots_mut().slot_for(labels);
                nodes.pending.insert(id.clone());
                created.push(GraphNode {
                    id,
                    labels: labels.clone(),
                    caption: truncate_caption(name, 48),
                    slot,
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
                edges.pending.insert(id.clone());
                connected.push(GraphRelationship {
                    id,
                    from: graph_id(*start),
                    to: graph_id(*end),
                    rel_type: kind.clone(),
                    caption: kind.clone(),
                    width: 2.,
                });
            }
            Change::DeleteNode { id, .. } => {
                nodes.removed.insert(graph_id(*id));
            }
            Change::DeleteRelationship { id } => {
                edges.removed.insert(graph_id(*id));
            }
            Change::AddLabel { id, .. } | Change::RemoveLabel { id, .. } => {
                nodes.pending.insert(graph_id(*id));
            }
            Change::SetProperty { target, .. } | Change::RemoveProperty { target, .. } => {
                match target {
                    Target::Node(id) => {
                        nodes.pending.insert(graph_id(*id));
                        if let Change::SetProperty {
                            key,
                            value: Value::String(text),
                            ..
                        } = change
                            && matches!(key.as_str(), "name" | "title" | "caption")
                        {
                            nodes
                                .names
                                .insert(graph_id(*id), truncate_caption(text, 48));
                        }
                    }
                    Target::Relationship(id) => {
                        edges.pending.insert(graph_id(*id));
                    }
                }
            }
        }
    }
    // An edge can still be staged after a different query hid an endpoint.
    // Only draw it while both ends are in this view.
    if !created.is_empty() {
        model
            .add(created, Vec::new())
            .expect("temporary ids are unique");
    }
    connected.retain(|r| model.node(&r.from).is_some() && model.node(&r.to).is_some());
    if !connected.is_empty() {
        model
            .add(Vec::new(), connected)
            .expect("both endpoints are visible");
    }
    let changed_nodes = model
        .nodes()
        .iter()
        .filter_map(|node| {
            nodes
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
            edges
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::canvas::{Gesture, propose};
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
    fn draw_and_discard_restore_the_exact_graph() {
        let base = result();
        let connect = Gesture::Connect {
            from: Some("1".into()),
            to: Some("2".into()),
        };
        let mut stage = propose(
            &Stage::new(),
            &base,
            &connect,
            &["KNOWS".into(), "{}".into()],
        )
        .unwrap();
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
        let del = Gesture::Delete(Selection::of_nodes(["2"]));
        let stage = propose(&stage, &base, &del, &[]).unwrap();
        project(&stage, &BTreeMap::new(), &mut restored);
        assert!(restored.node("2").unwrap().caption.contains('\u{336}'));
        assert_eq!(restored.node("1"), base.node("1"));
    }
}
