//! Graph styling (issue #30): which label has which colour slot, and how a
//! saved graph style draws a result's nodes and relationships.
//!
//! Everything here is pure, so it is tested on every platform; the app reads
//! and saves the preferences and draws what this gives (ADR-0004).
//!
//! # Label colours (ADR-0017)
//!
//! [`assign_label_colours`] gives labels their colour slots from the
//! database's catalog. Labels that have a slot keep it, always: a saved slot
//! never moves on its own. Labels without one take the free slots in order of
//! node count, most first, ties by name; labels whose count is unknown come
//! last. Once the eight slots are taken, the rest stay neutral. On a first
//! open nothing is saved, so every label takes a slot by node count. A label
//! the user made neutral is left out ([`assign_label_colours_except`]), so it
//! does not take a free slot back on the next open.
//!
//! A node takes its first label's slot ([`label_slot`]). The slots come from
//! the saved assignment, not from what a result holds, so hiding a label, or a
//! result without some labels, changes no other label's colour.
//!
//! # Colour by a property
//!
//! At most one label is coloured by a property at a time
//! ([`GraphStyle::set_colour_by`]). Its nodes take a colour by their value
//! instead of the label's slot, and every other node is drawn in the neutral,
//! so that a colour means one thing at a time. Text and other values form
//! groups: the [`MAX_COLOUR_GROUPS`] most common values take slots 1 to 5 in
//! order ([`colour_groups`]) and the rest share the neutral as Other. Numbers
//! take the amounts scale: [`AMOUNT_STEPS`] equal steps from the smallest to
//! the largest value in the result ([`amount_step`]), drawn in the theme's
//! `h1` to `h4`. A [`Legend`] is always shown.
//!
//! # Size, width and captions
//!
//! A label's nodes are drawn at a fixed size ([`LabelStyle::size`], or
//! [`DEFAULT_NODE_SIZE`]), or sized by a number property: the node's area
//! grows with the value, from [`MIN_NODE_SIZE`] to [`MAX_NODE_SIZE`]
//! ([`node_size`]). A relationship type's lines are drawn at a fixed width
//! ([`RelationshipStyle::width`], or [`DEFAULT_REL_WIDTH`]), or by a number
//! property, linearly from [`MIN_REL_WIDTH`] to [`MAX_REL_WIDTH`]
//! ([`scaled`]). A node or relationship with no number for the property keeps
//! the fixed value. A relationship's caption is its type, or the text of the
//! property its style names.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::model::{DEFAULT_NODE_SIZE, GraphModel, GraphNode, GraphRelationship, LABEL_SLOTS};
use super::result_view::{CAPTION_MAX_CHARS, LegendChip, legend, truncate_caption};
use crate::catalog::{Catalog, PropertyEntry, base_types};
use crate::result::{self, Value, table::cell_text};
use crate::settings::{ColourSlot, GraphStyle, LabelColours, LabelStyle, RelationshipStyle};

/// The most values a property colours before the rest are Other (ADR-0017).
pub const MAX_COLOUR_GROUPS: usize = 5;

/// The steps of the amounts scale, drawn in the theme's `h1` to `h4`.
pub const AMOUNT_STEPS: u8 = 4;

/// The smallest node size, fixed or by a property, in NVL's units. Kept at
/// 80% of [`DEFAULT_NODE_SIZE`] or more, so the smallest node still has room
/// for a caption.
pub const MIN_NODE_SIZE: f64 = 20.;

/// The largest node size, fixed or by a property, in NVL's units.
pub const MAX_NODE_SIZE: f64 = 60.;

/// A relationship's width when nothing sets one, in NVL's units.
pub const DEFAULT_REL_WIDTH: f64 = 1.;

/// The thinnest relationship line, fixed or by a property, in NVL's units.
pub const MIN_REL_WIDTH: f64 = 1.;

/// The thickest relationship line, fixed or by a property, in NVL's units.
pub const MAX_REL_WIDTH: f64 = 8.;

/// The labels' colour slots for a database with `catalog`, keeping every slot
/// in `saved`. See the module documentation.
pub fn assign_label_colours(saved: &LabelColours, catalog: &Catalog) -> LabelColours {
    assign_label_colours_except(saved, catalog, &BTreeSet::new())
}

/// As [`assign_label_colours`], leaving the labels in `neutral` without a
/// slot: those the user made neutral by hand.
pub fn assign_label_colours_except(
    saved: &LabelColours,
    catalog: &Catalog,
    neutral: &BTreeSet<String>,
) -> LabelColours {
    let mut colours = saved.clone();
    let taken: BTreeSet<ColourSlot> = saved.iter().map(|(_, slot)| slot).collect();
    let mut free = (0..ColourSlot::COUNT)
        .filter_map(ColourSlot::new)
        .filter(|slot| !taken.contains(slot));
    let mut waiting: Vec<(&str, Option<u64>)> = catalog
        .labels
        .iter()
        .filter(|l| saved.slot(&l.name).is_none() && !neutral.contains(&l.name))
        .map(|l| (l.name.as_str(), l.count.known()))
        .collect();
    // Known counts first, most nodes first; unknown counts last; then by name.
    waiting.sort_by(|a, b| {
        (a.1.is_none(), Reverse(a.1), a.0).cmp(&(b.1.is_none(), Reverse(b.1), b.0))
    });
    for (label, _) in waiting {
        let Some(slot) = free.next() else {
            break;
        };
        colours.assign(label, slot);
    }
    colours
}

/// The colour slot of a node with `labels`: its first label's saved slot, in
/// the graph's numbering ([`ColourSlot::graph_slot`]), or the neutral,
/// [`LABEL_SLOTS`], when it has none, has no label, or the colours are not
/// loaded yet (`None`).
pub fn label_slot(colours: Option<&LabelColours>, labels: &[String]) -> u32 {
    colours
        .zip(labels.first())
        .and_then(|(colours, label)| colours.slot(label))
        .map_or(LABEL_SLOTS, ColourSlot::graph_slot)
}

/// Every label with a saved slot, and that slot in the graph's numbering. A
/// label not in it is neutral. For the table's chips.
pub fn slot_map(colours: &LabelColours) -> BTreeMap<String, u32> {
    colours
        .iter()
        .map(|(label, slot)| (label.to_owned(), slot.graph_slot()))
        .collect()
}

/// How the nodes of one label are coloured by a property.
#[derive(Debug, Clone, PartialEq)]
pub enum ColourBy {
    /// By value: each group's value text and its slot. `other` is true when
    /// some values are not in a group and draw in the neutral.
    Groups {
        property: String,
        groups: Vec<(String, u32)>,
        other: bool,
    },
    /// By number, on the amounts scale from `min` to `max`.
    Amounts {
        property: String,
        min: f64,
        max: f64,
    },
}

/// The groups of `values`: the [`MAX_COLOUR_GROUPS`] most common value texts,
/// most first and then by text, with slots 0 to 4, and whether any value is
/// left over as Other. Nulls and empty text are not values.
pub fn colour_groups<'a>(
    values: impl IntoIterator<Item = &'a Value>,
) -> (Vec<(String, u32)>, bool) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for value in values {
        let text = cell_text(value);
        if !text.is_empty() {
            *counts.entry(text).or_default() += 1;
        }
    }
    let mut order: Vec<(String, usize)> = counts.into_iter().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let other = order.len() > MAX_COLOUR_GROUPS;
    let groups = order
        .into_iter()
        .take(MAX_COLOUR_GROUPS)
        .zip(0..)
        .map(|((text, _), slot)| (text, slot))
        .collect();
    (groups, other)
}

/// The step of `v` on the amounts scale from `min` to `max`: 1 to
/// [`AMOUNT_STEPS`], in equal parts of the range. When `min` and `max` are
/// equal every value is the top step.
pub fn amount_step(v: f64, min: f64, max: f64) -> u8 {
    if max <= min || !v.is_finite() {
        return AMOUNT_STEPS;
    }
    let t = ((v - min) / (max - min)).clamp(0., 1.);
    let step = (t * f64::from(AMOUNT_STEPS)).floor() as u8 + 1;
    step.min(AMOUNT_STEPS)
}

/// The range of values step `step` of the amounts scale from `min` to `max`
/// covers.
pub fn amount_range(step: u8, min: f64, max: f64) -> (f64, f64) {
    let part = (max - min) / f64::from(AMOUNT_STEPS);
    let from = min + part * f64::from(step.saturating_sub(1));
    let to = if step >= AMOUNT_STEPS {
        max
    } else {
        min + part * f64::from(step)
    };
    (from, to)
}

/// `v` placed linearly between `lo` and `hi` as it lies between `min` and
/// `max`, held inside `lo` to `hi`. When `min` and `max` are equal it is the
/// middle of `lo` and `hi`.
pub fn scaled(v: f64, min: f64, max: f64, lo: f64, hi: f64) -> f64 {
    if max <= min || !v.is_finite() {
        return (lo + hi) / 2.;
    }
    let t = ((v - min) / (max - min)).clamp(0., 1.);
    lo + t * (hi - lo)
}

/// A node's size for `v` between `min` and `max`: its area, not its
/// diameter, grows with the value, from [`MIN_NODE_SIZE`] to
/// [`MAX_NODE_SIZE`].
pub fn node_size(v: f64, min: f64, max: f64) -> f64 {
    let area = scaled(
        v,
        min,
        max,
        MIN_NODE_SIZE * MIN_NODE_SIZE,
        MAX_NODE_SIZE * MAX_NODE_SIZE,
    );
    area.sqrt()
}

/// A fixed node size as drawn: the style's, held inside the bounds, or
/// [`DEFAULT_NODE_SIZE`].
pub fn fixed_node_size(style: Option<&LabelStyle>) -> f64 {
    style
        .and_then(|s| s.size)
        .filter(|s| s.is_finite())
        .map_or(DEFAULT_NODE_SIZE, |s| s.clamp(MIN_NODE_SIZE, MAX_NODE_SIZE))
}

/// A fixed relationship width as drawn: the style's, held inside the
/// bounds, or [`DEFAULT_REL_WIDTH`].
pub fn fixed_rel_width(style: Option<&RelationshipStyle>) -> f64 {
    style
        .and_then(|s| s.width)
        .filter(|w| w.is_finite())
        .map_or(DEFAULT_REL_WIDTH, |w| w.clamp(MIN_REL_WIDTH, MAX_REL_WIDTH))
}

/// Whether a catalog property holds only numbers (`INTEGER` or `FLOAT`), so
/// it can set a size or a width. The style panel offers only these for size
/// and width.
pub fn is_number_property(property: &PropertyEntry) -> bool {
    let types = base_types(&property.types);
    !types.is_empty() && types.iter().all(|t| matches!(*t, "INTEGER" | "FLOAT"))
}

/// A value as a number, when it is one.
fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Integer(n) => Some(*n as f64),
        Value::Float(x) if x.is_finite() => Some(*x),
        _ => None,
    }
}

/// The smallest and largest of `values`, if there are any.
fn bounds(values: impl IntoIterator<Item = f64>) -> Option<(f64, f64)> {
    values.into_iter().fold(None, |acc, v| match acc {
        None => Some((v, v)),
        Some((lo, hi)) => Some((lo.min(v), hi.max(v))),
    })
}

/// The colouring `label`'s nodes in `graph` take from `property`: groups for
/// text and other values, amounts when every value is a number.
fn colour_by_of(graph: &result::Graph, label: &str, property: &str) -> ColourBy {
    let values: Vec<&Value> = graph
        .nodes
        .iter()
        .filter(|n| n.labels.first().map(String::as_str) == Some(label))
        .filter_map(|n| n.properties.get(property))
        .filter(|v| !matches!(v, Value::Null))
        .collect();
    let numbers: Vec<f64> = values.iter().filter_map(|v| number(Some(v))).collect();
    if !values.is_empty()
        && numbers.len() == values.len()
        && let Some((min, max)) = bounds(numbers)
    {
        return ColourBy::Amounts {
            property: property.to_owned(),
            min,
            max,
        };
    }
    let (groups, other) = colour_groups(values);
    ColourBy::Groups {
        property: property.to_owned(),
        groups,
        other,
    }
}

/// Draws `model`, the graph of `graph`, with `style`: colour by a property,
/// node sizes, relationship widths and captions. Node captions are the
/// caller's (`result_view`). Returns the label coloured by a property and
/// how, if one is.
pub fn apply_style(
    model: &mut GraphModel,
    graph: &result::Graph,
    style: &GraphStyle,
) -> Option<(String, ColourBy)> {
    let colour_by = style
        .labels
        .iter()
        .find_map(|(label, s)| Some((label.clone(), s.colour_by.clone()?)))
        .map(|(label, property)| {
            let how = colour_by_of(graph, &label, &property);
            (label, how)
        });

    // Number bounds per label and size property, over the label's nodes.
    let mut size_bounds: HashMap<&str, (f64, f64)> = HashMap::new();
    for (label, s) in &style.labels {
        let Some(property) = &s.size_by else {
            continue;
        };
        let values = graph
            .nodes
            .iter()
            .filter(|n| n.labels.first() == Some(label))
            .filter_map(|n| number(n.properties.get(property)));
        if let Some(b) = bounds(values) {
            size_bounds.insert(label.as_str(), b);
        }
    }

    let by_id: HashMap<String, &result::Node> =
        graph.nodes.iter().map(|n| (n.id.to_string(), n)).collect();
    let mut nodes: Vec<GraphNode> = Vec::new();
    for drawn in model.nodes() {
        let Some(node) = by_id.get(&drawn.id) else {
            continue;
        };
        let first = node.labels.first();
        let label_style = first.and_then(|l| style.labels.get(l));
        let mut size = fixed_node_size(label_style);
        if let (Some(label), Some(property)) = (first, label_style.and_then(|s| s.size_by.as_ref()))
            && let (Some((min, max)), Some(v)) = (
                size_bounds.get(label.as_str()),
                number(node.properties.get(property)),
            )
        {
            size = node_size(v, *min, *max);
        }
        let (slot, amount) = match &colour_by {
            None => (drawn.slot, None),
            Some((label, how)) if first == Some(label) => node_colour(node, how),
            Some(_) => (LABEL_SLOTS, None),
        };
        if slot != drawn.slot || amount != drawn.amount || size != drawn.size {
            nodes.push(GraphNode {
                slot,
                amount,
                size,
                ..drawn.clone()
            });
        }
    }

    let mut width_bounds: HashMap<&str, (f64, f64)> = HashMap::new();
    for (rel_type, s) in &style.relationships {
        let Some(property) = &s.width_by else {
            continue;
        };
        let values = graph
            .relationships
            .iter()
            .filter(|r| &r.rel_type == rel_type)
            .filter_map(|r| number(r.properties.get(property)));
        if let Some(b) = bounds(values) {
            width_bounds.insert(rel_type.as_str(), b);
        }
    }
    let rels_by_id: HashMap<String, &result::Relationship> = graph
        .relationships
        .iter()
        .map(|r| (r.id.to_string(), r))
        .collect();
    let mut relationships: Vec<GraphRelationship> = Vec::new();
    for drawn in model.relationships() {
        let Some(rel) = rels_by_id.get(&drawn.id) else {
            continue;
        };
        let rel_style = style.relationships.get(&rel.rel_type);
        let mut width = fixed_rel_width(rel_style);
        if let Some(property) = rel_style.and_then(|s| s.width_by.as_ref())
            && let (Some((min, max)), Some(v)) = (
                width_bounds.get(rel.rel_type.as_str()),
                number(rel.properties.get(property)),
            )
        {
            width = scaled(v, *min, *max, MIN_REL_WIDTH, MAX_REL_WIDTH);
        }
        let caption = rel_style
            .and_then(|s| s.caption.as_ref())
            .and_then(|key| rel.properties.get(key))
            .map(cell_text)
            .filter(|text| !text.is_empty())
            .map_or_else(
                || rel.rel_type.clone(),
                |text| truncate_caption(&text, CAPTION_MAX_CHARS),
            );
        if width != drawn.width || caption != drawn.caption {
            relationships.push(GraphRelationship {
                width,
                caption,
                ..drawn.clone()
            });
        }
    }
    if !nodes.is_empty() || !relationships.is_empty() {
        model
            .update(nodes, relationships)
            .expect("every element changed is in the model");
    }
    colour_by
}

/// The slot and amount step of `node`, of the label coloured by `how`.
fn node_colour(node: &result::Node, how: &ColourBy) -> (u32, Option<u8>) {
    match how {
        ColourBy::Groups {
            property, groups, ..
        } => {
            let slot = node
                .properties
                .get(property)
                .map(cell_text)
                .and_then(|text| groups.iter().find(|(g, _)| *g == text).map(|(_, s)| *s))
                .unwrap_or(LABEL_SLOTS);
            (slot, None)
        }
        ColourBy::Amounts { property, min, max } => match number(node.properties.get(property)) {
            Some(v) => (LABEL_SLOTS, Some(amount_step(v, *min, *max))),
            None => (LABEL_SLOTS, None),
        },
    }
}

/// One group of a legend coloured by a property: the value, its slot and how
/// many nodes have it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupChip {
    pub value: String,
    pub slot: u32,
    pub count: usize,
}

/// One step of a legend on the amounts scale: the step (1 to
/// [`AMOUNT_STEPS`]), the values it covers and how many nodes are in it.
#[derive(Debug, Clone, PartialEq)]
pub struct AmountChip {
    pub step: u8,
    pub from: f64,
    pub to: f64,
    pub count: usize,
}

impl AmountChip {
    /// The values the step covers, as the legend says them: `20–30`.
    pub fn range(&self) -> String {
        format!("{}–{}", short_number(self.from), short_number(self.to))
    }
}

/// A number for a legend: whole numbers as they are, others to two decimals
/// without trailing zeros.
pub fn short_number(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        return format!("{}", v.round() as i64);
    }
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What the legend shows. A legend is always shown with a graph.
#[derive(Debug, Clone, PartialEq)]
pub enum Legend {
    /// A chip per label in its slot, with its node count (`result_view::legend`).
    Labels(Vec<LegendChip>),
    /// `label`'s nodes coloured by the value of `property`: the groups, and
    /// how many of its nodes are Other (no group, drawn in the neutral).
    /// Other includes the nodes of `label` without the property, or with it
    /// null.
    Groups {
        label: String,
        property: String,
        groups: Vec<GroupChip>,
        other: usize,
    },
    /// `label`'s nodes coloured by the number in `property`, on the amounts
    /// scale, and how many of its nodes are Other: those without the
    /// property, with it null, or with no number, drawn in the neutral.
    Amounts {
        label: String,
        property: String,
        steps: Vec<AmountChip>,
        other: usize,
    },
}

impl Default for Legend {
    fn default() -> Self {
        Self::Labels(Vec::new())
    }
}

impl Legend {
    /// How many entries the legend shows: chips, or groups or steps and
    /// Other when it has nodes.
    pub fn len(&self) -> usize {
        match self {
            Self::Labels(chips) => chips.len(),
            Self::Groups { groups, other, .. } => groups.len() + usize::from(*other > 0),
            Self::Amounts { steps, other, .. } => steps.len() + usize::from(*other > 0),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The legend of `model`, coloured as `colour_by` says: the label chips when
/// no label is coloured by a property.
pub fn legend_for(model: &GraphModel, colour_by: Option<&(String, ColourBy)>) -> Legend {
    let Some((label, how)) = colour_by else {
        return Legend::Labels(legend(model));
    };
    let of_label: Vec<&GraphNode> = model
        .nodes()
        .iter()
        .filter(|n| n.labels.first() == Some(label))
        .collect();
    match how {
        ColourBy::Groups {
            property, groups, ..
        } => Legend::Groups {
            label: label.clone(),
            property: property.clone(),
            groups: groups
                .iter()
                .map(|(value, slot)| GroupChip {
                    value: value.clone(),
                    slot: *slot,
                    count: of_label.iter().filter(|n| n.slot == *slot).count(),
                })
                .collect(),
            other: of_label.iter().filter(|n| n.slot >= LABEL_SLOTS).count(),
        },
        ColourBy::Amounts { property, min, max } => Legend::Amounts {
            label: label.clone(),
            property: property.clone(),
            steps: (1..=AMOUNT_STEPS)
                .map(|step| {
                    let (from, to) = amount_range(step, *min, *max);
                    AmountChip {
                        step,
                        from,
                        to,
                        count: of_label.iter().filter(|n| n.amount == Some(step)).count(),
                    }
                })
                .collect(),
            other: of_label.iter().filter(|n| n.amount.is_none()).count(),
        },
    }
}

#[cfg(test)]
mod tests;
