//! What the graph page needs from the app besides the graph: the theme's colours, and
//! graphs to show until a query fills the surface.
//!
//! Colours come from the theme's role tokens (ADR-0016) and label slots (ADR-0017),
//! written as CSS strings; the page names none itself.

use gpui::Rgba;
use relatitor_core::graph::bridge::{Appearance as PageAppearance, ThemeColours};
use relatitor_core::graph::{
    DEFAULT_NODE_SIZE, GraphModel, GraphNode, GraphRelationship, LabelSlots,
};

use crate::theme::{Appearance, LABEL_SLOTS, Theme};

/// A colour as CSS reads it: `#rrggbb`, or `#rrggbbaa` when it is not opaque.
pub fn css_colour(colour: Rgba) -> String {
    let (r, g, b, a) = rgba8(colour);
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
pub fn theme_colours(theme: &Theme) -> ThemeColours {
    ThemeColours {
        appearance: match theme.appearance {
            Appearance::Dark => PageAppearance::Dark,
            Appearance::Light => PageAppearance::Light,
        },
        canvas: css_colour(theme.deep),
        text: css_colour(theme.text),
        muted: css_colour(theme.muted),
        select: css_colour(theme.select),
        select_halo: css_colour(theme.select_halo),
        label_fills: (0..=LABEL_SLOTS)
            .map(|slot| css_colour(theme.label(slot).fill))
            .collect(),
        amount_fills: amount_fills(theme).into_iter().map(css_colour).collect(),
    }
}

/// The amounts scale a node coloured by a number takes, steps 1 to 4: the
/// theme's `h1` to `h4` (issue #30). The legend draws the same.
pub fn amount_fills(theme: &Theme) -> [Rgba; 4] {
    [theme.h1, theme.h2, theme.h3, theme.h4]
}

fn node(slots: &mut LabelSlots, id: String, label: &str, caption: String) -> GraphNode {
    let labels = vec![label.to_string()];
    GraphNode {
        slot: slots.slot_for(&labels),
        id,
        labels,
        caption,
        size: DEFAULT_NODE_SIZE,
        pinned: None,
        amount: None,
    }
}

fn relationship(id: String, from: &str, to: &str, rel_type: &str) -> GraphRelationship {
    GraphRelationship {
        id,
        from: from.into(),
        to: to.into(),
        rel_type: rel_type.into(),
        caption: rel_type.into(),
        width: 1.,
    }
}

/// A few hard-coded nodes, until a query fills the surface.
pub fn sample_graph() -> GraphModel {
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
    let mut model = GraphModel::new();
    *model.slots_mut() = LabelSlots::assign(nodes.iter().map(|(_, label, _)| *label));
    let nodes = nodes
        .iter()
        .map(|(id, label, name)| node(model.slots_mut(), (*id).into(), label, (*name).into()))
        .collect();
    let rels = rels
        .iter()
        .map(|(id, from, to, t)| relationship((*id).into(), from, to, t))
        .collect();
    model
        .add(nodes, rels)
        .expect("the sample graph is consistent");
    model
}

/// A generated graph of `node_count` nodes and `relationship_count` relationships,
/// for the self-test. Ids start at 2^53, beyond what a JavaScript number holds
/// exactly, so the page must carry them as text. Ten labels cycle, so the ninth and
/// tenth share the neutral colour.
pub fn large_graph(node_count: usize, relationship_count: usize) -> GraphModel {
    const LABELS: [&str; 10] = [
        "Person", "City", "Company", "Product", "Topic", "Event", "Place", "Team", "Tag", "Note",
    ];
    const BASE: u64 = 1 << 53;
    let id = |i: u64| (BASE + i).to_string();
    // Every label has the same count, so each takes the next slot as it first appears.
    let mut model = GraphModel::new();
    let nodes = (0..node_count)
        .map(|i| {
            let label = LABELS[i % LABELS.len()];
            node(
                model.slots_mut(),
                id(i as u64),
                label,
                format!("{label} {i}"),
            )
        })
        .collect();
    let n = node_count.max(1);
    let rels = (0..relationship_count)
        .map(|j| {
            let from = j % n;
            // A stride coprime with most sizes spreads the ends; never a self-loop.
            let mut to = (j * 7 + 1 + j / n) % n;
            if to == from {
                to = (to + 1) % n;
            }
            relationship(
                id(BASE + j as u64),
                &id(from as u64),
                &id(to as u64),
                "LINKS",
            )
        })
        .collect();
    model
        .add(nodes, rels)
        .expect("the generated graph is consistent");
    model
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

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
            let page = theme_colours(&theme);
            assert_eq!(page.canvas, css_colour(theme.deep));
            assert_eq!(page.text, css_colour(theme.text));
            assert_eq!(page.muted, css_colour(theme.muted));
            assert_eq!(page.select, css_colour(theme.select));
            assert_eq!(page.select_halo, css_colour(theme.select_halo));
            assert_eq!(page.label_fills.len(), LABEL_SLOTS + 1);
            assert_eq!(page.label_fills[0], css_colour(theme.c1));
            assert_eq!(page.label_fills[7], css_colour(theme.c8));
            assert_eq!(page.label_fills[8], css_colour(theme.c_other));
            assert_eq!(
                page.amount_fills,
                [theme.h1, theme.h2, theme.h3, theme.h4].map(css_colour)
            );
        }
        let dark = theme_colours(&Theme::dark());
        let light = theme_colours(&Theme::light());
        assert_eq!(
            (dark.appearance, light.appearance),
            (PageAppearance::Dark, PageAppearance::Light)
        );
        assert_ne!(dark.canvas, light.canvas);
        assert_ne!(dark.text, light.text);
        // Each theme has its own label and amounts palettes (ADR-0017, issue #30).
        for slot in 0..=LABEL_SLOTS {
            assert_ne!(
                dark.label_fills[slot], light.label_fills[slot],
                "slot {slot}"
            );
        }
        for step in 0..4 {
            assert_ne!(
                dark.amount_fills[step], light.amount_fills[step],
                "step {step}"
            );
        }
    }

    #[test]
    fn the_core_and_the_theme_agree_on_the_slot_count() {
        assert_eq!(relatitor_core::graph::LABEL_SLOTS as usize, LABEL_SLOTS);
    }

    #[test]
    fn the_sample_graph_is_consistent() {
        let graph = sample_graph();
        assert_eq!(graph.nodes().len(), 5);
        assert_eq!(graph.relationships().len(), 6);
        assert_eq!(graph.node("c1").unwrap().slot, 0);
        assert_eq!(graph.node("r1").unwrap().slot, 1);
        assert_eq!(graph.node("k1").unwrap().slot, 2);
    }

    #[test]
    fn the_large_graph_has_the_requested_size_and_text_ids() {
        let graph = large_graph(500, 1000);
        assert_eq!(graph.nodes().len(), 500);
        assert_eq!(graph.relationships().len(), 1000);
        let first = &graph.nodes()[0];
        assert_eq!(first.id, "9007199254740992");
        assert_eq!(graph.nodes()[1].id, "9007199254740993");
        let ids: HashSet<&str> = graph
            .relationships()
            .iter()
            .map(|r| r.id.as_str())
            .chain(graph.nodes().iter().map(|n| n.id.as_str()))
            .collect();
        assert_eq!(ids.len(), 1500, "every id is distinct");
        assert!(graph.relationships().iter().all(|r| r.from != r.to));
        // Ten labels: the last two share the neutral slot.
        let slots: HashSet<u32> = graph.nodes().iter().map(|n| n.slot).collect();
        assert_eq!(slots.len(), 10);
        assert_eq!(graph.nodes()[9].slot, 9);
    }
}
