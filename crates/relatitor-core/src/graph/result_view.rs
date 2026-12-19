//! A query result as the Query tab's graph shows it (issue #24): the graph
//! model with a caption per label, the legend, and the selections the legend,
//! the search and the inspector make.
//!
//! Everything here is pure, so it is tested on every platform; the app draws
//! it on the graph surface (ADR-0009, ADR-0047).
//!
//! Captions are chosen per label: for each label, the first name-like
//! property that most of that label's nodes carry, trying
//! [`result::CAPTION_KEYS`] first and then other properties whose key holds
//! `name` or `title`. A node shows its label's key when it has it, and
//! otherwise what [`GraphModel::from_result`] gave it (its `name`, `title` or
//! `caption`, else its first label, else its id). The caption on the node is
//! cut to [`CAPTION_MAX_CHARS`]; the full text is kept for the search.
//!
//! A caption the saved graph style chooses for a label (issue #30) wins over
//! the inferred one.
//!
//! A node with several labels counts under its first label, the one that gives
//! its colour (ADR-0017), in the legend; selecting a label selects every node
//! that carries it.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::model::{GraphModel, LabelSlots, Selection};
use super::style::{self, Legend};
use crate::result::{self, ResultSet, Value};
use crate::settings::DatabasePreferences;
use crate::shell::{Selected, SelectedElements};

/// The longest caption drawn on a node, in characters, the ellipsis included.
pub const CAPTION_MAX_CHARS: usize = 24;

/// `text` cut to at most `max` characters, ending in `…` when it was cut.
/// Cuts between characters, never inside one.
pub fn truncate_caption(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut cut: String = text.chars().take(max - 1).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    cut
}

/// A string property's text, when it is a non-empty string.
fn text_of<'a>(properties: &'a result::Map, key: &str) -> Option<&'a str> {
    match properties.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.as_str()),
        _ => None,
    }
}

/// Whether `key` reads as a name: it holds `name` or `title`, in any case.
fn name_like(key: &str) -> bool {
    let key = key.to_lowercase();
    key.contains("name") || key.contains("title")
}

/// The caption property of each label in `graph`, by the label's name. See the
/// module documentation. A label none of whose nodes has a name-like string
/// property has no entry.
pub fn caption_keys(graph: &result::Graph) -> BTreeMap<String, String> {
    let mut by_label: BTreeMap<&str, Vec<&result::Map>> = BTreeMap::new();
    for node in &graph.nodes {
        if let Some(label) = node.labels.first() {
            by_label.entry(label).or_default().push(&node.properties);
        }
    }
    let mut keys = BTreeMap::new();
    for (label, nodes) in by_label {
        // The candidates in order: the usual keys, then other name-like keys
        // these nodes carry, by name.
        let others: BTreeSet<&str> = nodes
            .iter()
            .flat_map(|props| props.keys())
            .map(String::as_str)
            .filter(|key| name_like(key) && !result::CAPTION_KEYS.contains(key))
            .collect();
        let candidates = result::CAPTION_KEYS.iter().copied().chain(others);
        let counted: Vec<(&str, usize)> = candidates
            .map(|key| {
                let n = nodes.iter().filter(|p| text_of(p, key).is_some()).count();
                (key, n)
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        // The first key most of the label's nodes have; failing that, the key
        // the most of them have, the earlier on a tie.
        let chosen = counted
            .iter()
            .find(|(_, n)| n * 2 > nodes.len())
            .or_else(|| counted.iter().min_by_key(|(_, n)| Reverse(*n)));
        if let Some((key, _)) = chosen {
            keys.insert(label.to_owned(), (*key).to_owned());
        }
    }
    keys
}

/// A result's graph, ready for the surface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResultGraph {
    /// The nodes, with captions cut for drawing, and the relationships whose
    /// two ends are in the result.
    pub model: GraphModel,
    /// Each node's full caption, by node id, for the search.
    pub captions: HashMap<String, String>,
    /// What the legend shows for this graph (issue #30).
    pub legend: Legend,
}

/// The graph of `rows`: every node and relationship in any cell, at any
/// depth. A relationship whose start or end node is not in the result is
/// left out.
///
/// With a database's preferences, labels take their saved colour slots
/// (ADR-0017), a label not in them is neutral, and the saved graph style is
/// applied ([`style::apply_style`]): captions, sizes, widths and colour by a
/// property. With none, as before the preferences are loaded or with no
/// settings store, labels take slots by node count in this result.
pub fn result_graph(rows: &ResultSet, prefs: Option<&DatabasePreferences>) -> ResultGraph {
    graph_of(&rows.graph(), prefs, None)
}

/// The graph of the elements in `graph`. See [`result_graph`].
/// `status_colouring` is the session's choice of colouring a composed graph
/// by status or by label ([`style::colours_by_status`]).
pub fn graph_of(
    graph: &result::Graph,
    prefs: Option<&DatabasePreferences>,
    status_colouring: Option<bool>,
) -> ResultGraph {
    let mut model = match prefs {
        Some(prefs) => {
            GraphModel::from_result_with(graph, LabelSlots::from_colours(&prefs.label_colours))
        }
        None => GraphModel::from_result(graph),
    };
    let mut keys = caption_keys(graph);
    // A caption chosen in the style wins over the one inferred.
    if let Some(prefs) = prefs {
        for (label, style) in &prefs.graph_style.labels {
            if let Some(key) = &style.caption {
                keys.insert(label.clone(), key.clone());
            }
        }
    }
    let mut captions = HashMap::with_capacity(graph.nodes.len());
    let mut changed = Vec::new();
    for node in &graph.nodes {
        let id = node.id.to_string();
        let Some(drawn) = model.node(&id) else {
            continue;
        };
        let full = node
            .labels
            .first()
            .and_then(|label| keys.get(label))
            .and_then(|key| caption_text(&node.properties, key))
            .unwrap_or_else(|| drawn.caption.clone());
        let cut = truncate_caption(&full, CAPTION_MAX_CHARS);
        if cut != drawn.caption {
            let mut node = drawn.clone();
            node.caption = cut;
            changed.push(node);
        }
        captions.insert(id, full);
    }
    if !changed.is_empty() {
        model
            .update(changed, Vec::new())
            .expect("every node changed is in the model");
    }
    let colour_by = prefs.and_then(|p| style::apply_style(&mut model, graph, &p.graph_style));
    // A composed graph starts coloured by status; the session can say otherwise.
    let by_status = style::colours_by_status(
        status_colouring,
        graph
            .nodes
            .iter()
            .flat_map(|n| n.properties.keys().map(String::as_str)),
    );
    let legend = if by_status {
        style::apply_status(&mut model, graph);
        style::status_legend(&model)
    } else {
        style::legend_for(&model, colour_by.as_ref())
    };
    ResultGraph {
        model,
        captions,
        legend,
    }
}

/// A caption from property `key`: a string as it is, any other value as the
/// table shows it. Empty text is no caption.
fn caption_text(properties: &result::Map, key: &str) -> Option<String> {
    match properties.get(key)? {
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(result::table::cell_text(other)).filter(|t| !t.is_empty()),
    }
}

/// One chip of the legend: a label, its colour slot and how many nodes it
/// colours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegendChip {
    pub label: String,
    pub slot: u32,
    pub count: usize,
}

/// The legend of `model`: one chip per label that colours a node (a node's
/// first label), most nodes first, then by name. Nodes with no label have no
/// chip.
pub fn legend(model: &GraphModel) -> Vec<LegendChip> {
    let mut chips: BTreeMap<&str, LegendChip> = BTreeMap::new();
    for node in model.nodes() {
        let Some(label) = node.labels.first() else {
            continue;
        };
        chips
            .entry(label)
            .or_insert_with(|| LegendChip {
                label: label.clone(),
                slot: node.slot,
                count: 0,
            })
            .count += 1;
    }
    let mut chips: Vec<LegendChip> = chips.into_values().collect();
    chips.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
    chips
}

/// Every node of `model` that carries `label`, in the model's order.
pub fn label_selection(model: &GraphModel, label: &str) -> Selection {
    Selection::of_nodes(
        model
            .nodes()
            .iter()
            .filter(|n| n.labels.iter().any(|l| l == label))
            .map(|n| n.id.clone()),
    )
}

/// Every relationship of `model` of type `rel_type`, in the model's order.
pub fn relationship_type_selection(model: &GraphModel, rel_type: &str) -> Selection {
    Selection {
        nodes: Vec::new(),
        relationships: model
            .relationships()
            .iter()
            .filter(|r| r.rel_type == rel_type)
            .map(|r| r.id.clone())
            .collect(),
    }
}

/// The nodes whose full caption holds `text`, ignoring case, in the model's
/// order. Empty text, or text of spaces only, finds nothing.
pub fn search(model: &GraphModel, captions: &HashMap<String, String>, text: &str) -> Selection {
    let needle = text.trim().to_lowercase();
    if needle.is_empty() {
        return Selection::default();
    }
    Selection::of_nodes(
        model
            .nodes()
            .iter()
            .filter(|n| {
                captions
                    .get(&n.id)
                    .unwrap_or(&n.caption)
                    .to_lowercase()
                    .contains(&needle)
            })
            .map(|n| n.id.clone()),
    )
}

/// Whether `a` and `b` hold the same nodes and relationships, by id, whatever
/// their order, captions or positions.
pub fn same_elements(a: &GraphModel, b: &GraphModel) -> bool {
    a.nodes().len() == b.nodes().len()
        && a.relationships().len() == b.relationships().len()
        && a.nodes().iter().all(|n| b.node(&n.id).is_some())
        && a.relationships()
            .iter()
            .all(|r| b.relationship(&r.id).is_some())
}

/// What the graph selects for what the inspector shows: the node or the
/// relationship, a label's nodes, or a type's relationships. Ids `model` does
/// not hold are left out, and nothing selected is the empty selection.
pub fn selection_for(selected: Option<&Selected>, model: &GraphModel) -> Selection {
    match selected {
        None => Selection::default(),
        Some(Selected::Node(id)) => Selection::of_nodes(model.node(id).map(|n| n.id.clone())),
        Some(Selected::Relationship(id)) => Selection {
            nodes: Vec::new(),
            relationships: model
                .relationship(id)
                .map(|r| r.id.clone())
                .into_iter()
                .collect(),
        },
        Some(Selected::Label(label)) => label_selection(model, label),
        Some(Selected::RelationshipType(rel_type)) => relationship_type_selection(model, rel_type),
    }
}

/// The selection the graph must take so that it agrees with what the
/// inspector shows, or none when it already does.
///
/// The graph agrees when the inspector shows what the graph's selection makes
/// it show ([`Selected::from_graph`]): a box of nodes drawn on the page keeps
/// all its nodes though the inspector shows the first. Otherwise the graph
/// agrees when it selects exactly [`selection_for`] the inspector's element,
/// as for a label.
pub fn mirror(selected: Option<&Selected>, model: &GraphModel) -> Option<Selection> {
    if Selected::from_graph(model.selection()).as_ref() == selected {
        return None;
    }
    let want = selection_for(selected, model);
    (&want != model.selection()).then_some(want)
}

/// What the graph selects for every element the inspector lists: the union of
/// [`selection_for`] each of them, nodes and relationships each once, in the
/// order the elements give them.
pub fn selection_for_all(selected: &SelectedElements, model: &GraphModel) -> Selection {
    let mut all = Selection::default();
    for item in selected.items() {
        let part = selection_for(Some(item), model);
        for id in part.nodes {
            if !all.nodes.contains(&id) {
                all.nodes.push(id);
            }
        }
        for id in part.relationships {
            if !all.relationships.contains(&id) {
                all.relationships.push(id);
            }
        }
    }
    all
}

/// The selection the graph must take so that it agrees with every element the
/// inspector lists, or none when it already does. As [`mirror`]: the graph
/// agrees when its own selection stands for exactly these elements
/// ([`SelectedElements::from_graph`]), or when it selects exactly
/// [`selection_for_all`] of them, as for a label.
pub fn mirror_all(selected: &SelectedElements, model: &GraphModel) -> Option<Selection> {
    if &SelectedElements::from_graph(model.selection()) == selected {
        return None;
    }
    let want = selection_for_all(selected, model);
    (&want != model.selection()).then_some(want)
}

#[cfg(test)]
mod tests;
