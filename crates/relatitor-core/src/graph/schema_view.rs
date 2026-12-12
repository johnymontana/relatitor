//! The schema as the Overview's graph shows it (issue #19): one node per
//! label, one relationship per pattern of the schema
//! ([`SchemaPattern`]), drawn on the database's graph surface (ADR-0047).
//!
//! - A node's id is [`schema_node_id`], `label:` and the label's name; its
//!   only label is that name, and so is its caption. A label the catalog lists
//!   with no pattern is still a node; a label named only in a pattern is one
//!   too.
//! - A node's colour slot comes from the database's saved label colours
//!   ([`LabelColours`], ADR-0017), never from what is in view; a label with
//!   no saved slot, or no colours at all, is neutral.
//! - A node's size grows with its label's node count on a compressed scale,
//!   [`schema_node_size`], from [`DEFAULT_NODE_SIZE`] to
//!   [`MAX_SCHEMA_NODE_SIZE`].
//! - A relationship's id is [`schema_relationship_id`]; its type and caption
//!   are the type's name. A type that joins a label to itself is a loop.
//!
//! Pure, so it is tested on every platform.

use std::collections::BTreeSet;

use super::model::{DEFAULT_NODE_SIZE, GraphModel, GraphNode, GraphRelationship, LABEL_SLOTS};
use crate::catalog::{Catalog, Count, SchemaPattern};
use crate::settings::{ColourSlot, LabelColours};

/// The size of the node of the label with the most nodes.
pub const MAX_SCHEMA_NODE_SIZE: f64 = 55.;

/// The id of label `label`'s node.
pub fn schema_node_id(label: &str) -> String {
    format!("label:{label}")
}

/// The id of the relationship that draws `pattern`. Each part is escaped, so
/// two patterns never share an id whatever their names hold.
pub fn schema_relationship_id(pattern: &SchemaPattern) -> String {
    format!(
        "type:{}:{}:{}",
        escape(&pattern.rel_type),
        escape(&pattern.from),
        escape(&pattern.to)
    )
}

fn escape(part: &str) -> String {
    part.replace('\\', "\\\\").replace(':', "\\:")
}

/// The size of a label's node: `count` nodes, where the label with the most
/// has `max`. Grows with the logarithm of the count, so a label with a
/// thousand times the nodes is not a thousand times the size. An unknown
/// count, or a store with no nodes, gives [`DEFAULT_NODE_SIZE`].
pub fn schema_node_size(count: Option<u64>, max: u64) -> f64 {
    let Some(count) = count else {
        return DEFAULT_NODE_SIZE;
    };
    if max == 0 {
        return DEFAULT_NODE_SIZE;
    }
    let share = ((count.min(max) as f64).ln_1p() / (max as f64).ln_1p()).clamp(0., 1.);
    DEFAULT_NODE_SIZE + (MAX_SCHEMA_NODE_SIZE - DEFAULT_NODE_SIZE) * share
}

/// The colour slot of a node with `labels`: its first label's saved slot, or
/// the neutral. Issue #30 adds `graph::style::label_slot`, which this gives
/// way to.
fn label_slot(colours: Option<&LabelColours>, labels: &[String]) -> u32 {
    labels
        .first()
        .and_then(|label| colours.and_then(|c| c.slot(label)))
        .map_or(LABEL_SLOTS, ColourSlot::graph_slot)
}

/// The schema graph of `catalog` and `patterns`. See the module documentation.
pub fn schema_model(
    catalog: &Catalog,
    patterns: &[SchemaPattern],
    colours: Option<&LabelColours>,
) -> GraphModel {
    let mut labels: BTreeSet<&str> = catalog.labels.iter().map(|l| l.name.as_str()).collect();
    for pattern in patterns {
        labels.insert(&pattern.from);
        labels.insert(&pattern.to);
    }
    let count_of = |label: &str| match catalog.label(label).map(|l| l.count) {
        Some(Count::Known(n)) => Some(n),
        _ => None,
    };
    let max = labels
        .iter()
        .filter_map(|label| count_of(label))
        .max()
        .unwrap_or(0);

    let nodes: Vec<GraphNode> = labels
        .iter()
        .map(|&label| {
            let labels = vec![label.to_owned()];
            GraphNode {
                id: schema_node_id(label),
                caption: label.to_owned(),
                slot: label_slot(colours, &labels),
                size: schema_node_size(count_of(label), max),
                labels,
                pinned: None,
            }
        })
        .collect();
    let relationships: Vec<GraphRelationship> = patterns
        .iter()
        .map(|pattern| GraphRelationship {
            id: schema_relationship_id(pattern),
            from: schema_node_id(&pattern.from),
            to: schema_node_id(&pattern.to),
            rel_type: pattern.rel_type.clone(),
            caption: pattern.rel_type.clone(),
        })
        .collect();

    let mut model = GraphModel::new();
    model
        .add(nodes, relationships)
        .expect("every pattern's labels are nodes");
    model
}

#[cfg(test)]
mod tests;
