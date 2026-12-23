//! Sources of an element of a composed graph (docs/design/graph-composition):
//! the stores it came from, its status and who supplied each field.
//! Provenance that cannot be read says why.

use std::collections::BTreeMap;

use gpui::{Div, Role, SharedString, div, prelude::*, px};
use relatitor_core::fleet::compose::{FieldEvidence, FieldState, StorePreview, TargetConflict};
use relatitor_core::fleet::context::source_label;
use relatitor_core::graph::provenance::{Status, provenance};
use relatitor_core::result::{Node, Relationship, fold_text};
use relatitor_core::shell::DatabaseId;

use crate::shell::Shell;
use crate::shell::composed::store_label;
use crate::theme::Theme;
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::key_value::KeyValueRow;
use crate::ui::section_caption::SectionCaption;
use crate::ui::value_view::{EXPANDED_CHARS, SHOW_ALL_CHARS};

pub(super) enum Element<'a> {
    Node(&'a Node),
    Relationship(&'a Relationship),
}

/// Saved copies keep the provenance properties. Only the open temporary
/// graph has field coverage, match decisions and the full set of competing targets.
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
            d.child(KeyValueRow::new("record status", status))
        });
    let Some(opened) = shell.composed.get(id) else {
        return Some(
            section.children(found.conflicts.into_iter().enumerate().map(
                |(i, (property, values))| {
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
                },
            )),
        );
    };
    let graph = opened.graph();
    let fields = shell.inspector.get(id)?.cells.evidence.get_or_init(|| {
        let mut fields = match element {
            Element::Node(node) => graph.node_fields(node),
            Element::Relationship(rel) => graph.relationship_fields(rel),
        };
        // Lead with disagreements, retaining property order within each group.
        fields.sort_by_key(|f| !f.conflicted);
        fields
            .into_iter()
            .map(|f| field_evidence(f, &graph.stores))
            .collect()
    });
    let section = match element {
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
    };
    Some(section.when(!fields.is_empty(), |d| {
        d.child(SectionCaption::new("Field evidence").count(fields.len() as u64))
            .children(
                fields
                    .iter()
                    .enumerate()
                    .map(|(i, field)| field_row(i, field, theme)),
            )
    }))
}

pub(in crate::shell) fn field_gap(state: &FieldState, store: &StorePreview) -> Option<String> {
    Some(match state {
        FieldState::Supplied(_) => return None,
        FieldState::Omitted => "Field omitted".into(),
        FieldState::NoRecord => "No match in selection".into(),
        FieldState::OutOfScope => "Outside chosen labels".into(),
        FieldState::Unknown => "Coverage unknown".into(),
        FieldState::Excluded => store.exclusion().map_or_else(
            || "Excluded".into(),
            |exclusion| format!("Excluded · {}", exclusion.reason()),
        ),
    })
}

/// Keep an empty value or significant whitespace distinguishable from a
/// missing value. An actual quote at the start also needs escaping.
pub(in crate::shell) fn field_value(value: String, limit: usize) -> String {
    let folded = fold_text(&value, usize::MAX, limit);
    let shown = folded.shown;
    let mut display = if shown.is_empty()
        || shown.trim() != shown
        || shown.starts_with('"')
        || shown.contains(char::is_control)
    {
        format!("{shown:?}")
    } else {
        shown.to_owned()
    };
    if folded.is_folded() {
        display.push_str(&format!("… ({})", folded.hidden_note()));
    }
    display
}

pub(super) struct Field {
    heading: SharedString,
    conflicted: bool,
    rows: Vec<EvidenceRow>,
}

struct EvidenceRow {
    supplied: bool,
    text: SharedString,
    sources: SharedString,
    description: SharedString,
}

/// Group identical values, keeping parallel edge values under their own
/// sources. Gaps stay separate even when their wording is a literal value.
fn field_evidence(field: FieldEvidence, stores: &[StorePreview]) -> Field {
    let mut values = BTreeMap::<String, Vec<String>>::new();
    let mut gaps = BTreeMap::<String, Vec<String>>::new();
    let mut count = 0;
    for (i, state) in field.sources.into_iter().enumerate() {
        let source = source_label(i, &stores[i].store().name);
        if let FieldState::Supplied(items) = state {
            count += 1;
            for value in items {
                values.entry(value).or_default().push(source.clone());
            }
        } else if let Some(reason) = field_gap(&state, &stores[i]) {
            gaps.entry(reason).or_default().push(source);
        }
    }
    let key = field.property;
    let suffix = if count == 1 { "source" } else { "sources" };
    let note = if field.conflicted {
        " · Conflict"
    } else if values.len() > 1 {
        " · Matched spellings"
    } else {
        ""
    };
    let heading = format!("{key} · {count} {suffix}{note}");
    let limit = if field.conflicted || values.len() > 1 {
        SHOW_ALL_CHARS
    } else {
        EXPANDED_CHARS
    };
    let rows = values
        .into_iter()
        .map(|(value, names)| (true, format!("= {}", field_value(value, limit)), names))
        .chain(
            gaps.into_iter()
                .map(|(reason, names)| (false, reason, names)),
        )
        .map(|(supplied, text, names)| {
            let sources = names.join(", ");
            let description = if supplied {
                format!("{key} {text} · {sources}")
            } else {
                format!("{key} · {text} · {sources}")
            };
            EvidenceRow {
                supplied,
                text: text.into(),
                sources: sources.into(),
                description: description.into(),
            }
        })
        .collect();
    Field {
        heading: heading.into(),
        conflicted: field.conflicted,
        rows,
    }
}

fn field_row(index: usize, field: &Field, theme: &Theme) -> Div {
    let selector = if field.conflicted {
        "inspector-conflict"
    } else {
        "inspector-field"
    };
    div()
        .debug_selector(move || format!("{selector}-{index}"))
        .mx(px(12.))
        .my(px(2.))
        .p(px(6.))
        .rounded(px(4.))
        .bg(theme.raised)
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            SMALL
                .apply(div().id(("field-title", index)))
                .role(Role::Label)
                .aria_label(field.heading.clone())
                .text_color(if field.conflicted {
                    theme.warn
                } else {
                    theme.accent
                })
                .child(field.heading.clone()),
        )
        .children(field.rows.iter().enumerate().map(|(row, evidence)| {
            div()
                .id(gpui::ElementId::Name(
                    format!("field-row-{index}-{row}").into(),
                ))
                .role(Role::Label)
                .aria_label(evidence.description.clone())
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(px(8.))
                .child(if evidence.supplied {
                    MONO.apply(div()).min_w_0().child(evidence.text.clone())
                } else {
                    SMALL
                        .apply(div())
                        .min_w_0()
                        .text_color(theme.muted)
                        .child(evidence.text.clone())
                })
                .child(
                    SMALL
                        .apply(div())
                        .min_w_0()
                        .text_color(theme.muted)
                        .child(evidence.sources.clone()),
                )
        }))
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
