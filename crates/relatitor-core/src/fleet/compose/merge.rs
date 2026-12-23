//! Match nodes across stores and classify every element. Pure: no session.
//!
//! Nodes match on the ontology's `unique` keys, then on normalised names
//! ([`super::super::content::NORMALIZATION`]) for nodes with no key value,
//! then on accepted matches, found by source file, label and normalised name.
//! Equal node ids alone never match.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::super::content::{normalize, normalize_text};
use super::explain::{Dispute, MatchReason, Pending, short};
use super::fields::Support;
use super::{AcceptedMatch, CONFLICTS, MatchEnd, Plan, ReviewedSource, SOURCES, STATUS, Status};
use crate::fleet::context::source_letters;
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
    pub source: ReviewedSource,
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
    // One tuple per constraint. A component alone is not a unique key.
    keys: BTreeMap<String, BTreeSet<Vec<String>>>,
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
                .filter_map(|c| {
                    let mut names = c
                        .properties
                        .iter()
                        .map(|id| {
                            Some(node.properties.get(id)?.name.as_ref().unwrap_or(id).clone())
                        })
                        .collect::<Option<Vec<_>>>()?;
                    names.sort();
                    (!names.is_empty()).then_some(names)
                });
            self.keys.entry(label.clone()).or_default().extend(keys);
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
    pub support: Support,
}

pub(super) struct OutRel {
    pub start: usize,
    pub kind: String,
    pub end: usize,
    pub props: Map,
    pub support: Support,
}

pub(super) struct Graph {
    pub nodes: Vec<OutNode>,
    pub rels: Vec<OutRel>,
    pub explanations: Pending,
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
        fields: Vec<(String, String)>,
    },
    /// Equal normalised names, for a node with no key value.
    Name { label: String, name: String },
}

impl Identity {
    fn reason(&self) -> String {
        match self {
            Self::Key { label, fields } => {
                let keys = fields
                    .iter()
                    .map(|(field, _)| format!("{label}.{field}"))
                    .collect::<Vec<_>>();
                format!("Unique key · {}", keys.join(", "))
            }
            Self::Name { label, .. } => format!("Normalised name · {label}.{NAME_PROPERTY}"),
        }
    }
}

/// `quorum` defaults to every store given. One store alone never agrees
/// with anything.
pub(super) fn merge(stores: &[Store], rules: &Rules, plan: &Plan) -> Graph {
    let nodes = Nodes::new(stores);
    let (groups, missing) = identify(&nodes, stores, rules, &plan.matches);
    let holders = holders(stores);
    let required = Required(plan.quorum.unwrap_or(stores.len()).max(1));
    let letters: HashMap<usize, &str> = stores
        .iter()
        .map(|s| (s.index, s.letter.as_str()))
        .collect();
    let (rels, disputes) = merge_rels(stores, &nodes, &groups, rules, &holders, &letters, required);
    Graph {
        nodes: merge_nodes(&nodes, &groups, &holders, &letters, required, plan),
        rels,
        explanations: Pending {
            matches: groups.matches,
            disputes,
        },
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
    aliases: BTreeMap<usize, Vec<(usize, usize)>>,
    matches: Vec<(usize, MatchReason)>,
}

/// Union nodes by key, then by name, then by accepted match. Returns the
/// groups and the accepted matches with an end not found.
fn identify(
    nodes: &Nodes,
    stores: &[Store],
    rules: &Rules,
    matches: &[AcceptedMatch],
) -> (Groups, Vec<AcceptedMatch>) {
    let mut sets = Sets::new(nodes);
    // Never pick an arbitrary namesake from a source with multiple
    // candidates. Walk the identities in source order for stable groups.
    let mut occurrences: Vec<Vec<usize>> = Vec::new();
    let mut by_identity = HashMap::new();
    for (k, (_, node)) in nodes.all.iter().enumerate() {
        for identity in identities(node, rules) {
            let index = *by_identity.entry(identity).or_insert_with(|| {
                occurrences.push(Vec::new());
                occurrences.len() - 1
            });
            occurrences[index].push(k);
        }
    }
    // Only shared identities need an explanation. Preserve the order in
    // which identities first appeared, regardless of hash iteration order.
    let mut shared = by_identity
        .into_iter()
        .filter(|(_, i)| occurrences[*i].len() > 1)
        .collect::<Vec<_>>();
    shared.sort_unstable_by_key(|(_, i)| *i);
    let mut reasons = Vec::new();
    let mut explain = |a: usize, b: usize, reason: String| {
        reasons.push((
            a,
            MatchReason {
                left: source_letters(nodes.all[a].0),
                right: source_letters(nodes.all[b].0),
                reason,
            },
        ));
    };
    for (identity, index) in shared {
        let positions = &occurrences[index];
        let mut sources = BTreeSet::new();
        if positions.iter().all(|&k| sources.insert(nodes.all[k].0)) {
            for pair in positions.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if sets.find(a) != sets.find(b) && sets.union(a, b) {
                    explain(a, b, identity.reason());
                }
            }
        }
    }
    let mut aliases = Vec::new();
    let mut missing = Vec::new();
    for m in matches {
        let end = |end: &MatchEnd| {
            find(stores, &m.label, end).and_then(|n| nodes.position(n.store, n.id))
        };
        match (end(&m.left), end(&m.right)) {
            (Some(a), Some(b)) if sets.union(a, b) => {
                aliases.push((a, b));
                explain(
                    a,
                    b,
                    format!(
                        "Approved alias · {} · “{}” ↔ “{}”",
                        m.label,
                        short(&m.left.text),
                        short(&m.right.text)
                    ),
                );
            }
            _ => missing.push(m.clone()),
        }
    }
    let mut groups = Groups {
        of: Vec::with_capacity(nodes.all.len()),
        members: Vec::new(),
        aliases: BTreeMap::new(),
        matches: reasons,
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
    for (a, b) in aliases {
        groups
            .aliases
            .entry(groups.of[a])
            .or_default()
            .push((nodes.all[a].0, nodes.all[b].0));
    }
    for (node, _) in &mut groups.matches {
        *node = groups.of[*node];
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
                let fields = key
                    .iter()
                    .map(|name| {
                        let value = node.props.get(name).filter(|v| **v != Value::Null)?;
                        Some((name.clone(), canonical(value)))
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(Identity::Key {
                    label: label.clone(),
                    fields,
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
    plan: &Plan,
) -> Vec<OutNode> {
    groups
        .members
        .iter()
        .enumerate()
        .map(|(index, group)| {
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
            let (props, mut support) = provenance(
                parts,
                letters,
                required.of(&stores),
                groups.aliases.get(&index).map_or(&[], Vec::as_slice),
            );
            support.set_scope(&labels, plan);
            OutNode {
                labels: labels.into_iter().collect(),
                props,
                support,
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
) -> (Vec<OutRel>, Vec<Dispute>) {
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
    // After grouping by triple, each edge at a constrained anchor points
    // to a distinct alternative. Index edges once, even for parallel input.
    let mut targets: HashMap<(Side, usize, &str), Vec<usize>> = HashMap::new();
    let mut rels = by_triple
        .into_iter()
        .enumerate()
        .map(|(index, ((a, kind, b), parts))| {
            for &(side, _) in rules.single.iter().filter(|(_, t)| t == kind) {
                let anchor = if side == Side::From { a } else { b };
                targets.entry((side, anchor, kind)).or_default().push(index);
            }
            let (props, support) = provenance(
                parts.into_iter(),
                letters,
                required.of(&holders.types[kind]),
                &[],
            );
            OutRel {
                start: a,
                kind: kind.to_owned(),
                end: b,
                props,
                support,
            }
        })
        .collect::<Vec<_>>();
    let mut disputes = Vec::new();
    for ((side, anchor, kind), edges) in targets {
        if edges.len() < 2 {
            continue;
        }
        for &i in &edges {
            rels[i].props.insert(
                STATUS.into(),
                Value::String(Status::Contradicted.word().into()),
            );
        }
        disputes.push(Dispute {
            kind: kind.to_owned(),
            incoming: side == Side::To,
            anchor,
            edges,
        });
    }
    (rels, disputes)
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

/// A path-only match from an earlier draft needs fresh review.
fn find(stores: &[Store], label: &str, end: &MatchEnd) -> Option<NodeRef> {
    let file = end.file_id?;
    let store = stores
        .iter()
        .find(|s| s.source.path == end.path && s.source.file_id == Some(file))?;
    let text = normalize_text(&end.text)?;
    let mut candidates = store.data.nodes.iter().filter(|n| {
        n.labels.iter().any(|l| l == label)
            && n.props.get(NAME_PROPERTY).and_then(normalize).as_ref() == Some(&text)
    });
    let node = candidates.next()?;
    candidates.next().is_none().then_some(NodeRef {
        store: store.index,
        id: node.id,
    })
}

/// Only equivalent spellings or a chain of explicitly reviewed aliases can
/// explain a name difference. A key match with a third name still conflicts.
fn names_agree(found: &[(usize, &Value)], aliases: &[(usize, usize)]) -> bool {
    let mut names = BTreeMap::new();
    for (store, value) in found {
        let Some(name) = normalize(value) else {
            return false;
        };
        // Parallel relationships can contribute several names from one
        // store. Check them all before reducing to one spelling per store.
        if names.get(store).is_some_and(|previous| previous != &name) {
            return false;
        }
        names.insert(*store, name);
    }
    let mut reached = BTreeSet::from([&names[&found[0].0]]);
    loop {
        let before = reached.len();
        for (a, b) in aliases {
            if let (Some(left), Some(right)) = (names.get(a), names.get(b))
                && (reached.contains(left) || reached.contains(right))
            {
                reached.extend([left, right]);
            }
        }
        if reached.len() == before {
            return names.values().all(|name| reached.contains(name));
        }
    }
}

/// Combine one element's properties from its stores and add `rt_sources`,
/// `rt_status` and, when values differ, `rt_conflicts`. A property with
/// different values is left out; `rt_conflicts` keeps each value by store.
/// Only reviewed aliases and equivalent spellings share a display name.
fn provenance<'a>(
    parts: impl Iterator<Item = (usize, &'a Map)>,
    letters: &HashMap<usize, &str>,
    required: usize,
    aliases: &[(usize, usize)],
) -> (Map, Support) {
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
    let mut support = Support::new(&sources);
    for (key, found) in values {
        let first = canonical(found[0].1);
        if found.iter().all(|(_, v)| canonical(v) == first) {
            support.equal(key, &found);
            props.insert(key.to_owned(), found[0].1.clone());
        } else {
            let mut by_store = BTreeMap::<usize, Vec<String>>::new();
            let alias = key == NAME_PROPERTY && names_agree(&found, aliases);
            if alias {
                props.insert(key.to_owned(), found[0].1.clone());
            }
            // Table text leaves quotes and map keys unescaped. Distinct
            // collections can therefore have the same display string.
            let typed = matches!(found[0].1, Value::List(_) | Value::Map(_))
                || found
                    .iter()
                    .any(|(_, v)| std::mem::discriminant(*v) != std::mem::discriminant(found[0].1));
            for (store, value) in found {
                by_store.entry(store).or_default().push(if typed {
                    canonical(value)
                } else {
                    cell_text(value)
                });
            }
            if alias {
                support.variants(key, by_store, false);
                continue;
            }
            // Parallel edges can have more than one value in a single store.
            let json = by_store
                .iter()
                .map(|(store, values)| {
                    let value = match values.as_slice() {
                        [v] => serde_json::Value::String(v.clone()),
                        _ => values.clone().into(),
                    };
                    (letters[store].to_owned(), value)
                })
                .collect();
            conflicts.insert(key.to_owned(), serde_json::Value::Object(json));
            support.variants(key, by_store, true);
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
    (props, support)
}

/// Typed equality: 1 and "1" differ. Maps are ordered by key.
fn canonical(value: &Value) -> String {
    format!("{value:?}")
}

/// One element's properties in each store that holds it.
type Parts<'a> = Vec<(usize, &'a Map)>;

/// Union-find over flattened node positions.
struct Sets {
    parents: Vec<usize>,
    // At most eight source stores. A merged node may represent at most
    // one node from each. This also guards transitive semantic matches.
    sources: Vec<u8>,
}

impl Sets {
    fn new(nodes: &Nodes) -> Self {
        Self {
            parents: (0..nodes.all.len()).collect(),
            sources: nodes.all.iter().map(|(store, _)| 1u8 << *store).collect(),
        }
    }

    fn find(&mut self, mut k: usize) -> usize {
        while self.parents[k] != k {
            self.parents[k] = self.parents[self.parents[k]];
            k = self.parents[k];
        }
        k
    }

    fn union(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        if a != b && self.sources[a] & self.sources[b] != 0 {
            return false;
        }
        let root = a.min(b);
        self.parents[a.max(b)] = root;
        self.sources[root] = self.sources[a] | self.sources[b];
        true
    }
}
