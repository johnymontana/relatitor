//! One review row per disputed property or constrained end. The row locates
//! the existing evidence in the temporary graph, independent of any query.

use super::explain::{Dispute, Group, caption};
use super::merge::{OutNode, OutRel};
use super::{Composed, FieldEvidence, FieldState};

/// A position in this snapshot's conflict list. Captions need not be unique.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Conflict {
    pub caption: String,
    pub kind: ConflictKind,
}

/// IDs belong to the temporary store. A relationship is identified by its
/// directed triple because composition collapses parallel input edges.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConflictKind {
    Node {
        property: String,
        id: i64,
    },
    Relationship {
        kind: String,
        property: String,
        start: i64,
        end: i64,
    },
    Targets {
        kind: String,
        /// True for competing starts, false for competing ends.
        incoming: bool,
        anchor: i64,
    },
}

pub(super) fn rows(
    nodes: &[OutNode],
    rels: &[OutRel],
    ids: &[i64],
    disputes: &[Dispute],
) -> Vec<Conflict> {
    let mut rows = Vec::with_capacity(disputes.len());
    for (node, &id) in nodes.iter().zip(ids) {
        for property in node.support.conflicts() {
            rows.push(Conflict {
                caption: caption(node),
                kind: ConflictKind::Node {
                    id,
                    property: property.to_owned(),
                },
            });
        }
    }
    for rel in rels {
        for property in rel.support.conflicts() {
            rows.push(Conflict {
                caption: format!(
                    "{} → {}",
                    caption(&nodes[rel.start]),
                    caption(&nodes[rel.end])
                ),
                kind: ConflictKind::Relationship {
                    start: ids[rel.start],
                    kind: rel.kind.clone(),
                    end: ids[rel.end],
                    property: property.to_owned(),
                },
            });
        }
    }
    for dispute in disputes {
        rows.push(Conflict {
            caption: caption(&nodes[dispute.anchor]),
            kind: ConflictKind::Targets {
                anchor: ids[dispute.anchor],
                kind: dispute.kind.clone(),
                incoming: dispute.incoming,
            },
        });
    }
    // The constrained ends come from a hash map. Order by caption, then
    // rule and field, breaking ties with the actual composed IDs.
    rows.sort_unstable();
    rows
}

impl Composed {
    /// All disputes in the snapshot, including elements outside the canvas.
    pub fn conflicts(&self) -> &[Conflict] {
        &self.explanations.review
    }

    /// Expand one row. For a constrained end, the property is the relationship
    /// type and each assertion names the opposite endpoint and its local ID.
    pub fn conflict_evidence(&self, index: usize) -> Option<FieldEvidence> {
        let row = &self.conflicts().get(index)?.kind;
        match row {
            ConflictKind::Targets {
                anchor,
                kind,
                incoming,
            } => {
                let group = self
                    .explanations
                    .conflicts
                    .get(kind)?
                    .get(&(*incoming, *anchor))?;
                Some(self.assignment(*anchor, kind, group))
            }
            _ => self.disputed_field(row),
        }
    }

    fn assignment(&self, anchor: i64, kind: &str, group: &Group) -> FieldEvidence {
        let fields = &self.explanations.fields;
        let targets = &group.alternatives.targets;
        let outside = targets
            .iter()
            .fold(0, |mask, t| mask | fields.outside(t.id));
        let sources = self
            .stores
            .iter()
            .enumerate()
            .map(|(i, source)| {
                if source.exclusion().is_some() {
                    return FieldState::Excluded;
                }
                let bit = 1 << i;
                if fields.outside(anchor) & bit != 0 {
                    return FieldState::OutOfScope;
                }
                if group.holders & bit == 0 {
                    return FieldState::NoRecord;
                }
                // Credit the edge's stores, never every store holding the target.
                let values = targets
                    .iter()
                    .filter(|target| target.sources.contains(&source.store().letter))
                    .map(|target| format!("{} (#{})", target.caption, target.id))
                    .collect::<Vec<_>>();
                if !values.is_empty() {
                    FieldState::Supplied(values)
                } else if outside & bit != 0 {
                    FieldState::OutOfScope
                } else {
                    FieldState::Omitted
                }
            })
            .collect();
        FieldEvidence {
            property: kind.to_owned(),
            conflicted: true,
            sources,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::Map;

    #[test]
    fn identical_captions_and_types_keep_each_direction_and_actual_anchor_id() {
        let node = || OutNode {
            labels: vec!["Task".into()],
            props: Map::new(),
            support: Default::default(),
        };
        let dispute = |incoming, anchor| Dispute {
            kind: "FOLLOWS".into(),
            incoming,
            anchor,
            edges: vec![],
        };
        let rows = rows(
            &[node(), node()],
            &[],
            &[103, 2],
            &[dispute(true, 0), dispute(false, 0), dispute(false, 1)],
        );
        let keys = rows
            .iter()
            .map(|row| match row.kind {
                ConflictKind::Targets {
                    incoming, anchor, ..
                } => (incoming, anchor),
                _ => panic!("expected a constrained end"),
            })
            .collect::<Vec<_>>();
        assert_eq!(keys, [(false, 2), (false, 103), (true, 103)]);
    }
}
