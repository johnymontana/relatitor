//! A reversible graph projection. Contributor indices refer to immutable
//! matching evidence, never to another source's local identifiers.
use super::matching::{Group, Report, Status};
use crate::graph::{GraphModel, LabelSlots};
use crate::result::Value;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub struct Item {
    pub id: String,
    pub kind: &'static str,
    pub group: usize,
    pub members: [Option<usize>; 2],
    pub caption: String,
    pub endpoints: Option<[String; 2]>,
}

pub struct Projection {
    pub model: GraphModel,
    pub items: Vec<Item>,
}

fn parts(group: &Group) -> Vec<[Option<usize>; 2]> {
    if matches!(group.status, Status::Unchanged | Status::Changed)
        && group.baseline.len() == 1
        && group.candidate.len() == 1
    {
        return vec![[Some(0), Some(0)]];
    }
    (0..group.baseline.len())
        .map(|i| [Some(i), None])
        .chain((0..group.candidate.len()).map(|i| [None, Some(i)]))
        .collect()
}

fn mark(item: [Option<usize>; 2], status: Status) -> &'static str {
    match (item, status) {
        ([Some(_), Some(_)], Status::Changed) => "Shared · conflict",
        ([Some(_), Some(_)], _) => "Shared",
        ([Some(_), _], Status::Ambiguous | Status::Unknown) => "Left · unresolved",
        (_, Status::Ambiguous | Status::Unknown) => "Right · unresolved",
        ([Some(_), _], _) => "Left only",
        _ => "Right only",
    }
}

pub fn project(report: &Report, visible: [bool; 2]) -> Result<Projection, String> {
    let mut model = GraphModel::new();
    // Allocate slots before filtering to keep label colours stable.
    *model.slots_mut() = LabelSlots::assign(
        report
            .nodes
            .iter()
            .flat_map(|g| g.baseline.iter().chain(&g.candidate))
            .filter_map(|m| {
                if let Value::Node(n) = &m.value {
                    n.labels.first().map(String::as_str)
                } else {
                    None
                }
            }),
    );
    let mut ids = BTreeMap::new();
    let mut nodes = vec![];
    let mut edges = vec![];
    let mut items = vec![];
    for (is_node, groups) in [(true, &report.nodes), (false, &report.relationships)] {
        let kind = if is_node { "node" } else { "relationship" };
        let mut serial = 0;
        for (group, g) in groups.iter().enumerate() {
            for members in parts(g) {
                serial += 1;
                let id = format!("{kind}-{serial}");
                let Some(side) = (0..2).find(|&s| visible[s] && members[s].is_some()) else {
                    continue;
                };
                let sources = [&g.baseline, &g.candidate];
                let record = &sources[side][members[side].unwrap()].value;
                let marker = mark(members, g.status);
                let (caption, endpoints) = match record {
                    Value::Node(n) if is_node => {
                        if nodes.len() >= 1000 {
                            return Err(
                                "Over 1,000 nodes. Narrow the query or hide a source.".into()
                            );
                        }
                        for (s, index) in members.iter().enumerate() {
                            if let Some(i) = index {
                                ids.insert((s, sources[s][*i].element.id), id.clone());
                            }
                        }
                        let mut node = model.node_from_result(n);
                        node.id.clone_from(&id);
                        node.caption = format!("{} · {marker}", node.caption);
                        let title = node.caption.clone();
                        nodes.push(node);
                        (title, None)
                    }
                    Value::Relationship(r) if !is_node => {
                        if edges.len() >= 2000 {
                            return Err(
                                "Over 2,000 relationships. Narrow the query or hide a source."
                                    .into(),
                            );
                        }
                        let endpoint = |local| {
                            ids.get(&(side, local)).cloned().ok_or(
                                "Missing endpoint. Return both nodes with each relationship.",
                            )
                        };
                        let mut edge = GraphModel::relationship_from_result(r);
                        edge.id.clone_from(&id);
                        edge.from = endpoint(r.start)?;
                        edge.to = endpoint(r.end)?;
                        edge.caption = format!("{} · {marker}", r.rel_type);
                        let result = (
                            edge.caption.clone(),
                            Some([edge.from.clone(), edge.to.clone()]),
                        );
                        edges.push(edge);
                        result
                    }
                    _ => return Err("Inconsistent graph member.".into()),
                };
                items.push(Item {
                    id,
                    kind,
                    group,
                    members,
                    caption,
                    endpoints,
                });
            }
        }
    }
    model
        .add(nodes, edges)
        .map_err(|_| "Invalid projected endpoints.")?;
    Ok(Projection { model, items })
}
