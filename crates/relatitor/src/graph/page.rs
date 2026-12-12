//! What Rust sends the graph page: the graph, styled by label slot, and the theme.
//!
//! Rust owns the graph (ADR-0009). The page gets each node with its label slot and
//! the theme's colours, and draws the slot's fill. Colours come from the theme's role
//! tokens (ADR-0016) and label slots (ADR-0017); the page names none itself.

use std::collections::BTreeMap;

use gpui::Rgba;
use serde::Serialize;
use serde_json::{Value, json};

use crate::theme::{Appearance, LABEL_SLOTS, Theme};

/// A colour as CSS reads it: `#rrggbb`, or `#rrggbbaa` when it is not opaque.
pub fn css_colour(colour: Rgba) -> String {
    let channel = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    let (r, g, b, a) = (
        channel(colour.r),
        channel(colour.g),
        channel(colour.b),
        channel(colour.a),
    );
    if a == u8::MAX {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

/// A colour as wry's web view background takes it: red, green, blue, alpha.
pub fn rgba8(colour: Rgba) -> (u8, u8, u8, u8) {
    let channel = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    (
        channel(colour.r),
        channel(colour.g),
        channel(colour.b),
        channel(colour.a),
    )
}

/// The theme colours the page uses.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageTheme {
    /// `dark` or `light`.
    pub appearance: &'static str,
    /// The graph canvas (`--deep`).
    pub canvas: String,
    /// Text (`--text`).
    pub text: String,
    /// Relationships and their captions (`--muted`).
    pub muted: String,
    /// The ring around a selected node (`--select`).
    pub select: String,
    /// The band inside the selection ring (`--select-halo`).
    pub select_halo: String,
    /// The eight label fills in slot order, then the neutral (`--c1` to `--c8`, `--c-other`).
    pub label_fills: Vec<String>,
}

impl PageTheme {
    pub fn from_theme(theme: &Theme) -> Self {
        Self {
            appearance: match theme.appearance {
                Appearance::Dark => "dark",
                Appearance::Light => "light",
            },
            canvas: css_colour(theme.deep),
            text: css_colour(theme.text),
            muted: css_colour(theme.muted),
            select: css_colour(theme.select),
            select_halo: css_colour(theme.select_halo),
            label_fills: (0..=LABEL_SLOTS)
                .map(|slot| css_colour(theme.label(slot).fill))
                .collect(),
        }
    }
}

/// A node as the page draws it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageNode {
    pub id: String,
    pub labels: Vec<String>,
    pub properties: Value,
    pub caption: String,
    /// The label slot, counted from 0. Slots from [`LABEL_SLOTS`] on share the neutral.
    pub slot: usize,
}

/// A relationship as the page draws it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRel {
    pub id: String,
    pub from: String,
    pub to: String,
    #[serde(rename = "type")]
    pub rel_type: String,
}

/// Label slots, by node count when first assigned (ADR-0017). Once a label has a
/// slot it keeps it; a label seen later takes the next slot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LabelSlots {
    slots: BTreeMap<String, usize>,
}

impl LabelSlots {
    /// Slots for the labels of `nodes`: most nodes first, ties by name.
    pub fn assign<'a>(nodes: impl IntoIterator<Item = &'a str>) -> Self {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for label in nodes {
            *counts.entry(label).or_default() += 1;
        }
        let mut order: Vec<(&str, usize)> = counts.into_iter().collect();
        order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        Self {
            slots: order
                .into_iter()
                .enumerate()
                .map(|(slot, (label, _))| (label.to_string(), slot))
                .collect(),
        }
    }

    /// The slot of `label`, giving it the next free one if it has none.
    pub fn slot(&mut self, label: &str) -> usize {
        let next = self.slots.len();
        *self.slots.entry(label.to_string()).or_insert(next)
    }
}

/// The graph Rust holds and the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct PageGraph {
    pub nodes: Vec<PageNode>,
    pub rels: Vec<PageRel>,
    pub slots: LabelSlots,
}

impl PageGraph {
    /// A few hard-coded nodes, until a query fills the surface.
    pub fn sample() -> Self {
        let nodes = [
            ("c1", "City", "Lisbon"),
            ("c2", "City", "Porto"),
            ("r1", "River", "Tagus"),
            ("r2", "River", "Douro"),
            ("k1", "Country", "Portugal"),
        ];
        let rels = [
            ("e1", "c1", "k1", "IN"),
            ("e2", "c2", "k1", "IN"),
            ("e3", "c1", "r1", "ON"),
            ("e4", "c2", "r2", "ON"),
            ("e5", "r1", "k1", "FLOWS_THROUGH"),
            ("e6", "r2", "k1", "FLOWS_THROUGH"),
        ];
        let mut slots = LabelSlots::assign(nodes.iter().map(|(_, label, _)| *label));
        Self {
            nodes: nodes
                .iter()
                .map(|(id, label, name)| PageNode {
                    id: (*id).into(),
                    labels: vec![(*label).into()],
                    properties: json!({ "name": name }),
                    caption: (*name).into(),
                    slot: slots.slot(label),
                })
                .collect(),
            rels: rels
                .iter()
                .map(|(id, from, to, rel_type)| PageRel {
                    id: (*id).into(),
                    from: (*from).into(),
                    to: (*to).into(),
                    rel_type: (*rel_type).into(),
                })
                .collect(),
            slots,
        }
    }

    /// Adds a node with one label and a relationship to it from `from`, and returns
    /// both as the page should draw them.
    pub fn add_node_and_rel(
        &mut self,
        id: &str,
        label: &str,
        name: &str,
        from: &str,
        rel_id: &str,
        rel_type: &str,
    ) -> (PageNode, PageRel) {
        let node = PageNode {
            id: id.into(),
            labels: vec![label.into()],
            properties: json!({ "name": name }),
            caption: name.into(),
            slot: self.slots.slot(label),
        };
        let rel = PageRel {
            id: rel_id.into(),
            from: from.into(),
            to: id.into(),
            rel_type: rel_type.into(),
        };
        self.nodes.push(node.clone());
        self.rels.push(rel.clone());
        (node, rel)
    }

    /// The graph as the page's initial data.
    pub fn to_json(&self) -> Value {
        json!({ "nodes": self.nodes, "rels": self.rels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_css(s: &str) -> (u8, u8, u8, u8) {
        let hex = s.strip_prefix('#').expect("starts with #");
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
        match hex.len() {
            6 => (byte(0), byte(2), byte(4), u8::MAX),
            8 => (byte(0), byte(2), byte(4), byte(6)),
            n => panic!("{n} hex digits in {s}"),
        }
    }

    #[test]
    fn css_colours_round_trip_every_token() {
        for theme in [Theme::dark(), Theme::light()] {
            for group in theme.token_groups() {
                for token in group.tokens {
                    let css = css_colour(token.colour);
                    assert_eq!(parse_css(&css), rgba8(token.colour), "{}", token.name);
                }
            }
        }
    }

    #[test]
    fn opaque_colours_have_six_digits_and_translucent_ones_eight() {
        let theme = Theme::dark();
        assert_eq!(css_colour(theme.deep).len(), 7);
        assert!(theme.line.a < 1.);
        assert_eq!(css_colour(theme.line).len(), 9);
    }

    #[test]
    fn the_page_theme_comes_from_the_role_tokens() {
        for theme in [Theme::dark(), Theme::light()] {
            let page = PageTheme::from_theme(&theme);
            assert_eq!(page.canvas, css_colour(theme.deep));
            assert_eq!(page.text, css_colour(theme.text));
            assert_eq!(page.muted, css_colour(theme.muted));
            assert_eq!(page.label_fills.len(), LABEL_SLOTS + 1);
            assert_eq!(page.label_fills[0], css_colour(theme.c1));
            assert_eq!(page.label_fills[7], css_colour(theme.c8));
            assert_eq!(page.label_fills[8], css_colour(theme.c_other));
        }
        let dark = PageTheme::from_theme(&Theme::dark());
        let light = PageTheme::from_theme(&Theme::light());
        assert_eq!((dark.appearance, light.appearance), ("dark", "light"));
        assert_ne!(dark.canvas, light.canvas);
        assert_ne!(dark.text, light.text);
    }

    #[test]
    fn the_page_theme_serializes_in_camel_case() {
        let value = serde_json::to_value(PageTheme::from_theme(&Theme::light())).unwrap();
        for key in [
            "appearance",
            "canvas",
            "text",
            "muted",
            "select",
            "selectHalo",
            "labelFills",
        ] {
            assert!(value.get(key).is_some(), "{key}");
        }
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
        assert_eq!(slots.slot("New"), 3);
    }

    #[test]
    fn the_sample_graph_is_consistent() {
        let graph = PageGraph::sample();
        assert_eq!(graph.nodes.len(), 5);
        assert_eq!(graph.rels.len(), 6);
        let ids: Vec<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        for rel in &graph.rels {
            assert!(ids.contains(&rel.from.as_str()), "{rel:?}");
            assert!(ids.contains(&rel.to.as_str()), "{rel:?}");
        }
        let city = graph.nodes.iter().find(|n| n.id == "c1").unwrap();
        assert_eq!(city.slot, 0);
        let country = graph.nodes.iter().find(|n| n.id == "k1").unwrap();
        assert_eq!(country.slot, 2);
    }

    #[test]
    fn adding_a_node_updates_the_rust_graph_first() {
        let mut graph = PageGraph::sample();
        let (node, rel) = graph.add_node_and_rel("n1", "New", "New 1", "c1", "x1", "LINKS_TO");
        assert_eq!(node.slot, 3);
        assert_eq!((rel.from.as_str(), rel.to.as_str()), ("c1", "n1"));
        assert_eq!(graph.nodes.last(), Some(&node));
        assert_eq!(graph.rels.last(), Some(&rel));
        let json = graph.to_json();
        assert_eq!(json["nodes"].as_array().unwrap().len(), 6);
        assert_eq!(json["rels"][6]["type"], "LINKS_TO");
    }
}
