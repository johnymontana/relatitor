//! Inspector explanations for one composition. Use the IDs returned by the
//! temporary store, never a source ID or the position in a write batch. A
//! disputed set of targets is shared by all its edges, even on a large fanout.

use std::collections::HashMap;

use super::fields::FieldIndex;
use super::merge::{OutNode, OutRel};
use super::{Composed, Conflict, SOURCES};
use crate::result::{CAPTION_KEYS, Value, fold_text};

/// A link between two sources in a node's match history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchReason {
    /// Source letters in the order used by the explanation.
    pub left: String,
    pub right: String,
    pub reason: String,
}

/// One alternative in a single-target relationship conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The ID of the other endpoint in the composed database.
    pub id: i64,
    pub caption: String,
    /// The stores contributing this edge, not every store holding the node.
    pub sources: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetConflict {
    /// True for competing starts at the same end, false for competing ends
    /// at the same start.
    pub incoming: bool,
    pub targets: Vec<Target>,
}

#[derive(Default)]
pub(super) struct Explanations {
    matches: HashMap<i64, Vec<MatchReason>>,
    pub conflicts: HashMap<String, HashMap<(bool, i64), Group>>,
    pub fields: FieldIndex,
    pub review: Vec<Conflict>,
}

pub(super) struct Group {
    /// Sources of the constrained node, including those with no assignment.
    pub holders: u8,
    pub alternatives: TargetConflict,
}

impl Composed {
    /// Why these sources were joined in this snapshot.
    pub fn matches_for(&self, node: i64) -> &[MatchReason] {
        self.explanations
            .matches
            .get(&node)
            .map_or(&[], Vec::as_slice)
    }

    /// Look up both possible constrained ends of the selected relationship.
    pub fn target_conflicts(
        &self,
        start: i64,
        kind: &str,
        end: i64,
    ) -> impl Iterator<Item = &TargetConflict> + use<'_> {
        let groups = self.explanations.conflicts.get(kind);
        [(false, start), (true, end)]
            .into_iter()
            .filter_map(move |key| Some(&groups?.get(&key)?.alternatives))
    }
}

/// Positions in the merged graph, before the writer assigns local IDs.
pub(super) struct Dispute {
    pub kind: String,
    pub incoming: bool,
    pub anchor: usize,
    pub edges: Vec<usize>,
}

pub(super) struct Pending {
    pub matches: Vec<(usize, MatchReason)>,
    pub disputes: Vec<Dispute>,
}

impl Pending {
    pub fn bind(self, nodes: Vec<OutNode>, rels: Vec<OutRel>, ids: &[i64]) -> Explanations {
        let mut index = Explanations {
            review: super::conflicts::rows(&nodes, &rels, ids, &self.disputes),
            ..Explanations::default()
        };
        for (node, reason) in self.matches {
            index.matches.entry(ids[node]).or_default().push(reason);
        }
        for dispute in self.disputes {
            let incoming = dispute.incoming;
            let targets = dispute
                .edges
                .into_iter()
                .map(|i| {
                    let edge = &rels[i];
                    let other = if incoming { edge.start } else { edge.end };
                    let Value::List(sources) = &edge.props[SOURCES] else {
                        unreachable!("composed edges carry a list of source letters")
                    };
                    Target {
                        id: ids[other],
                        caption: caption(&nodes[other]),
                        sources: sources
                            .iter()
                            .map(crate::result::table::cell_text)
                            .collect(),
                    }
                })
                .collect();
            index.conflicts.entry(dispute.kind).or_default().insert(
                (incoming, ids[dispute.anchor]),
                Group {
                    holders: nodes[dispute.anchor].support.holders,
                    alternatives: TargetConflict { incoming, targets },
                },
            );
        }
        index.fields = FieldIndex::bind(nodes, rels, ids);
        index
    }
}

pub(super) fn short(text: &str) -> String {
    let folded = fold_text(text, 1, 60);
    if folded.is_folded() {
        format!("{}…", folded.shown)
    } else {
        folded.shown.to_owned()
    }
}

pub(super) fn caption(node: &OutNode) -> String {
    let label = node.labels.first().map_or("Node", String::as_str);
    let name =
        CAPTION_KEYS
            .into_iter()
            .chain(["id"])
            .find_map(|field| match node.props.get(field)? {
                Value::String(s) if !s.is_empty() => Some(short(s)),
                Value::Integer(n) if field == "id" => Some(n.to_string()),
                _ => None,
            });
    match name {
        Some(name) => format!("{label} · {name}"),
        None => label.to_owned(),
    }
}
