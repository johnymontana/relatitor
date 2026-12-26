//! Compare two bounded observations without giving local IDs cross-source
//! meaning (ADR-0039). Rules correspond by position, never by label spelling.
//! Coverage is for the supplied result scope only, not a whole database.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::source::{Element, Source};
use crate::result::{Graph, Map, Node, Value};

pub const MAX_BYTES: usize = 16 << 20;
const MAX_ELEMENTS: usize = 10_000;
const MAX_RULES: usize = 16;

pub const NORMALIZATION: &str = "Names are lowercased. Leading and trailing whitespace is removed and internal whitespace becomes one space. Blank or non-text names are excluded.";

/// The [`NORMALIZATION`] rule. Compose matches names with it too.
pub(crate) fn normalize(value: &Value) -> Option<String> {
    let Value::String(text) = value else {
        return None;
    };
    normalize_text(text)
}

/// [`normalize`] for text that is not a property value.
pub(crate) fn normalize_text(text: &str) -> Option<String> {
    let mut words = text.split_whitespace();
    let mut name = String::from(words.next()?);
    for word in words {
        name.push(' ');
        name.push_str(word);
    }
    Some(name.to_lowercase())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Exact,
    Normalized,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Rule {
    pub label: String,
    pub property: String,
    pub mode: Mode,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Side {
    pub source: Source,
    pub label: String,
    pub version: String,
    pub complete: bool,
    pub error: Option<String>,
    pub rules: Vec<Rule>,
    pub rows: Vec<Vec<Value>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Input {
    pub baseline: Side,
    pub candidate: Side,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Observation {
    pub source: Source,
    pub label: String,
    pub version: String,
    pub complete: bool,
    pub error: Option<String>,
    pub rules: Vec<Rule>,
}

impl Side {
    fn observation(&self) -> Observation {
        Observation {
            source: self.source,
            label: self.label.clone(),
            version: self.version.clone(),
            complete: self.complete && self.error.is_none(),
            error: self.error.clone(),
            rules: self.rules.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Report {
    pub baseline: Observation,
    pub candidate: Observation,
    pub nodes: Vec<Group>,
    pub relationships: Vec<Group>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Added,
    Removed,
    Changed,
    Unchanged,
    Ambiguous,
    Unknown,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Member {
    pub element: Element,
    pub value: Value,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Change {
    pub property: String,
    /// None means absent. Some(Value::Null) means present and explicitly null.
    pub before: Option<Value>,
    pub after: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Group {
    pub status: Status,
    pub reason: String,
    /// Index into both observations' rule lists. None for relationships
    /// and nodes without an unambiguous mapping.
    pub rule: Option<usize>,
    pub key: Option<Value>,
    pub baseline: Vec<Member>,
    pub candidate: Vec<Member>,
    pub changes: Vec<Change>,
}

fn encoded(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

fn changes(a: &Map, b: &Map) -> Result<Vec<Change>, String> {
    let mut changes = Vec::new();
    for name in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
        let before = a.get(name);
        let after = b.get(name);
        // Typed JSON is canonical for ordered maps, including non-finite
        // floats which do not have reflexive equality in Rust.
        if encoded(&before)? != encoded(&after)? {
            changes.push(Change {
                property: name.clone(),
                before: before.cloned(),
                after: after.cloned(),
            });
        }
    }
    Ok(changes)
}

impl Group {
    fn new(status: Status, reason: &str, rule: Option<usize>, key: Option<Value>) -> Self {
        Self {
            status,
            reason: reason.into(),
            rule,
            key,
            baseline: Vec::new(),
            candidate: Vec::new(),
            changes: Vec::new(),
        }
    }

    fn push(&mut self, candidate: bool, member: Member) {
        if candidate {
            self.candidate.push(member);
        } else {
            self.baseline.push(member);
        }
    }

    fn classify(&mut self, complete: bool) -> Result<(), String> {
        match (&self.baseline[..], &self.candidate[..]) {
            ([a], [b]) => {
                let (left, right) = match (&a.value, &b.value) {
                    (Value::Node(a), Value::Node(b)) => {
                        if a.labels.iter().collect::<BTreeSet<_>>() != b.labels.iter().collect() {
                            self.status = Status::Changed;
                            self.reason.push_str(" Labels differ.");
                        }
                        (&a.properties, &b.properties)
                    }
                    (Value::Relationship(a), Value::Relationship(b)) => {
                        (&a.properties, &b.properties)
                    }
                    _ => unreachable!("members are grouped by kind"),
                };
                self.changes = changes(left, right)?;
                if !self.changes.is_empty() {
                    self.status = Status::Changed;
                    self.reason.push_str(" Properties differ.");
                }
            }
            (_, []) | ([], _) if !complete => {
                self.status = Status::Unknown;
                self.reason.push_str(" Incomplete coverage.");
            }
            (_, []) => {
                self.status = Status::Removed;
                self.reason.push_str(" Only in baseline.");
            }
            ([], _) => {
                self.status = Status::Added;
                self.reason.push_str(" Only in candidate.");
            }
            _ => {
                self.status = Status::Ambiguous;
                self.reason.push_str(" Multiple possible counterparts.");
            }
        }
        Ok(())
    }
}

fn key(node: &Node, rule: &Rule) -> Result<Value, &'static str> {
    let value = match node.properties.get(&rule.property) {
        None => return Err("Missing key."),
        Some(Value::Null) => return Err("Null key."),
        Some(Value::Node(_) | Value::Relationship(_) | Value::Path(_)) => {
            return Err("Graph elements are not property keys.");
        }
        Some(value) => value,
    };
    match rule.mode {
        Mode::Exact => Ok(value.clone()),
        Mode::Normalized => normalize(value)
            .map(Value::String)
            .ok_or("Normalized names need non-blank text."),
    }
}

type NodeIndex = BTreeMap<(usize, String), Group>;

fn index_nodes(
    side: &Side,
    candidate: bool,
    nodes: Vec<Node>,
    index: &mut NodeIndex,
    unresolved: &mut Vec<Group>,
) -> Result<(), String> {
    for node in nodes {
        let mut rules = side
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| node.labels.contains(&r.label));
        let result = match (rules.next(), rules.next()) {
            (None, _) => Err((None, Status::Unknown, "No label mapping.")),
            (Some((i, r)), None) => key(&node, r)
                .map(|value| (i, value))
                .map_err(|reason| (Some(i), Status::Unknown, reason)),
            _ => Err((None, Status::Ambiguous, "Multiple label mappings.")),
        };
        let member = Member {
            element: side.source.node(node.id),
            value: Value::Node(node),
        };
        match result {
            Ok((i, value)) => {
                let group = index.entry((i, encoded(&value)?)).or_insert_with(|| {
                    let reason = match side.rules[i].mode {
                        Mode::Exact => "Exact typed key.",
                        Mode::Normalized => "Normalized name.",
                    };
                    Group::new(Status::Unchanged, reason, Some(i), Some(value))
                });
                group.push(candidate, member);
            }
            Err((rule, status, reason)) => {
                let mut group = Group::new(status, reason, rule, None);
                group.push(candidate, member);
                unresolved.push(group);
            }
        }
    }
    Ok(())
}

// These are group indices, never source IDs. Each edge stores two indices,
// even if its endpoints have very large property keys.
type Directed = (usize, String, usize);

#[derive(Default)]
struct Parallel {
    // First cancel exact property multisets. Only a single remaining pair
    // can safely be described as a property edit.
    properties: BTreeMap<String, [Vec<Member>; 2]>,
    seen: [bool; 2],
}

impl Parallel {
    fn append(
        self,
        out: &mut Vec<Group>,
        complete: bool,
        reverse: [bool; 2],
    ) -> Result<(), String> {
        let reason = "Mapped endpoints, type and direction.";
        let mut rest = Group::new(Status::Unchanged, reason, None, None);
        for [mut baseline, mut candidate] in self.properties.into_values() {
            let shared = baseline.len().min(candidate.len());
            for (a, b) in baseline.drain(..shared).zip(candidate.drain(..shared)) {
                let mut group = Group::new(Status::Unchanged, reason, None, None);
                group.baseline.push(a);
                group.candidate.push(b);
                out.push(group);
            }
            rest.baseline.extend(baseline);
            rest.candidate.extend(candidate);
        }
        if !rest.baseline.is_empty() && !rest.candidate.is_empty() {
            rest.classify(complete)?;
            out.push(rest);
        } else {
            for (side, members) in [rest.baseline, rest.candidate].into_iter().enumerate() {
                for member in members {
                    let mut group = Group::new(Status::Unchanged, reason, None, None);
                    group.push(side == 1, member);
                    group.classify(complete)?;
                    if reverse[1 - side] {
                        group
                            .reason
                            .push_str(" Reverse direction observed on the other side.");
                    }
                    out.push(group);
                }
            }
        }
        Ok(())
    }
}

fn graph(side: &Side) -> Result<Graph, String> {
    let mut graph = Graph::from_values(side.rows.iter().flatten());
    if graph.nodes.len() + graph.relationships.len() > MAX_ELEMENTS {
        return Err(format!(
            "Narrow the query to {MAX_ELEMENTS} elements per side."
        ));
    }
    graph.nodes.sort_unstable_by_key(|n| n.id);
    graph.relationships.sort_unstable_by_key(|r| r.id);
    Ok(graph)
}

// In-memory captures may bypass the Wasm JSON entry point. Check their
// serialized budget without allocating another copy of either observation.
struct Budget(usize);

impl std::io::Write for Budget {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| std::io::Error::other("Narrow the comparison to 16 MiB of results."))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn validate(input: &Input) -> Result<(), String> {
    let a = &input.baseline.rules;
    let b = &input.candidate.rules;
    if a.is_empty() || a.len() > MAX_RULES || a.len() != b.len() {
        return Err(format!(
            "Specify 1 to {MAX_RULES} corresponding label mappings on both sides."
        ));
    }
    if a.iter().zip(b).any(|(l, r)| l.mode != r.mode) {
        return Err("Choose the same key mode on both sides of each mapping.".into());
    }
    for side in [&input.baseline, &input.candidate] {
        if side.version.trim().is_empty() {
            return Err("Specify an observation version on both sides.".into());
        }
        let mut labels = BTreeSet::new();
        for rule in &side.rules {
            if rule.label.is_empty() || rule.property.is_empty() || !labels.insert(&rule.label) {
                return Err("Specify one key property per distinct label.".into());
            }
        }
    }
    serde_json::to_writer(Budget(MAX_BYTES), input).map_err(|e| e.to_string())
}

/// Compare the graphs returned in the two sets of rows. The caller chooses
/// compatible result scopes and marks a partial observation incomplete.
/// Two versions of the same source are deliberately indexed independently.
pub fn compare(input: &Input) -> Result<Report, String> {
    validate(input)?;
    let baseline = input.baseline.observation();
    let candidate = input.candidate.observation();
    let complete = baseline.complete && candidate.complete;
    let a = graph(&input.baseline)?;
    let b = graph(&input.candidate)?;
    let mut index = NodeIndex::new();
    let mut unknown = Vec::new();
    index_nodes(&input.baseline, false, a.nodes, &mut index, &mut unknown)?;
    index_nodes(&input.candidate, true, b.nodes, &mut index, &mut unknown)?;

    let mut endpoints = [BTreeMap::new(), BTreeMap::new()];
    let mut nodes = Vec::new();
    for mut group in index.into_values() {
        if group.baseline.len() > 1 || group.candidate.len() > 1 {
            group.status = Status::Ambiguous;
            group.reason.push_str(" Duplicate key.");
        } else {
            group.classify(complete)?;
            for (side, members) in [&group.baseline, &group.candidate].into_iter().enumerate() {
                if let Some(member) = members.first() {
                    endpoints[side].insert(member.element.id, nodes.len());
                }
            }
        }
        nodes.push(group);
    }
    nodes.extend(unknown);

    let mut edges = BTreeMap::<Directed, Parallel>::new();
    let mut relationships = Vec::new();
    for (side, (source, records)) in [
        (baseline.source, a.relationships),
        (candidate.source, b.relationships),
    ]
    .into_iter()
    .enumerate()
    {
        let ids = &endpoints[side];
        for edge in records {
            let element = source.relationship(&edge)[1];
            if let (Some(&start), Some(&end)) = (ids.get(&edge.start), ids.get(&edge.end)) {
                let key = (start, edge.rel_type.clone(), end);
                let parallel = edges.entry(key).or_default();
                parallel.seen[side] = true;
                parallel
                    .properties
                    .entry(encoded(&edge.properties)?)
                    .or_default()[side]
                    .push(Member {
                        element,
                        value: Value::Relationship(edge),
                    });
            } else {
                let mut group = Group::new(
                    Status::Unknown,
                    "Missing or ambiguous endpoint.",
                    None,
                    None,
                );
                group.push(
                    side == 1,
                    Member {
                        element,
                        value: Value::Relationship(edge),
                    },
                );
                relationships.push(group);
            }
        }
    }
    let mut reverses = BTreeMap::new();
    for ((start, kind, end), group) in &edges {
        if start != end {
            reverses.insert((*end, kind.clone(), *start), group.seen);
        }
    }
    for (key, parallel) in edges {
        parallel.append(
            &mut relationships,
            complete,
            reverses.remove(&key).unwrap_or_default(),
        )?;
    }

    Ok(Report {
        baseline,
        candidate,
        nodes,
        relationships,
    })
}

#[cfg(test)]
mod tests;
