//! The graph model: what the graph surface shows, held in Rust (ADR-0009).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use super::bridge::{Layout, ToPage};
use crate::result::{self, Value};
#[cfg(not(target_arch = "wasm32"))]
use crate::settings::LabelColours;

/// A node's size when nothing sets one, in NVL's units (its own default).
pub const DEFAULT_NODE_SIZE: f64 = 25.;

/// How many label colour slots there are before the neutral (ADR-0017). Slot
/// `LABEL_SLOTS` and any after it draw in the neutral colour.
pub const LABEL_SLOTS: u32 = 8;

/// Node properties tried, in order, for a node's caption.
const CAPTION_KEYS: [&str; 3] = ["name", "title", "caption"];

/// A point in graph coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// Where a node is, in graph coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodePosition {
    pub id: String,
    pub x: f64,
    pub y: f64,
}

/// A node as the graph surface shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    /// The element id. Relate's integer ids are carried as text (see the module docs).
    pub id: String,
    pub labels: Vec<String>,
    pub caption: String,
    /// The label colour slot, counted from 0 (ADR-0017). The page takes the colour
    /// from the theme; slots from [`LABEL_SLOTS`] on share the neutral.
    pub slot: u32,
    pub size: f64,
    /// Where the node is held, if it is pinned. The layout leaves a pinned node alone.
    pub pinned: Option<Point>,
    /// The node's step on the amounts scale, 1 to 4, when its label is coloured
    /// by a number (issue #30). When set, the page draws the step's colour
    /// instead of the slot's.
    pub amount: Option<u8>,
}

/// A relationship as the graph surface shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphRelationship {
    pub id: String,
    /// The start node's id.
    pub from: String,
    /// The end node's id.
    pub to: String,
    #[serde(rename = "type")]
    pub rel_type: String,
    pub caption: String,
    /// The line width, in NVL's units (1 when nothing sets one).
    pub width: f64,
}

/// The selected nodes and relationships, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub nodes: Vec<String>,
    pub relationships: Vec<String>,
}

impl Selection {
    /// A selection of nodes only.
    pub fn of_nodes<S: Into<String>>(ids: impl IntoIterator<Item = S>) -> Self {
        Self {
            nodes: ids.into_iter().map(Into::into).collect(),
            relationships: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.relationships.is_empty()
    }
}

/// Why the model refused a change. A refused change leaves the model as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// An element with an empty id.
    EmptyId,
    /// An update names a node the model does not hold.
    UnknownNode(String),
    /// An update names a relationship the model does not hold.
    UnknownRelationship(String),
    /// A relationship whose start or end node is not in the graph.
    MissingEnd { relationship: String, node: String },
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyId => write!(f, "an element has an empty id"),
            Self::UnknownNode(id) => write!(f, "no node with id {id}"),
            Self::UnknownRelationship(id) => write!(f, "no relationship with id {id}"),
            Self::MissingEnd { relationship, node } => {
                write!(
                    f,
                    "relationship {relationship} ends at node {node}, which is not in the graph"
                )
            }
        }
    }
}

impl std::error::Error for ModelError {}

/// Label colour slots (ADR-0017). Labels take slots by node count when first
/// assigned; once a label has a slot it keeps it, and a label seen later takes the
/// next one.
///
/// Slots made [`from_colours`](Self::from_colours), a database's saved
/// assignment, are closed: a label not in them is neutral and takes no slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelSlots {
    slots: BTreeMap<String, u32>,
    /// Whether a label without a slot stays neutral instead of taking the next.
    closed: bool,
}

impl LabelSlots {
    /// Slots for the labels in `labels`, one entry per node: most nodes first, ties
    /// by name.
    pub fn assign<'a>(labels: impl IntoIterator<Item = &'a str>) -> Self {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for label in labels {
            *counts.entry(label).or_default() += 1;
        }
        let mut order: Vec<(&str, usize)> = counts.into_iter().collect();
        order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let mut slots = Self::default();
        for (label, _) in order {
            slots.slot(label);
        }
        slots
    }

    /// The saved assignment of a database (issue #30): each label in `colours`
    /// has its slot, and any other label is neutral ([`LABEL_SLOTS`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_colours(colours: &LabelColours) -> Self {
        Self {
            slots: colours
                .iter()
                .map(|(label, slot)| (label.to_owned(), slot.graph_slot()))
                .collect(),
            closed: true,
        }
    }

    /// The slot of `label`, giving it the next free one if it has none. In
    /// closed slots ([`from_colours`](Self::from_colours)) a label without one is
    /// neutral.
    pub fn slot(&mut self, label: &str) -> u32 {
        if self.closed {
            return self.slots.get(label).copied().unwrap_or(LABEL_SLOTS);
        }
        let next = u32::try_from(self.slots.len()).unwrap_or(u32::MAX);
        *self.slots.entry(label.to_string()).or_insert(next)
    }

    /// The slot of a node with these labels: its first label's, or the neutral if it
    /// has none.
    pub fn slot_for(&mut self, labels: &[String]) -> u32 {
        labels.first().map_or(LABEL_SLOTS, |label| self.slot(label))
    }
}

/// The graph Rust owns and the graph surface shows. See the module documentation.
///
/// Each change returns the command that shows it on the page. Nodes and relationships
/// keep the order they were added in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphModel {
    nodes: Vec<GraphNode>,
    node_index: HashMap<String, usize>,
    relationships: Vec<GraphRelationship>,
    relationship_index: HashMap<String, usize>,
    selection: Selection,
    slots: LabelSlots,
}

impl GraphModel {
    /// An empty graph.
    pub fn new() -> Self {
        Self::default()
    }

    /// The distinct nodes and relationships of a query result. Labels take colour
    /// slots by node count. A relationship whose start or end node is not in the
    /// result is left out: the surface can only draw both ends.
    pub fn from_result(graph: &result::Graph) -> Self {
        Self::from_result_with(
            graph,
            LabelSlots::assign(
                graph
                    .nodes
                    .iter()
                    .filter_map(|n| n.labels.first().map(String::as_str)),
            ),
        )
    }

    /// As [`from_result`](Self::from_result), with labels taking their colour from
    /// `slots`, such as a database's saved assignment
    /// ([`LabelSlots::from_colours`]).
    pub fn from_result_with(graph: &result::Graph, slots: LabelSlots) -> Self {
        let mut model = Self {
            slots,
            ..Self::default()
        };
        let nodes: Vec<GraphNode> = graph
            .nodes
            .iter()
            .map(|n| model.node_from_result(n))
            .collect();
        model.insert_nodes(nodes);
        let ids: HashSet<i64> = graph.nodes.iter().map(|n| n.id).collect();
        let relationships = graph
            .relationships
            .iter()
            .filter(|r| ids.contains(&r.start) && ids.contains(&r.end))
            .map(Self::relationship_from_result)
            .collect();
        model.insert_relationships(relationships);
        model
    }

    /// A result node as the surface shows it, with its label's slot (given one if
    /// the label is new) and a caption from its `name`, `title` or `caption`
    /// property, else its first label, else its id.
    pub fn node_from_result(&mut self, node: &result::Node) -> GraphNode {
        let caption = CAPTION_KEYS
            .iter()
            .find_map(|key| match node.properties.get(*key) {
                Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                _ => None,
            })
            .or_else(|| node.labels.first().cloned())
            .unwrap_or_else(|| node.id.to_string());
        GraphNode {
            id: node.id.to_string(),
            labels: node.labels.clone(),
            caption,
            slot: self.slots.slot_for(&node.labels),
            size: DEFAULT_NODE_SIZE,
            pinned: None,
            amount: None,
        }
    }

    /// A result relationship as the surface shows it, captioned with its type.
    pub fn relationship_from_result(rel: &result::Relationship) -> GraphRelationship {
        GraphRelationship {
            id: rel.id.to_string(),
            from: rel.start.to_string(),
            to: rel.end.to_string(),
            rel_type: rel.rel_type.clone(),
            caption: rel.rel_type.clone(),
            width: 1.,
        }
    }

    /// The label slots this graph uses.
    pub fn slots_mut(&mut self) -> &mut LabelSlots {
        &mut self.slots
    }

    pub fn nodes(&self) -> &[GraphNode] {
        &self.nodes
    }

    pub fn relationships(&self) -> &[GraphRelationship] {
        &self.relationships
    }

    pub fn node(&self, id: &str) -> Option<&GraphNode> {
        self.node_index.get(id).map(|&i| &self.nodes[i])
    }

    pub fn relationship(&self, id: &str) -> Option<&GraphRelationship> {
        self.relationship_index
            .get(id)
            .map(|&i| &self.relationships[i])
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// The whole graph and its selection, for a page that has just loaded or
    /// reloaded.
    pub fn snapshot(&self) -> ToPage {
        self.snapshot_with_layout(Layout::default(), Vec::new())
    }

    /// A tab's graph with its layout choice and any settled coordinates. These
    /// positions leave the graph's pins untouched.
    pub fn snapshot_with_layout(&self, layout: Layout, positions: Vec<NodePosition>) -> ToPage {
        ToPage::SetGraph {
            layout,
            positions,
            nodes: self.nodes.clone(),
            relationships: self.relationships.clone(),
            selection: self.selection.clone(),
        }
    }

    /// Adds nodes and relationships, replacing any with the same id. Each
    /// relationship's ends must be in the graph or among `nodes`.
    pub fn add(
        &mut self,
        nodes: Vec<GraphNode>,
        relationships: Vec<GraphRelationship>,
    ) -> Result<ToPage, ModelError> {
        let added: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
        self.check(&nodes, &relationships, |id| added.contains(id))?;
        self.insert_nodes(nodes.clone());
        self.insert_relationships(relationships.clone());
        Ok(ToPage::Add {
            nodes,
            relationships,
        })
    }

    /// Replaces nodes and relationships the graph already holds.
    pub fn update(
        &mut self,
        nodes: Vec<GraphNode>,
        relationships: Vec<GraphRelationship>,
    ) -> Result<ToPage, ModelError> {
        if let Some(n) = nodes.iter().find(|n| !self.node_index.contains_key(&n.id)) {
            return Err(ModelError::UnknownNode(n.id.clone()));
        }
        if let Some(r) = relationships
            .iter()
            .find(|r| !self.relationship_index.contains_key(&r.id))
        {
            return Err(ModelError::UnknownRelationship(r.id.clone()));
        }
        self.check(&nodes, &relationships, |_| false)?;
        self.insert_nodes(nodes.clone());
        self.insert_relationships(relationships.clone());
        Ok(ToPage::Update {
            nodes,
            relationships,
        })
    }

    /// Removes nodes and relationships by id. Removing a node removes its
    /// relationships too. Ids the graph does not hold are ignored; the command lists
    /// only what was removed. Removed elements leave the selection.
    pub fn remove(&mut self, node_ids: &[String], relationship_ids: &[String]) -> ToPage {
        let gone_nodes: HashSet<&str> = node_ids
            .iter()
            .map(String::as_str)
            .filter(|id| self.node_index.contains_key(*id))
            .collect();
        let named: HashSet<&str> = relationship_ids.iter().map(String::as_str).collect();
        let removed_relationships: Vec<String> = self
            .relationships
            .iter()
            .filter(|r| {
                named.contains(r.id.as_str())
                    || gone_nodes.contains(r.from.as_str())
                    || gone_nodes.contains(r.to.as_str())
            })
            .map(|r| r.id.clone())
            .collect();
        let removed_nodes: Vec<String> = self
            .nodes
            .iter()
            .filter(|n| gone_nodes.contains(n.id.as_str()))
            .map(|n| n.id.clone())
            .collect();

        let rels: HashSet<&str> = removed_relationships.iter().map(String::as_str).collect();
        let nodes: HashSet<&str> = removed_nodes.iter().map(String::as_str).collect();
        self.relationships.retain(|r| !rels.contains(r.id.as_str()));
        self.nodes.retain(|n| !nodes.contains(n.id.as_str()));
        self.selection
            .nodes
            .retain(|id| !nodes.contains(id.as_str()));
        self.selection
            .relationships
            .retain(|id| !rels.contains(id.as_str()));
        self.reindex();
        ToPage::Remove {
            nodes: removed_nodes,
            relationships: removed_relationships,
        }
    }

    /// Selects exactly these elements. Ids the graph does not hold and repeats are
    /// dropped.
    pub fn select(&mut self, selection: Selection) -> ToPage {
        self.selection = self.normalize(selection);
        ToPage::SetSelection {
            selection: self.selection.clone(),
        }
    }

    /// Records a selection the user made on the page. Returns whether it changed.
    pub fn record_selection(&mut self, selection: Selection) -> bool {
        let selection = self.normalize(selection);
        let changed = selection != self.selection;
        self.selection = selection;
        changed
    }

    /// Records where the user dragged nodes: each is pinned there. Ids the graph does
    /// not hold are ignored.
    pub fn record_moves(&mut self, positions: &[NodePosition]) {
        for p in positions {
            if let Some(&i) = self.node_index.get(&p.id) {
                self.nodes[i].pinned = Some(Point { x: p.x, y: p.y });
            }
        }
    }

    /// Lets every pinned node go, so the layout places it again (issue #33).
    /// Returns the ids of the nodes that were pinned.
    pub fn unpin_all(&mut self) -> Vec<String> {
        let mut freed = Vec::new();
        for node in &mut self.nodes {
            if node.pinned.take().is_some() {
                freed.push(node.id.clone());
            }
        }
        freed
    }

    fn check(
        &self,
        nodes: &[GraphNode],
        relationships: &[GraphRelationship],
        also_present: impl Fn(&str) -> bool,
    ) -> Result<(), ModelError> {
        if nodes.iter().any(|n| n.id.is_empty()) || relationships.iter().any(|r| r.id.is_empty()) {
            return Err(ModelError::EmptyId);
        }
        for r in relationships {
            for end in [&r.from, &r.to] {
                if !self.node_index.contains_key(end) && !also_present(end) {
                    return Err(ModelError::MissingEnd {
                        relationship: r.id.clone(),
                        node: end.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    fn insert_nodes(&mut self, nodes: Vec<GraphNode>) {
        for node in nodes {
            match self.node_index.get(&node.id) {
                Some(&i) => self.nodes[i] = node,
                None => {
                    self.node_index.insert(node.id.clone(), self.nodes.len());
                    self.nodes.push(node);
                }
            }
        }
    }

    fn insert_relationships(&mut self, relationships: Vec<GraphRelationship>) {
        for rel in relationships {
            match self.relationship_index.get(&rel.id) {
                Some(&i) => self.relationships[i] = rel,
                None => {
                    self.relationship_index
                        .insert(rel.id.clone(), self.relationships.len());
                    self.relationships.push(rel);
                }
            }
        }
    }

    fn reindex(&mut self) {
        self.node_index = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.clone(), i))
            .collect();
        self.relationship_index = self
            .relationships
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.clone(), i))
            .collect();
    }

    fn normalize(&self, selection: Selection) -> Selection {
        fn keep(ids: Vec<String>, known: impl Fn(&str) -> bool) -> Vec<String> {
            let mut seen = HashSet::new();
            ids.into_iter()
                .filter(|id| known(id) && seen.insert(id.clone()))
                .collect()
        }
        Selection {
            nodes: keep(selection.nodes, |id| self.node_index.contains_key(id)),
            relationships: keep(selection.relationships, |id| {
                self.relationship_index.contains_key(id)
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::{Map, Node, Relationship};

    fn node(id: &str, label: &str) -> GraphNode {
        GraphNode {
            id: id.into(),
            labels: vec![label.into()],
            caption: id.into(),
            slot: 0,
            size: DEFAULT_NODE_SIZE,
            pinned: None,
            amount: None,
        }
    }

    fn rel(id: &str, from: &str, to: &str) -> GraphRelationship {
        GraphRelationship {
            id: id.into(),
            from: from.into(),
            to: to.into(),
            rel_type: "LINKS".into(),
            caption: "LINKS".into(),
            width: 1.,
        }
    }

    fn triangle() -> GraphModel {
        let mut model = GraphModel::new();
        model
            .add(
                vec![node("a", "A"), node("b", "A"), node("c", "B")],
                vec![
                    rel("ab", "a", "b"),
                    rel("bc", "b", "c"),
                    rel("ca", "c", "a"),
                ],
            )
            .unwrap();
        model
    }

    fn ids<T>(items: &[T], id: impl Fn(&T) -> &str) -> Vec<&str> {
        items.iter().map(id).collect()
    }

    #[test]
    fn labels_take_slots_by_node_count_then_name() {
        let mut slots = LabelSlots::assign(["River", "City", "Country", "City", "River"]);
        assert_eq!(slots.slot("City"), 0);
        assert_eq!(slots.slot("River"), 1);
        assert_eq!(slots.slot("Country"), 2);
        // A label seen later takes the next slot, and the others keep theirs.
        assert_eq!(slots.slot("New"), 3);
        assert_eq!(slots.slot("City"), 0);
        assert_eq!(slots.slot_for(&[]), LABEL_SLOTS);
        assert_eq!(slots.slot_for(&["River".into(), "City".into()]), 1);
    }

    #[test]
    fn saved_colours_are_closed_slots() {
        use crate::settings::ColourSlot;
        let colours: LabelColours = [("City".to_owned(), ColourSlot::new(3).unwrap())]
            .into_iter()
            .collect();
        let mut slots = LabelSlots::from_colours(&colours);
        assert_eq!(slots.slot("City"), 3);
        // A label not saved is neutral, and asking again does not give it a slot.
        assert_eq!(slots.slot("River"), LABEL_SLOTS);
        assert_eq!(slots.slot("River"), LABEL_SLOTS);
        assert_eq!(slots, LabelSlots::from_colours(&colours));
    }

    #[test]
    fn adding_keeps_order_and_replaces_by_id() {
        let mut model = triangle();
        assert_eq!(ids(model.nodes(), |n| &n.id), ["a", "b", "c"]);
        let mut renamed = node("b", "A");
        renamed.caption = "Bee".into();
        let cmd = model.add(vec![renamed.clone()], vec![]).unwrap();
        assert_eq!(
            cmd,
            ToPage::Add {
                nodes: vec![renamed],
                relationships: vec![]
            }
        );
        assert_eq!(model.nodes().len(), 3);
        assert_eq!(model.node("b").unwrap().caption, "Bee");
    }

    #[test]
    fn a_relationship_needs_both_ends() {
        let mut model = triangle();
        let before = model.clone();
        assert_eq!(
            model.add(vec![], vec![rel("ax", "a", "x")]),
            Err(ModelError::MissingEnd {
                relationship: "ax".into(),
                node: "x".into()
            })
        );
        assert_eq!(model, before, "a refused change leaves the model alone");
        // An end added in the same change is fine.
        model
            .add(vec![node("x", "C")], vec![rel("ax", "a", "x")])
            .unwrap();
        assert_eq!(model.relationships().len(), 4);
        assert_eq!(
            model.add(vec![node("", "C")], vec![]),
            Err(ModelError::EmptyId)
        );
    }

    #[test]
    fn updates_must_name_known_elements() {
        let mut model = triangle();
        assert_eq!(
            model.update(vec![node("zz", "A")], vec![]),
            Err(ModelError::UnknownNode("zz".into()))
        );
        assert_eq!(
            model.update(vec![], vec![rel("zz", "a", "b")]),
            Err(ModelError::UnknownRelationship("zz".into()))
        );
        let mut big = node("a", "A");
        big.size = 60.;
        let cmd = model.update(vec![big.clone()], vec![]).unwrap();
        assert!(matches!(cmd, ToPage::Update { .. }));
        assert_eq!(model.node("a"), Some(&big));
    }

    #[test]
    fn removing_a_node_removes_its_relationships_and_selection() {
        let mut model = triangle();
        model.select(Selection {
            nodes: vec!["a".into(), "c".into()],
            relationships: vec!["ab".into(), "bc".into()],
        });
        let cmd = model.remove(&["a".into(), "nope".into()], &["bc".into()]);
        assert_eq!(
            cmd,
            ToPage::Remove {
                nodes: vec!["a".into()],
                relationships: vec!["ab".into(), "bc".into(), "ca".into()]
            }
        );
        assert_eq!(ids(model.nodes(), |n| &n.id), ["b", "c"]);
        assert!(model.relationships().is_empty());
        assert_eq!(model.selection(), &Selection::of_nodes(["c"]));
        // The index follows the removal.
        assert_eq!(model.node("c").unwrap().id, "c");
        assert!(model.node("a").is_none());
    }

    #[test]
    fn selection_keeps_known_ids_once() {
        let mut model = triangle();
        let cmd = model.select(Selection {
            nodes: vec!["b".into(), "zz".into(), "b".into()],
            relationships: vec!["ca".into()],
        });
        let want = Selection {
            nodes: vec!["b".into()],
            relationships: vec!["ca".into()],
        };
        assert_eq!(
            cmd,
            ToPage::SetSelection {
                selection: want.clone()
            }
        );
        assert_eq!(model.selection(), &want);
        assert!(!model.record_selection(want));
        assert!(model.record_selection(Selection::default()));
        assert!(model.selection().is_empty());
    }

    #[test]
    fn moved_nodes_are_pinned_and_in_the_snapshot() {
        let mut model = triangle();
        model.record_moves(&[
            NodePosition {
                id: "a".into(),
                x: 10.,
                y: -4.5,
            },
            NodePosition {
                id: "zz".into(),
                x: 0.,
                y: 0.,
            },
        ]);
        assert_eq!(
            model.node("a").unwrap().pinned,
            Some(Point { x: 10., y: -4.5 })
        );
        model.select(Selection::of_nodes(["a"]));
        let ToPage::SetGraph {
            nodes,
            relationships,
            selection,
            positions,
            ..
        } = model.snapshot()
        else {
            panic!("a snapshot is a setGraph command");
        };
        assert!(positions.is_empty());
        assert_eq!(nodes, model.nodes());
        assert_eq!(relationships, model.relationships());
        assert_eq!(selection, Selection::of_nodes(["a"]));
        // Unpinning frees exactly the pinned nodes.
        assert_eq!(model.unpin_all(), ["a"]);
        assert!(model.nodes().iter().all(|n| n.pinned.is_none()));
        assert!(model.unpin_all().is_empty());
    }

    #[test]
    fn a_result_becomes_a_model_with_string_ids() {
        let big = (1_i64 << 53) + 1;
        let person = |id: i64, name: Option<&str>| Node {
            id,
            labels: vec!["Person".into()],
            properties: name
                .map(|n| Map::from([("name".to_owned(), Value::String(n.into()))]))
                .unwrap_or_default(),
        };
        let graph = result::Graph {
            nodes: vec![
                person(big, Some("Ada")),
                person(2, None),
                Node {
                    id: 3,
                    labels: vec!["City".into()],
                    properties: Map::new(),
                },
                Node {
                    id: 4,
                    labels: vec![],
                    properties: Map::new(),
                },
            ],
            relationships: vec![
                Relationship {
                    id: 10,
                    start: big,
                    end: 3,
                    rel_type: "LIVES_IN".into(),
                    properties: Map::new(),
                },
                Relationship {
                    id: 11,
                    start: 2,
                    end: 99,
                    rel_type: "KNOWS".into(),
                    properties: Map::new(),
                },
            ],
        };
        let model = GraphModel::from_result(&graph);
        let ada = model
            .node("9007199254740993")
            .expect("the id is kept exactly");
        assert_eq!(ada.caption, "Ada");
        assert_eq!(ada.slot, 0, "Person has the most nodes");
        assert_eq!(model.node("2").unwrap().caption, "Person");
        assert_eq!(model.node("3").unwrap().slot, 1);
        assert_eq!(model.node("4").unwrap().slot, LABEL_SLOTS);
        assert_eq!(model.node("4").unwrap().caption, "4");
        // The relationship to a node outside the result is left out.
        assert_eq!(ids(model.relationships(), |r| &r.id), ["10"]);
        assert_eq!(model.relationship("10").unwrap().from, "9007199254740993");
    }
}
