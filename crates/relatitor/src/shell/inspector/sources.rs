//! Sources of an element of a composed graph (docs/design/graph-composition):
//! the stores it came from, its status, and each conflicting value with the
//! store that holds it. Provenance that cannot be read says why.

use gpui::{Div, Role, div, prelude::*, px};
use relatitor_core::fleet::compose::TargetConflict;
use relatitor_core::graph::provenance::{Status, provenance};
use relatitor_core::result::{Node, Relationship};
use relatitor_core::shell::DatabaseId;

use crate::shell::Shell;
use crate::shell::composed::store_label;
use crate::theme::Theme;
use crate::typography::{BODY, SMALL};
use crate::ui::key_value::KeyValueRow;
use crate::ui::section_caption::SectionCaption;

pub(super) enum Element<'a> {
    Node(&'a Node),
    Relationship(&'a Relationship),
}

/// Saved copies keep the provenance properties. Only the open temporary
/// graph has the match decisions and the full set of competing targets.
pub(super) fn render(
    shell: &Shell,
    id: DatabaseId,
    element: Element<'_>,
    theme: &Theme,
) -> Option<Div> {
    let properties = match &element {
        Element::Node(n) => &n.properties,
        Element::Relationship(r) => &r.properties,
    };
    let section = div()
        .debug_selector(|| "inspector-sources".into())
        .flex()
        .flex_col()
        .gap(px(2.));
    let warning = |text: String| {
        SMALL
            .apply(div())
            .px(px(12.))
            .text_color(theme.warn)
            .child(text)
    };
    let found = match provenance(properties)? {
        Ok(found) => found,
        Err(error) => {
            return Some(
                section
                    .child(SectionCaption::new("Sources"))
                    .child(warning(format!("Provenance cannot be read: {error}."))),
            );
        }
    };
    let stores = shell.composed.store_names(id);
    let store = |letter: &str| store_label(&stores, letter);
    let sources: Vec<String> = found.sources.iter().map(|l| store(l)).collect();
    let section = section
        .child(SectionCaption::new("Sources").count(found.sources.len() as u64))
        .child(KeyValueRow::new("stores", sources.join(", ")))
        .when_some(found.status.map(Status::word), |d, status| {
            d.child(KeyValueRow::new("status", status))
        })
        .children(
            found
                .conflicts
                .into_iter()
                .enumerate()
                .map(|(i, (property, values))| {
                    div()
                        .debug_selector(move || format!("inspector-conflict-{i}"))
                        .flex()
                        .flex_col()
                        .child(warning(format!("{property} differs")))
                        .children(
                            values
                                .into_iter()
                                .map(|(letter, value)| KeyValueRow::new(store(&letter), value)),
                        )
                }),
        );
    let Some(opened) = shell.composed.get(id) else {
        return Some(section);
    };
    let graph = opened.graph();
    Some(match element {
        Element::Node(node) => {
            let reasons = graph.matches_for(node.id);
            section.when(!reasons.is_empty(), |d| {
                d.child(SectionCaption::new("Why these nodes match"))
                    .children(reasons.iter().enumerate().map(|(i, matched)| {
                        let pair = format!("{} ↔ {}", store(&matched.left), store(&matched.right));
                        div()
                            .debug_selector(move || format!("inspector-match-{i}"))
                            .id(("inspector-match", i))
                            .role(Role::Label)
                            .aria_label(format!("{} · {pair}", matched.reason))
                            .flex()
                            .flex_col()
                            .px(px(12.))
                            .py(px(2.))
                            .child(BODY.text(matched.reason.clone()))
                            .child(SMALL.apply(div()).text_color(theme.muted).child(pair))
                    }))
            })
        }
        Element::Relationship(rel) => section.children(
            graph
                .target_conflicts(rel.start, &rel.rel_type, rel.end)
                .enumerate()
                .map(|(i, conflict)| alternatives(i, conflict, rel, &stores, theme)),
        ),
    })
}

/// The source of a claim is the store that recorded the relationship.
/// The endpoint itself can be present in many more stores.
fn alternatives(
    group: usize,
    conflict: &TargetConflict,
    rel: &Relationship,
    stores: &[String],
    theme: &Theme,
) -> Div {
    let (heading, selected) = if conflict.incoming {
        ("Only one start is allowed", rel.start)
    } else {
        ("Only one target is allowed", rel.end)
    };
    let pairs = conflict.targets.chunks(2).enumerate().map(|(row, pair)| {
        div()
            .flex()
            .gap(px(6.))
            .px(px(12.))
            .children(pair.iter().enumerate().map(|(col, target)| {
                let index = row * 2 + col;
                let sources = target
                    .sources
                    .iter()
                    .map(|s| store_label(stores, s))
                    .collect::<Vec<_>>()
                    .join(", ");
                let id = if target.id == selected {
                    format!("#{} · selected", target.id)
                } else {
                    format!("#{}", target.id)
                };
                div()
                    .debug_selector(move || format!("inspector-target-{group}-{index}"))
                    .id(gpui::ElementId::Name(
                        format!("inspector-target-{group}-{index}").into(),
                    ))
                    .role(Role::Label)
                    .aria_label(format!("{} · {id} · {sources}", target.caption))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(4.))
                    .bg(theme.raised)
                    .p(px(6.))
                    .child(BODY.text(target.caption.clone()))
                    .child(SMALL.apply(div()).text_color(theme.muted).child(id))
                    .child(SMALL.text(sources))
            }))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            SMALL
                .apply(div())
                .px(px(12.))
                .text_color(theme.warn)
                .child(heading),
        )
        .children(pairs)
}
