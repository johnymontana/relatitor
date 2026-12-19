//! Exploring the Query graph beyond the rows a statement returned (issue #33):
//! neighbours added by an expansion, elements removed from the view, labels
//! hidden from the legend, and nodes pinned where they were dropped.
//!
//! The graph the Query tab shows is worked out, never edited in place: the
//! result's graph, plus what was added, minus what was removed, with the pins
//! applied ([`explored_graph`]), and then without the nodes of hidden labels
//! ([`visible`]). A restyle, a reload of the page or the same result again
//! therefore never loses an added node or brings back a removed one by
//! accident. A different result starts a new exploration that keeps only the
//! hidden labels, the colouring and a composed graph's store
//! ([`Exploration::for_new_result`], issue #281). [`changes`] gives the smallest set of additions and removals that
//! takes the graph showing to the graph wanted, so the nodes in both keep
//! their places and their selection.
//!
//! Nothing here reads the store or writes to it: removing from the view and
//! hiding a label change only an [`Exploration`]. Expanding a node reads its
//! neighbours through the session (`crate::inspect::expand`), and the app adds
//! what that returns here.
//!
//! Pure, with no UI dependency (ADR-0004), so it is tested on every platform.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::bridge::Target;
use super::model::{
    GraphModel, GraphNode, GraphRelationship, LABEL_SLOTS, NodePosition, Point, Selection,
};
use super::provenance::contributed_by;
use super::result_view::{LegendChip, ResultGraph, graph_of};
use super::style::{Colouring, Legend};
use crate::result::{self, group_thousands};
use crate::settings::DatabasePreferences;

/// The most relationships, each with the node at its other end, one expansion
/// adds. Enough to see a node's surroundings, few enough to stay
/// readable.
pub const EXPAND_LIMIT: usize = 100;

/// Above this many nodes in view, an expansion asks first. About
/// where NVL's force layout stops being readable at a glance.
pub const VIEW_NODE_LIMIT: usize = 1_000;

/// Which of a node's relationships an expansion follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Every relationship, either way.
    #[default]
    Both,
    /// Those that start at the node. A self-loop is outgoing.
    Outgoing,
    /// Those that end at the node and do not start there.
    Incoming,
}

impl Direction {
    /// The direction of a group of relationships: outgoing when the node is
    /// the start.
    pub fn of(outgoing: bool) -> Self {
        if outgoing {
            Self::Outgoing
        } else {
            Self::Incoming
        }
    }
}

/// What the user changed in the Query graph since the last result. See the
/// module documentation. A different result keeps only the hidden labels,
/// the colouring and the store ([`Exploration::for_new_result`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exploration {
    /// Nodes and relationships added by expansions and from the inspector,
    /// each once, in the order they were added.
    added: result::Graph,
    removed_nodes: BTreeSet<String>,
    removed_relationships: BTreeSet<String>,
    hidden_labels: BTreeSet<String>,
    /// Where nodes were dropped, by id. A node hidden and shown again, or
    /// added again after a restyle, comes back there.
    pins: HashMap<String, Point>,
    /// How the graph is coloured; resolved for the database when drawn.
    /// Kept for the session only, never saved.
    colouring: Colouring,
    /// The store letter whose contribution a composed graph shows, or every
    /// store. Kept for the session only, never saved.
    store: Option<String>,
}

impl Exploration {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds nodes and relationships to the view, each once by id. An element
    /// removed from the view earlier comes back.
    pub fn add(&mut self, nodes: &[result::Node], relationships: &[result::Relationship]) {
        let mut known: HashSet<i64> = self.added.nodes.iter().map(|n| n.id).collect();
        for node in nodes {
            self.removed_nodes.remove(&node.id.to_string());
            if known.insert(node.id) {
                self.added.nodes.push(node.clone());
            }
        }
        let mut known: HashSet<i64> = self.added.relationships.iter().map(|r| r.id).collect();
        for rel in relationships {
            self.removed_relationships.remove(&rel.id.to_string());
            if known.insert(rel.id) {
                self.added.relationships.push(rel.clone());
            }
        }
    }

    /// What was added, in order.
    pub fn added(&self) -> &result::Graph {
        &self.added
    }

    /// Removes the elements of `selection` from the view. A removed node
    /// takes its relationships with it. The store is not touched.
    pub fn remove(&mut self, selection: &Selection) {
        self.removed_nodes.extend(selection.nodes.iter().cloned());
        self.removed_relationships
            .extend(selection.relationships.iter().cloned());
    }

    /// Whether node `id` was removed from the view.
    pub fn is_removed(&self, id: &str) -> bool {
        self.removed_nodes.contains(id)
    }

    /// Remove from view applies both to count sources and to the render
    /// model. Hidden labels only apply when choosing what to render.
    fn excludes_node(&self, id: &str, labels: Option<&[String]>) -> bool {
        self.is_removed(id) || labels.is_some_and(|labels| is_hidden_node(labels, self))
    }

    fn excludes_relationship(&self, id: &str) -> bool {
        self.removed_relationships.contains(id)
    }

    /// Hides the nodes of `label`. Returns false when it was hidden already.
    pub fn hide_label(&mut self, label: &str) -> bool {
        self.hidden_labels.insert(label.to_owned())
    }

    /// Shows the nodes of `label` again. Returns false when it was not hidden.
    pub fn show_label(&mut self, label: &str) -> bool {
        self.hidden_labels.remove(label)
    }

    pub fn colouring(&self) -> Colouring {
        self.colouring
    }

    pub fn set_status_colouring(&mut self, colouring: Colouring) {
        self.colouring = colouring;
    }

    pub fn store(&self) -> Option<&str> {
        self.store.as_deref()
    }

    /// Shows only what the store with `letter` contributed, or every store
    /// with None.
    pub fn set_store(&mut self, letter: Option<String>) {
        self.store = letter;
    }

    pub fn is_hidden(&self, label: &str) -> bool {
        self.hidden_labels.contains(label)
    }

    pub fn hidden_labels(&self) -> &BTreeSet<String> {
        &self.hidden_labels
    }

    /// Records where nodes were dropped.
    pub fn record_pins(&mut self, positions: &[NodePosition]) {
        for p in positions {
            self.pins.insert(p.id.clone(), Point { x: p.x, y: p.y });
        }
    }

    /// Where node `id` was dropped, if it was.
    pub fn pin(&self, id: &str) -> Option<Point> {
        self.pins.get(id).copied()
    }

    /// Forgets every pin, for a layout run again.
    pub fn unpin_all(&mut self) {
        self.pins.clear();
    }

    /// Whether nothing was changed since the result.
    pub fn is_empty(&self) -> bool {
        self.added.nodes.is_empty()
            && self.added.relationships.is_empty()
            && self.removed_nodes.is_empty()
            && self.removed_relationships.is_empty()
            && self.hidden_labels.is_empty()
            && self.pins.is_empty()
    }

    /// Forgets everything: the view is the result again.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The exploration a different result starts with (issue #281): the
    /// hidden labels stay hidden, while what was added, removed and pinned
    /// belonged to the graph before and is dropped.
    pub fn for_new_result(&self) -> Exploration {
        Exploration {
            hidden_labels: self.hidden_labels.clone(),
            colouring: self.colouring,
            store: self.store.clone(),
            ..Self::default()
        }
    }
}

/// Gives every label in `hidden` that has no chip in `legend` a chip with no
/// nodes, so that a hidden label can be shown again when the graph holds none
/// of it (issue #281). Those chips come after the graph's own, by name, in
/// the label's saved slot or else the neutral. In a legend coloured by a
/// property they go with the other labels; the coloured label keeps its own
/// chip at the head.
pub fn keep_hidden_chips(
    legend: &mut Legend,
    hidden: &BTreeSet<String>,
    prefs: Option<&DatabasePreferences>,
) {
    let (chips, coloured) = match legend {
        Legend::Labels(chips) | Legend::Status { labels: chips, .. } => (chips, None),
        Legend::Groups { label, labels, .. } | Legend::Amounts { label, labels, .. } => {
            (labels, Some(label.as_str()))
        }
    };
    for label in hidden {
        if Some(label.as_str()) == coloured || chips.iter().any(|c| c.label == *label) {
            continue;
        }
        let slot = prefs
            .and_then(|p| p.label_colours.slot(label))
            .map_or(LABEL_SLOTS, |s| s.graph_slot());
        chips.push(LegendChip {
            label: label.clone(),
            slot,
            count: 0,
        });
    }
}

/// `base`, the result's graph, merged with what `exploration` added, without
/// what it removed. Each element once, the result's first.
pub fn merged(base: &result::Graph, exploration: &Exploration) -> result::Graph {
    let mut graph = expanded(base, exploration);
    if !exploration.removed_nodes.is_empty() {
        graph
            .nodes
            .retain(|node| !exploration.excludes_node(&node.id.to_string(), None));
    }
    if !exploration.removed_relationships.is_empty() {
        graph
            .relationships
            .retain(|rel| !exploration.excludes_relationship(&rel.id.to_string()));
    }
    graph
}

/// Include removed elements while counting pending edits. Their visibility
/// cannot change the stage, including edges whose endpoints were removed.
/// A composed graph showing one store leaves out what that store did not
/// contribute.
fn expanded(base: &result::Graph, exploration: &Exploration) -> result::Graph {
    let mut nodes = Vec::with_capacity(base.nodes.len() + exploration.added.nodes.len());
    let mut seen = HashSet::new();
    for node in base.nodes.iter().chain(&exploration.added.nodes) {
        if seen.insert(node.id) {
            nodes.push(node.clone());
        }
    }
    let mut relationships = Vec::new();
    let mut seen = HashSet::new();
    for rel in base
        .relationships
        .iter()
        .chain(&exploration.added.relationships)
    {
        if seen.insert(rel.id) {
            relationships.push(rel.clone());
        }
    }
    if let Some(letter) = &exploration.store {
        nodes.retain(|n| contributed_by(&n.properties, letter));
        relationships.retain(|r| contributed_by(&r.properties, letter));
    }
    result::Graph {
        nodes,
        relationships,
    }
}

/// The Query graph for `base`, the result's graph, and `exploration`: the
/// merged graph ([`merged`]) drawn as the result view draws a result
/// ([`graph_of`]: saved colour slots, captions, sizes), with the pins
/// applied. The legend counts every label, hidden ones too, so a hidden
/// label keeps its chip. View removals are excluded from this count source;
/// a hidden label the graph holds none of has a chip
/// with no nodes ([`keep_hidden_chips`]). `composed` is whether the
/// database is composed, which resolves the exploration's colouring.
pub fn explored_graph(
    base: &result::Graph,
    exploration: &Exploration,
    prefs: Option<&DatabasePreferences>,
    composed: bool,
) -> ResultGraph {
    let count_source = merged(base, exploration);
    let mut graph = draw(&count_source, exploration, prefs, composed);
    keep_hidden_chips(&mut graph.legend, &exploration.hidden_labels, prefs);
    graph
}

/// All elements of the current result and its expansions, before applying
/// view-only filters. The edit preview builds its legend after projection,
/// counting every projected element even after a view removal.
pub(crate) fn before_visibility(
    base: &result::Graph,
    exploration: &Exploration,
    prefs: Option<&DatabasePreferences>,
    composed: bool,
) -> ResultGraph {
    let count_source = expanded(base, exploration);
    draw(&count_source, exploration, prefs, composed)
}

fn draw(
    elements: &result::Graph,
    exploration: &Exploration,
    prefs: Option<&DatabasePreferences>,
    composed: bool,
) -> ResultGraph {
    let colouring = exploration.colouring.resolve(composed);
    let mut graph = graph_of(elements, prefs, colouring);
    if !exploration.pins.is_empty() {
        let pinned: Vec<GraphNode> = graph
            .model
            .nodes()
            .iter()
            .filter_map(|n| {
                let at = exploration.pin(&n.id)?;
                Some(GraphNode {
                    pinned: Some(at),
                    ..n.clone()
                })
            })
            .collect();
        if !pinned.is_empty() {
            graph
                .model
                .update(pinned, Vec::new())
                .expect("every pinned node is in the model");
        }
    }
    graph
}

/// Whether a node with `labels` is hidden: it has labels and every one of
/// them is hidden. A node with one label still showing stays.
pub fn is_hidden_node(labels: &[String], exploration: &Exploration) -> bool {
    !labels.is_empty() && labels.iter().all(|l| exploration.is_hidden(l))
}

/// Hide labels, removed elements (including pending creations) and the
/// relationships of any hidden or removed node.
pub fn visible(full: &GraphModel, exploration: &Exploration) -> GraphModel {
    let mut model = full.clone();
    if exploration.hidden_labels.is_empty()
        && exploration.removed_nodes.is_empty()
        && exploration.removed_relationships.is_empty()
    {
        return model;
    }
    let hidden: Vec<String> = full
        .nodes()
        .iter()
        .filter(|n| exploration.excludes_node(&n.id, Some(&n.labels)))
        .map(|n| n.id.clone())
        .collect();
    let edges: Vec<_> = full
        .relationships()
        .iter()
        .filter(|r| exploration.excludes_relationship(&r.id))
        .map(|r| r.id.clone())
        .collect();
    model.remove(&hidden, &edges);
    model
}

/// What takes the graph showing to the graph wanted: the elements to remove
/// and those to add. Elements in both are left alone, so they keep their
/// places and their selection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewChanges {
    pub add_nodes: Vec<GraphNode>,
    pub add_relationships: Vec<GraphRelationship>,
    pub remove_nodes: Vec<String>,
    pub remove_relationships: Vec<String>,
}

impl ViewChanges {
    pub fn is_empty(&self) -> bool {
        self.add_nodes.is_empty()
            && self.add_relationships.is_empty()
            && self.remove_nodes.is_empty()
            && self.remove_relationships.is_empty()
    }
}

/// The changes from `current` to `target`, in each graph's order. Apply the
/// removals first, then the additions: every relationship added has both
/// ends in what is left or in what is added.
pub fn changes(current: &GraphModel, target: &GraphModel) -> ViewChanges {
    ViewChanges {
        add_nodes: target
            .nodes()
            .iter()
            .filter(|n| current.node(&n.id).is_none())
            .cloned()
            .collect(),
        add_relationships: target
            .relationships()
            .iter()
            .filter(|r| current.relationship(&r.id).is_none())
            .cloned()
            .collect(),
        remove_nodes: current
            .nodes()
            .iter()
            .filter(|n| target.node(&n.id).is_none())
            .map(|n| n.id.clone())
            .collect(),
        remove_relationships: current
            .relationships()
            .iter()
            .filter(|r| target.relationship(&r.id).is_none())
            .map(|r| r.id.clone())
            .collect(),
    }
}

/// An expansion that could take the view past its limit, so it asks first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpandWarning {
    /// The nodes in view now.
    pub in_view: usize,
    /// The most nodes the expansion can add.
    pub at_most: usize,
    /// The limit it would pass.
    pub limit: usize,
}

impl ExpandWarning {
    /// What the confirmation says: `This can add up to 100 nodes; the view
    /// would hold 1,050, above 1,000.`
    pub fn text(&self) -> String {
        format!(
            "This can add up to {} {}; the view would hold {}, above {}.",
            group_thousands(self.at_most),
            if self.at_most == 1 { "node" } else { "nodes" },
            group_thousands(self.in_view + self.at_most),
            group_thousands(self.limit),
        )
    }
}

/// A warning when adding up to `at_most` nodes to a view of `in_view` would
/// pass [`VIEW_NODE_LIMIT`].
pub fn expand_warning(in_view: usize, at_most: usize) -> Option<ExpandWarning> {
    expand_warning_above(in_view, at_most, VIEW_NODE_LIMIT)
}

/// As [`expand_warning`], with another limit.
pub fn expand_warning_above(in_view: usize, at_most: usize, limit: usize) -> Option<ExpandWarning> {
    (in_view.saturating_add(at_most) > limit).then_some(ExpandWarning {
        in_view,
        at_most,
        limit,
    })
}

/// How many nodes and relationships `model` holds.
pub fn view_counts(model: &GraphModel) -> (usize, usize) {
    (model.nodes().len(), model.relationships().len())
}

/// The count beside the graph tools: `120 nodes · 340 relationships in view`.
pub fn view_counts_text(nodes: usize, relationships: usize) -> String {
    format!(
        "{} {} · {} {} in view",
        group_thousands(nodes),
        if nodes == 1 { "node" } else { "nodes" },
        group_thousands(relationships),
        if relationships == 1 {
            "relationship"
        } else {
            "relationships"
        },
    )
}

/// What the hover tip over an element says: a title and a second line. For
/// a node its full caption (from `captions`, else the drawn one) and its
/// labels; for a relationship its type and its two ends. None for an element
/// `model` does not hold.
pub fn hover_tip(
    model: &GraphModel,
    captions: &HashMap<String, String>,
    target: &Target,
) -> Option<(String, String)> {
    let caption_of = |id: &str| {
        captions
            .get(id)
            .cloned()
            .or_else(|| model.node(id).map(|n| n.caption.clone()))
            .unwrap_or_else(|| id.to_owned())
    };
    let rel_id = match target {
        Target::Relationship { id } => id,
        Target::Node { id } => {
            let n = model.node(id)?;
            let labels = if n.labels.is_empty() {
                "No label".to_owned()
            } else {
                n.labels.join(" · ")
            };
            return Some((caption_of(id), labels));
        }
    };
    let r = model.relationship(rel_id)?;
    Some((
        r.rel_type.clone(),
        format!("{} → {}", caption_of(&r.from), caption_of(&r.to)),
    ))
}

#[cfg(test)]
mod tests;
