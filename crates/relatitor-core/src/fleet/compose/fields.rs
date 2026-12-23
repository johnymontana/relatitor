//! A record's stores need not all supply its properties. Keep only exceptions
//! to the ordinary case (all holders supply the same value) in this snapshot.
//! Never change the saved graph or reopen a source to answer an inspection.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::merge::{OutNode, OutRel};
use super::{Composed, Plan, RESERVED, SOURCES};
use crate::result::{Map, Node, Relationship, Value, table::cell_text};

/// Support for a single property, in the same order as [`Composed::stores`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldEvidence {
    pub property: String,
    /// False for reviewed aliases and equivalent name spellings.
    pub conflicted: bool,
    pub sources: Vec<FieldState>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldState {
    /// Distinct display values from one store. Parallel edges can supply
    /// several. Differing types use explicit type names to keep them distinct.
    Supplied(Vec<String>),
    /// This store holds the element but did not supply this field.
    Omitted,
    /// No matching element in the selected data.
    NoRecord,
    /// The selected labels exclude the node or a relationship endpoint.
    OutOfScope,
    /// See the corresponding store preview for the reason.
    Excluded,
    Unknown,
}

/// At most eight stores, with bits in original plan order, even after exclusions.
#[derive(Default)]
pub(super) struct Support {
    pub holders: u8,
    outside: u8,
    // Appended in property order during the merge.
    fields: Vec<(String, Difference)>,
}

enum Difference {
    Sparse(u8),
    Variants {
        conflicted: bool,
        values: Vec<(usize, Vec<String>)>,
    },
}

impl Difference {
    fn disputed(&self) -> bool {
        matches!(
            self,
            Self::Variants {
                conflicted: true,
                ..
            }
        )
    }
}

impl Support {
    pub fn conflicts(&self) -> impl Iterator<Item = &str> {
        self.fields
            .iter()
            .filter(|(_, diff)| diff.disputed())
            .map(|(key, _)| key.as_str())
    }

    pub fn new(holders: &BTreeSet<usize>) -> Self {
        Self {
            holders: holders.iter().fold(0, |mask, i| mask | (1 << i)),
            ..Self::default()
        }
    }

    pub fn set_scope(&mut self, labels: &BTreeSet<String>, plan: &Plan) {
        for (i, source) in plan.sources.iter().enumerate() {
            if !source.labels.is_empty() && labels.is_disjoint(&source.labels) {
                self.outside |= 1 << i;
            }
        }
    }

    pub fn equal(&mut self, key: &str, found: &[(usize, &Value)]) {
        let supplied = found.iter().fold(0, |mask, (i, _)| mask | (1 << i));
        if supplied != self.holders {
            self.fields
                .push((key.to_owned(), Difference::Sparse(supplied)));
        }
    }

    pub fn variants(&mut self, key: &str, values: BTreeMap<usize, Vec<String>>, conflicted: bool) {
        let values = values
            .into_iter()
            .map(|(store, values)| {
                // Repeated edges carrying the same value supply one assertion.
                let values = if values.len() > 1 {
                    let mut seen = HashSet::new();
                    values
                        .iter()
                        .filter(|v| seen.insert(v.as_str()))
                        .cloned()
                        .collect()
                } else {
                    values
                };
                (store, values)
            })
            .collect();
        self.fields
            .push((key.to_owned(), Difference::Variants { conflicted, values }));
    }
}

#[derive(Default)]
pub(super) struct FieldIndex {
    nodes: HashMap<i64, Support>,
    relationships: HashMap<(i64, String, i64), Support>,
}

impl FieldIndex {
    pub fn bind(nodes: Vec<OutNode>, rels: Vec<OutRel>, ids: &[i64]) -> Self {
        let mut index = Self::default();
        for (node, &id) in nodes.into_iter().zip(ids) {
            if node.support.outside != 0 || !node.support.fields.is_empty() {
                index.nodes.insert(id, node.support);
            }
        }
        for rel in rels {
            if !rel.support.fields.is_empty() {
                let key = (ids[rel.start], rel.kind, ids[rel.end]);
                index.relationships.insert(key, rel.support);
            }
        }
        index
    }

    pub fn outside(&self, id: i64) -> u8 {
        self.nodes.get(&id).map_or(0, |support| support.outside)
    }
}

impl Composed {
    /// Inspect a full node returned by this temporary graph.
    pub fn node_fields(&self, node: &Node) -> Vec<FieldEvidence> {
        let index = &self.explanations.fields;
        self.fields(
            &node.properties,
            index.nodes.get(&node.id),
            index.outside(node.id),
        )
    }

    /// Inspect a full relationship returned by this temporary graph.
    pub fn relationship_fields(&self, rel: &Relationship) -> Vec<FieldEvidence> {
        let index = &self.explanations.fields;
        let key = (rel.start, rel.rel_type.clone(), rel.end);
        self.fields(
            &rel.properties,
            index.relationships.get(&key),
            index.outside(rel.start) | index.outside(rel.end),
        )
    }

    fn fields(&self, props: &Map, support: Option<&Support>, outside: u8) -> Vec<FieldEvidence> {
        let holders = support.map(|s| s.holders).or_else(|| {
            let Value::List(letters) = props.get(SOURCES)? else {
                return None;
            };
            letters.iter().try_fold(0, |mask, letter| {
                let Value::String(letter) = letter else {
                    return None;
                };
                let i = self
                    .stores
                    .iter()
                    .position(|s| s.store().letter == *letter)?;
                Some(mask | (1 << i))
            })
        });
        let differences = support.map_or(&[][..], |s| s.fields.as_slice());
        let mut result = Vec::new();
        for (name, value) in props {
            if RESERVED.contains(&name.as_str()) {
                continue;
            }
            let diff = differences
                .binary_search_by(|(key, _)| key.cmp(name))
                .ok()
                .map(|i| &differences[i].1);
            result.push(self.evidence(name, holders, outside, diff, Some(value)));
        }
        // Conflicting properties are absent from the composed property map.
        for (name, diff) in differences {
            if diff.disputed() {
                result.push(self.evidence(name, holders, outside, Some(diff), None));
            }
        }
        result.sort_unstable_by(|a, b| a.property.cmp(&b.property));
        result
    }

    /// Use the same exceptional field values as the inspector, without
    /// querying a node or relationship or formatting its other properties.
    pub(super) fn disputed_field(&self, kind: &super::ConflictKind) -> Option<FieldEvidence> {
        use super::ConflictKind;
        let index = &self.explanations.fields;
        let (support, property, outside) = match kind {
            ConflictKind::Node { id, property } => {
                (index.nodes.get(id)?, property, index.outside(*id))
            }
            ConflictKind::Relationship {
                start,
                kind,
                end,
                property,
            } => (
                index.relationships.get(&(*start, kind.clone(), *end))?,
                property,
                index.outside(*start) | index.outside(*end),
            ),
            ConflictKind::Targets { .. } => return None,
        };
        let pos = support
            .fields
            .binary_search_by(|(key, _)| key.cmp(property))
            .ok()?;
        Some(self.evidence(
            property,
            Some(support.holders),
            outside,
            Some(&support.fields[pos].1),
            None,
        ))
    }

    fn evidence(
        &self,
        property: &str,
        holders: Option<u8>,
        outside: u8,
        diff: Option<&Difference>,
        value: Option<&Value>,
    ) -> FieldEvidence {
        let display = value.map(cell_text);
        let sources = self
            .stores
            .iter()
            .enumerate()
            .map(|(i, store)| {
                if store.exclusion().is_some() {
                    return FieldState::Excluded;
                }
                let Some(holders) = holders else {
                    return FieldState::Unknown;
                };
                let bit = 1 << i;
                if outside & bit != 0 {
                    return FieldState::OutOfScope;
                }
                if holders & bit == 0 {
                    return FieldState::NoRecord;
                }
                match diff {
                    Some(Difference::Variants { values, .. }) => values
                        .iter()
                        .find(|(store, _)| *store == i)
                        .map_or(FieldState::Omitted, |(_, values)| {
                            FieldState::Supplied(values.clone())
                        }),
                    Some(Difference::Sparse(mask)) if mask & bit == 0 => FieldState::Omitted,
                    _ => display.as_ref().map_or(FieldState::Unknown, |text| {
                        FieldState::Supplied(vec![text.clone()])
                    }),
                }
            })
            .collect();
        FieldEvidence {
            property: property.to_owned(),
            conflicted: diff.is_some_and(Difference::disputed),
            sources,
        }
    }
}
