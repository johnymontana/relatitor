//! Match nodes across stores and classify every element. Pure: no session.
//!
//! Nodes match on the ontology's `unique` keys, then on normalised names
//! ([`super::super::content::NORMALIZATION`]) for nodes with no key value,
//! then on accepted matches, found by store path, label and normalised name.
//! Equal node ids alone never match.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use super::super::content::{normalize, normalize_text};
use super::{AcceptedMatch, CONFLICTS, MatchEnd, SOURCES, STATUS, Status};
use crate::ontology::{ConstraintType, GraphModel};
use crate::result::{Map, Value, table::cell_text};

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

/// One read source.
pub(super) struct Store {
    /// The store's position in the plan.
    pub index: usize,
    pub letter: String,
    pub canonical_path: PathBuf,
    pub data: StoreData,
}

/// The end of a relationship type a `max_count: 1` rule constrains.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Side {
    From,
    To,
}

/// What the stored ontologies say about identity and single targets.
#[derive(Default)]
pub(super) struct Rules {
    keys: BTreeMap<String, BTreeSet<String>>,
    /// Relationship types with at most one target from the given side.
    single: BTreeSet<(Side, String)>,
}

impl Rules {
    /// The union over every source's document: versions may differ.
    pub fn add(&mut self, model: &GraphModel) {
        for node in model.nodes.values() {
            // The engine refuses a node type with no identifying label, so
            // no data can carry it: skip it.
            let Some(label) = &node.labels.identifier else {
                continue;
            };
            let keys = node
                .constraints
                .values()
                .filter(|c| matches!(c.r#type, ConstraintType::Unique | ConstraintType::Key))
                .flat_map(|c| &c.properties)
                // A key on an undeclared property names nothing in the
                // data: skip it. A declared one is stored under its name,
                // or its document id when it has none (the engine's rule).
                .filter_map(|id| Some(node.properties.get(id)?.name.as_ref().unwrap_or(id)));
            self.keys
                .entry(label.clone())
                .or_default()
                .extend(keys.cloned());
        }
        for rel in model.relationships.values() {
            for (side, end) in [(Side::From, &rel.from), (Side::To, &rel.to)] {
                if end.max_count == Some(1) {
                    self.single.insert((side, rel.r#type.clone()));
                }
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

/// What makes two nodes of a label the same node.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Identity {
    /// Equal typed values of one of the label's unique keys.
    Key {
        label: String,
        key: String,
        value: String,
    },
    /// Equal normalised names, for a node with no key value.
    Name { label: String, name: String },
}

/// `quorum` defaults to every store given. One store alone never agrees
/// with anything.
pub(super) fn merge(
    stores: &[Store],
    rules: &Rules,
    quorum: Option<usize>,
    matches: &[AcceptedMatch],
) -> Graph {
    let nodes = Nodes::new(stores);
    let (groups, missing) = identify(&nodes, stores, rules, matches);
    let holders = holders(stores);
    let required = Required(quorum.unwrap_or(stores.len()).max(1));
    let letters: HashMap<usize, &str> = stores
        .iter()
        .map(|s| (s.index, s.letter.as_str()))
        .collect();
    Graph {
        nodes: merge_nodes(&nodes, &groups, &holders, &letters, required),
        rels: merge_rels(stores, &nodes, &groups, rules, &holders, &letters, required),
        quorum: quorum_of(&holders, required),
        missing,
    }
}

/// Every read node, flattened, with the store it came from.
struct Nodes<'a> {
    all: Vec<(usize, &'a StoreNode)>,
    at: HashMap<NodeRef, usize>,
}

impl<'a> Nodes<'a> {
    fn new(stores: &'a [Store]) -> Self {
        let all: Vec<_> = stores
            .iter()
            .flat_map(|s| s.data.nodes.iter().map(move |n| (s.index, n)))
            .collect();
        let at = all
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
        Self { all, at }
    }

    fn position(&self, store: usize, id: i64) -> Option<usize> {
        self.at.get(&NodeRef { store, id }).copied()
    }
}

/// Which merged node each read node belongs to, and the read nodes of each.
struct Groups {
    of: Vec<usize>,
    members: Vec<Vec<usize>>,
}

/// Union nodes by key, then by name, then by accepted match. Returns the
/// groups and the accepted matches with an end not found.
fn identify(
    nodes: &Nodes,
    stores: &[Store],
    rules: &Rules,
    matches: &[AcceptedMatch],
) -> (Groups, Vec<AcceptedMatch>) {
    let mut sets = Sets::new(nodes.all.len());
    let mut seen: HashMap<Identity, usize> = HashMap::new();
    for (k, (_, node)) in nodes.all.iter().enumerate() {
        for identity in identities(node, rules) {
            sets.union(k, *seen.entry(identity).or_insert(k));
        }
    }
    let mut missing = Vec::new();
    for m in matches {
        let end = |end: &MatchEnd| {
            find(stores, &m.label, end).and_then(|n| nodes.position(n.store, n.id))
        };
        match (end(&m.left), end(&m.right)) {
            (Some(a), Some(b)) => sets.union(a, b),
            _ => missing.push(m.clone()),
        }
    }
    let mut groups = Groups {
        of: Vec::with_capacity(nodes.all.len()),
        members: Vec::new(),
    };
    let mut by_root = HashMap::new();
    for k in 0..nodes.all.len() {
        let g = *by_root.entry(sets.find(k)).or_insert_with(|| {
            groups.members.push(Vec::new());
            groups.members.len() - 1
        });
        groups.members[g].push(k);
        groups.of.push(g);
    }
    (groups, missing)
}

/// A node's key identities, or its name identities when no key has a value.
fn identities(node: &StoreNode, rules: &Rules) -> Vec<Identity> {
    let keyed: Vec<_> = node
        .labels
        .iter()
        .flat_map(|label| {
            let keys = rules.keys.get(label).into_iter().flatten();
            keys.filter_map(move |key| {
                let value = node.props.get(key).filter(|v| **v != Value::Null)?;
                Some(Identity::Key {
                    label: label.clone(),
                    key: key.clone(),
                    value: canonical(value),
                })
            })
        })
        .collect();
    if !keyed.is_empty() {
        return keyed;
    }
    let Some(name) = node.props.get(NAME_PROPERTY).and_then(normalize) else {
        return Vec::new();
    };
    node.labels
        .iter()
        .map(|label| Identity::Name {
            label: label.clone(),
            name: name.clone(),
        })
        .collect()
}

/// The stores holding each label and each relationship type.
struct Holders<'a> {
    labels: BTreeMap<&'a str, BTreeSet<usize>>,
    types: BTreeMap<&'a str, BTreeSet<usize>>,
}

fn holders(stores: &[Store]) -> Holders<'_> {
    let mut holders = Holders {
        labels: BTreeMap::new(),
        types: BTreeMap::new(),
    };
    for store in stores {
        for label in store.data.nodes.iter().flat_map(|n| &n.labels) {
            holders.labels.entry(label).or_default().insert(store.index);
        }
        for rel in &store.data.rels {
            holders
                .types
                .entry(&rel.kind)
                .or_default()
                .insert(store.index);
        }
    }
    holders
}

/// The plan's quorum, capped by how many stores hold a label or type.
#[derive(Clone, Copy)]
struct Required(usize);

impl Required {
    fn of(self, holders: &BTreeSet<usize>) -> usize {
        self.0.min(holders.len())
    }
}

fn merge_nodes(
    nodes: &Nodes,
    groups: &Groups,
    holders: &Holders,
    letters: &HashMap<usize, &str>,
    required: Required,
) -> Vec<OutNode> {
    groups
        .members
        .iter()
        .map(|group| {
            let mut labels = BTreeSet::new();
            let mut stores = BTreeSet::new();
            for &k in group {
                for label in &nodes.all[k].1.labels {
                    labels.insert(label.clone());
                    stores.extend(&holders.labels[label.as_str()]);
                }
            }
            let parts = group
                .iter()
                .map(|&k| (nodes.all[k].0, &nodes.all[k].1.props));
            OutNode {
                labels: labels.into_iter().collect(),
                props: provenance(parts, letters, required.of(&stores)),
            }
        })
        .collect()
}

/// Relationships merge by type and merged ends. More than one target where
/// the ontology allows one contradicts every relationship involved.
fn merge_rels(
    stores: &[Store],
    nodes: &Nodes,
    groups: &Groups,
    rules: &Rules,
    holders: &Holders,
    letters: &HashMap<usize, &str>,
    required: Required,
) -> Vec<OutRel> {
    let mut by_triple: BTreeMap<(usize, &str, usize), Parts> = BTreeMap::new();
    for store in stores {
        for rel in &store.data.rels {
            let ends = (
                nodes.position(store.index, rel.start),
                nodes.position(store.index, rel.end),
            );
            // An end outside the chosen labels was not read.
            if let (Some(a), Some(b)) = ends {
                by_triple
                    .entry((groups.of[a], &rel.kind, groups.of[b]))
                    .or_default()
                    .push((store.index, &rel.props));
            }
        }
    }
    let anchor = |side, (a, b): (usize, usize)| match side {
        Side::From => (a, b),
        Side::To => (b, a),
    };
    let mut targets: HashMap<(Side, usize, &str), BTreeSet<usize>> = HashMap::new();
    for &(a, kind, b) in by_triple.keys() {
        for &(side, _) in rules.single.iter().filter(|(_, t)| t == kind) {
            let (from, to) = anchor(side, (a, b));
            targets.entry((side, from, kind)).or_default().insert(to);
        }
    }
    by_triple
        .into_iter()
        .map(|((a, kind, b), parts)| {
            let mut props = provenance(
                parts.into_iter(),
                letters,
                required.of(&holders.types[kind]),
            );
            let several = [Side::From, Side::To].into_iter().any(|side| {
                let key = (side, anchor(side, (a, b)).0, kind);
                targets.get(&key).is_some_and(|t| t.len() > 1)
            });
            if several {
                props.insert(
                    STATUS.into(),
                    Value::String(Status::Contradicted.word().into()),
                );
            }
            OutRel {
                start: a,
                kind: kind.to_owned(),
                end: b,
                props,
            }
        })
        .collect()
}

fn quorum_of(holders: &Holders, required: Required) -> Vec<LabelQuorum> {
    let labels = holders.labels.iter().map(|(name, s)| (name, s, false));
    let types = holders.types.iter().map(|(name, s)| (name, s, true));
    labels
        .chain(types)
        .map(|(name, stores, relationship)| LabelQuorum {
            name: (*name).to_owned(),
            relationship,
            required: required.of(stores),
            stores: stores.len(),
        })
        .collect()
}

/// The node of `label` whose normalised name is the end's, in the store at
/// the end's canonical path.
fn find(stores: &[Store], label: &str, end: &MatchEnd) -> Option<NodeRef> {
    let store = stores.iter().find(|s| s.canonical_path == end.path)?;
    let text = normalize_text(&end.text)?;
    store
        .data
        .nodes
        .iter()
        .find(|n| {
            n.labels.iter().any(|l| l == label)
                && n.props.get(NAME_PROPERTY).and_then(normalize).as_ref() == Some(&text)
        })
        .map(|n| NodeRef {
            store: store.index,
            id: n.id,
        })
}

/// Combine one element's properties from its stores and add `rt_sources`,
/// `rt_status` and, when values differ, `rt_conflicts`. A property with
/// different values is left out; `rt_conflicts` keeps each value by store.
/// Names never conflict: they may differ in any reviewed match.
fn provenance<'a>(
    parts: impl Iterator<Item = (usize, &'a Map)>,
    letters: &HashMap<usize, &str>,
    required: usize,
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
                    .entry(letters[&store])
                    .or_insert_with(|| cell_text(value).into());
            }
            conflicts.insert(key.to_owned(), by_store.into());
        }
    }
    let status = if !conflicts.is_empty() {
        Status::Contradicted
    } else if sources.len() > 1 && sources.len() >= required {
        Status::Agreed
    } else {
        Status::Added
    };
    let letters = sources
        .iter()
        .map(|s| Value::String(letters[s].to_owned()))
        .collect();
    props.insert(SOURCES.into(), Value::List(letters));
    props.insert(STATUS.into(), Value::String(status.word().into()));
    if !conflicts.is_empty() {
        let text = serde_json::Value::Object(conflicts).to_string();
        props.insert(CONFLICTS.into(), Value::String(text));
    }
    props
}

/// Typed equality: 1 and "1" differ. Maps are ordered by key.
fn canonical(value: &Value) -> String {
    format!("{value:?}")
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
