//! Match nodes across stores and classify every element. Pure: no session.
//!
//! Nodes match on the ontology's `unique` keys, then on normalised names
//! ([`super::super::content::NORMALIZATION`]) for nodes with no key value,
//! then on accepted matches, found by store path, label and name. Equal node
//! ids alone never match.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use super::super::content::normalize;
use super::{CONFLICTS, SOURCES, STATUS, Status};
use crate::ontology::{ConstraintType, GraphModel};
use crate::result::{Map, Value, table::cell_text};
use crate::settings::{AcceptedMatch, MatchEnd};

/// The property the name fallback reads on every label.
pub const NAME_PROPERTY: &str = "name";

/// A node in one source store: the store's position in the plan and the
/// node's id in that store's snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeRef {
    pub store: usize,
    pub id: i64,
}

/// How many stores must hold an element of a label or relationship type for
/// it to count as agreed, out of the stores that hold that label or type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelQuorum {
    pub name: String,
    pub relationship: bool,
    pub required: usize,
    pub stores: usize,
}

pub(super) struct StoreNode {
    pub id: i64,
    pub labels: Vec<String>,
    pub props: Map,
}

pub(super) struct StoreRel {
    pub start: i64,
    pub kind: String,
    pub end: i64,
    pub props: Map,
}

#[derive(Default)]
pub(super) struct StoreData {
    pub nodes: Vec<StoreNode>,
    pub rels: Vec<StoreRel>,
}

/// What the stored ontologies say about identity and single targets.
#[derive(Default)]
pub(super) struct Rules {
    keys: BTreeMap<String, BTreeSet<String>>,
    single_from: BTreeSet<String>,
    single_to: BTreeSet<String>,
}

impl Rules {
    /// The union over every source's document: versions may differ.
    pub fn add(&mut self, model: &GraphModel) {
        for (id, node) in &model.nodes {
            let label = node.labels.identifier.as_ref().unwrap_or(id);
            let name = |id: &String| {
                node.properties
                    .get(id)
                    .and_then(|p| p.name.clone())
                    .unwrap_or_else(|| id.clone())
            };
            let keys = self.keys.entry(label.clone()).or_default();
            keys.extend(
                node.constraints
                    .values()
                    .filter(|c| matches!(c.r#type, ConstraintType::Unique | ConstraintType::Key))
                    .flat_map(|c| c.properties.iter().map(name)),
            );
        }
        for rel in model.relationships.values() {
            if rel.from.max_count == Some(1) {
                self.single_from.insert(rel.r#type.clone());
            }
            if rel.to.max_count == Some(1) {
                self.single_to.insert(rel.r#type.clone());
            }
        }
    }
}

pub(super) struct OutNode {
    pub labels: Vec<String>,
    pub props: Map,
}

pub(super) struct OutRel {
    pub start: usize,
    pub kind: String,
    pub end: usize,
    pub props: Map,
}

pub(super) struct Graph {
    pub nodes: Vec<OutNode>,
    pub rels: Vec<OutRel>,
    pub quorum: Vec<LabelQuorum>,
    /// Accepted matches with an end no longer found.
    pub missing: Vec<AcceptedMatch>,
}

/// One read source: its plan position, letters, canonical path and data.
pub(super) type Store = (usize, String, PathBuf, StoreData);

/// `quorum` defaults to every store given. One store alone never agrees
/// with anything.
pub(super) fn merge(
    stores: &[Store],
    rules: &Rules,
    quorum: Option<usize>,
    matches: &[AcceptedMatch],
) -> Graph {
    let letter: HashMap<usize, &str> = stores.iter().map(|(i, l, _, _)| (*i, l.as_str())).collect();
    let flat: Vec<(usize, &StoreNode)> = stores
        .iter()
        .flat_map(|(i, _, _, data)| data.nodes.iter().map(move |n| (*i, n)))
        .collect();
    let at: HashMap<NodeRef, usize> = flat
        .iter()
        .enumerate()
        .map(|(k, (store, n))| {
            (
                NodeRef {
                    store: *store,
                    id: n.id,
                },
                k,
            )
        })
        .collect();

    let mut sets = Sets::new(flat.len());
    let mut seen: HashMap<(String, String, String), usize> = HashMap::new();
    for (k, (_, node)) in flat.iter().enumerate() {
        let mut keyed = false;
        for label in &node.labels {
            for key in rules.keys.get(label).into_iter().flatten() {
                let Some(value) = node.props.get(key).filter(|v| **v != Value::Null) else {
                    continue;
                };
                keyed = true;
                let id = (label.clone(), key.clone(), canonical(value));
                sets.union(k, *seen.entry(id).or_insert(k));
            }
        }
        if keyed {
            continue;
        }
        let Some(name) = node.props.get(NAME_PROPERTY).and_then(normalize) else {
            continue;
        };
        for label in &node.labels {
            // An empty key property cannot collide with a property name.
            let id = (label.clone(), String::new(), name.clone());
            sets.union(k, *seen.entry(id).or_insert(k));
        }
    }
    let mut missing = Vec::new();
    for m in matches {
        let end = |end: &MatchEnd| find(stores, &m.label, end).and_then(|n| at.get(&n).copied());
        match (end(&m.left), end(&m.right)) {
            (Some(a), Some(b)) => sets.union(a, b),
            _ => missing.push(m.clone()),
        }
    }

    let mut members: Vec<Vec<usize>> = Vec::new();
    let mut root_group = HashMap::new();
    let group_of: Vec<usize> = (0..flat.len())
        .map(|k| {
            let g = *root_group.entry(sets.find(k)).or_insert_with(|| {
                members.push(Vec::new());
                members.len() - 1
            });
            members[g].push(k);
            g
        })
        .collect();

    let mut label_holders: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (store, node) in &flat {
        for label in &node.labels {
            label_holders.entry(label).or_default().insert(*store);
        }
    }
    let mut type_holders: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (store, _, _, data) in stores {
        for rel in &data.rels {
            type_holders.entry(&rel.kind).or_default().insert(*store);
        }
    }
    let quorum = quorum.unwrap_or(stores.len()).max(1);
    let required = |holders: usize| quorum.min(holders);

    let nodes = members
        .iter()
        .map(|group| {
            let mut labels = BTreeSet::new();
            let mut holders = BTreeSet::<usize>::new();
            for &k in group {
                for label in &flat[k].1.labels {
                    labels.insert(label.clone());
                    holders.extend(&label_holders[label.as_str()]);
                }
            }
            let parts = group.iter().map(|&k| (flat[k].0, &flat[k].1.props));
            let props = provenance(parts, &letter, required(holders.len()), false);
            OutNode {
                labels: labels.into_iter().collect(),
                props,
            }
        })
        .collect();

    let mut by_triple: BTreeMap<(usize, &str, usize), Parts> = BTreeMap::new();
    for (store, _, _, data) in stores {
        for rel in &data.rels {
            let ends = (
                at.get(&NodeRef {
                    store: *store,
                    id: rel.start,
                }),
                at.get(&NodeRef {
                    store: *store,
                    id: rel.end,
                }),
            );
            // An end outside the chosen labels was not read.
            if let (Some(&a), Some(&b)) = ends {
                by_triple
                    .entry((group_of[a], &rel.kind, group_of[b]))
                    .or_default()
                    .push((*store, &rel.props));
            }
        }
    }
    let mut targets: HashMap<(bool, usize, &str), BTreeSet<usize>> = HashMap::new();
    for &(a, kind, b) in by_triple.keys() {
        if rules.single_from.contains(kind) {
            targets.entry((true, a, kind)).or_default().insert(b);
        }
        if rules.single_to.contains(kind) {
            targets.entry((false, b, kind)).or_default().insert(a);
        }
    }
    let several = |key| targets.get(&key).is_some_and(|t| t.len() > 1);
    let rels = by_triple
        .into_iter()
        .map(|((a, kind, b), parts)| {
            let contradicted = several((true, a, kind)) || several((false, b, kind));
            let holders = type_holders[kind].len();
            OutRel {
                start: a,
                kind: kind.to_owned(),
                end: b,
                props: provenance(parts.into_iter(), &letter, required(holders), contradicted),
            }
        })
        .collect();

    let quorum = label_holders
        .iter()
        .map(|(name, s)| (name, s, false))
        .chain(type_holders.iter().map(|(name, s)| (name, s, true)))
        .map(|(name, holders, relationship)| LabelQuorum {
            name: (*name).to_owned(),
            relationship,
            required: required(holders.len()),
            stores: holders.len(),
        })
        .collect();
    Graph {
        nodes,
        rels,
        quorum,
        missing,
    }
}

/// The node of `label` whose trimmed name is the end's text, in the store at
/// the end's canonical path.
fn find(stores: &[Store], label: &str, end: &MatchEnd) -> Option<NodeRef> {
    let (store, _, _, data) = stores.iter().find(|(_, _, path, _)| *path == end.path)?;
    data.nodes
        .iter()
        .find(|n| {
            n.labels.iter().any(|l| l == label)
                && matches!(n.props.get(NAME_PROPERTY), Some(Value::String(s)) if s.trim() == end.text)
        })
        .map(|n| NodeRef {
            store: *store,
            id: n.id,
        })
}

/// Combine one element's properties from its stores and add `rt_sources`,
/// `rt_status` and, when values differ, `rt_conflicts`. A property with
/// different values is left out; `rt_conflicts` keeps each value by store.
/// Names never conflict: they may differ in any reviewed match.
fn provenance<'a>(
    parts: impl Iterator<Item = (usize, &'a Map)>,
    letter: &HashMap<usize, &str>,
    required: usize,
    contradicted: bool,
) -> Map {
    let mut sources = BTreeSet::new();
    let mut values: BTreeMap<&str, Vec<(usize, &Value)>> = BTreeMap::new();
    for (store, props) in parts {
        sources.insert(store);
        for (key, value) in props {
            values.entry(key).or_default().push((store, value));
        }
    }
    let mut props = Map::new();
    let mut conflicts = serde_json::Map::new();
    for (key, found) in values {
        // A name identifies and captions; the first store's name is kept.
        let first = canonical(found[0].1);
        if key == NAME_PROPERTY || found.iter().all(|(_, v)| canonical(v) == first) {
            props.insert(key.to_owned(), found[0].1.clone());
        } else {
            let mut by_store = serde_json::Map::new();
            for (store, value) in found {
                by_store
                    .entry(letter[&store])
                    .or_insert_with(|| cell_text(value).into());
            }
            conflicts.insert(key.to_owned(), by_store.into());
        }
    }
    let status = if contradicted || !conflicts.is_empty() {
        Status::Contradicted
    } else if sources.len() > 1 && sources.len() >= required {
        Status::Agreed
    } else {
        Status::Added
    };
    let letters = sources
        .iter()
        .map(|s| Value::String(letter[s].to_owned()))
        .collect();
    props.insert(SOURCES.into(), Value::List(letters));
    props.insert(STATUS.into(), Value::String(status.word().into()));
    if !conflicts.is_empty() {
        let text = serde_json::Value::Object(conflicts).to_string();
        props.insert(CONFLICTS.into(), Value::String(text));
    }
    props
}

/// Typed equality: 1 and "1" differ.
fn canonical(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// One element's properties in each store that holds it.
type Parts<'a> = Vec<(usize, &'a Map)>;

/// Union-find over flattened node positions.
struct Sets(Vec<usize>);

impl Sets {
    fn new(n: usize) -> Self {
        Self((0..n).collect())
    }

    fn find(&mut self, mut k: usize) -> usize {
        while self.0[k] != k {
            self.0[k] = self.0[self.0[k]];
            k = self.0[k];
        }
        k
    }

    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
    }
}
