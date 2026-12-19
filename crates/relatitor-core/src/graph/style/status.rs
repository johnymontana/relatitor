//! Colouring a composed graph by `rt_status` ([`provenance::Status`]): one
//! colour role per status, and the legend that counts them.

use std::collections::HashMap;

use super::Legend;
use crate::graph::model::{GraphModel, GraphNode, LABEL_SLOTS};
use crate::graph::provenance::{self, STATUS, Status};
use crate::graph::result_view::LegendChip;
use crate::result;

/// How the Query graph is coloured: by status or by label, or `Auto`, by
/// status when the database is composed ([`Colouring::resolve`]). The
/// session's choice, never saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Colouring {
    #[default]
    Auto,
    Status,
    Labels,
}

impl Colouring {
    /// `Status` or `Labels`: the choice, or for `Auto` status when the
    /// database is `composed` ([`provenance::is_composed`] of its catalog).
    pub fn resolve(self, composed: bool) -> Self {
        match self {
            Self::Auto if composed => Self::Status,
            Self::Auto => Self::Labels,
            chosen => chosen,
        }
    }
}

impl Status {
    /// The label colour slot, in the graph's numbering: the theme's green,
    /// blue and red, so the mapping is the same in both themes.
    pub fn slot(self) -> u32 {
        match self {
            Self::Agreed => 3,
            Self::Added => 6,
            Self::Contradicted => 7,
        }
    }
}

/// One legend entry of a graph coloured by status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusChip {
    pub status: Status,
    pub count: usize,
}

/// Colours every node of `model` by its `rt_status`, and returns each
/// node's status in the model's order. A node with no status, or one that
/// cannot be read, is None and draws in the neutral; the legend counts it as
/// unknown ([`status_legend`]).
pub fn apply_status(model: &mut GraphModel, graph: &result::Graph) -> Vec<Option<Status>> {
    let by_id: HashMap<String, &result::Node> =
        graph.nodes.iter().map(|n| (n.id.to_string(), n)).collect();
    let statuses: Vec<Option<Status>> = model
        .nodes()
        .iter()
        .map(|drawn| {
            let value = by_id.get(&drawn.id)?.properties.get(STATUS)?;
            provenance::status_of(value).ok()
        })
        .collect();
    let recoloured: Vec<GraphNode> = model
        .nodes()
        .iter()
        .zip(&statuses)
        .filter_map(|(drawn, status)| {
            let slot = status.map_or(LABEL_SLOTS, Status::slot);
            (slot != drawn.slot || drawn.amount.is_some()).then(|| GraphNode {
                slot,
                amount: None,
                ..drawn.clone()
            })
        })
        .collect();
    model
        .update(recoloured, vec![])
        .expect("nodes read from the model are in it");
    statuses
}

/// The legend of a graph coloured by status: the three words with how many
/// nodes have each, how many have none known, and `labels`, the chips of the
/// labels in view.
pub fn status_legend(labels: Vec<LegendChip>, statuses: &[Option<Status>]) -> Legend {
    Legend::Status {
        statuses: Status::ALL
            .into_iter()
            .map(|status| StatusChip {
                status,
                count: statuses.iter().filter(|s| **s == Some(status)).count(),
            })
            .collect(),
        unknown: statuses.iter().filter(|s| s.is_none()).count(),
        labels,
    }
}

/// Counts `nodes` under their first label's chip, adding a chip for a label
/// not in `labels`.
pub(super) fn count_labels(labels: &mut Vec<LegendChip>, nodes: &[GraphNode]) {
    for node in nodes {
        let Some(label) = node.labels.first() else {
            continue;
        };
        match labels.iter_mut().find(|c| c.label == *label) {
            Some(chip) => chip.count += 1,
            None => labels.push(LegendChip {
                label: label.clone(),
                slot: node.slot,
                count: 1,
            }),
        }
    }
}
