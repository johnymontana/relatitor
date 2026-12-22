//! A single graph surface and a YAML editor, with a type inspector.

use gpui::{AnyElement, Context, Focusable, Window, div, prelude::*, px};
use relatitor_core::{ontology::studio::Type, shell::DatabaseId};

use super::super::{graph_or, placeholder, placeholder_element, tab_icon};
use super::{Slot, Studio, TAB, form::Mode, history};
use crate::{
    icons::Icon,
    shell::Shell,
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::Button, empty_state::EmptyState, list_row::ListRow, progress::InlineProgress,
        section_caption::SectionCaption,
    },
};

pub fn render(shell: &Shell, _window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let Some(id) = shell.workspace().active_id() else {
        return div().into_any_element();
    };
    let retry = || {
        Button::new("retry-ontology", "Retry").on_click(cx.listener(move |shell, _, _, cx| {
            shell.ontology.drop_for(id);
            cx.notify();
        }))
    };
    let studio = match shell.ontology.0.get(&id) {
        Some(Slot::Ready(studio)) => studio,
        Some(Slot::Panel(panel)) => {
            return history::render(panel, id, shell.composed.write_restriction(id), cx);
        }
        Some(Slot::Failed(error)) => {
            return placeholder(
                EmptyState::new(Icon::Warning, "Could not load the ontology")
                    .message(error.clone())
                    .action(retry()),
            );
        }
        Some(Slot::InvalidStored(invalid)) => {
            return placeholder(
                EmptyState::new(Icon::Warning, "The stored ontology is invalid")
                    .message(
                        invalid
                            .problems
                            .iter()
                            .map(|p| p.message.as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )
                    .action(
                        div()
                            .flex()
                            .gap_2()
                            .child(retry())
                            .child(history::button(id, cx)),
                    ),
            );
        }
        Some(Slot::Empty) => return super::draft::empty(id, cx),
        Some(Slot::Sharing) => return super::draft::sharing(shell, id, cx),
        Some(Slot::Drafting(job)) => return super::draft::pending(id, job, cx),
        Some(Slot::DraftProblems(issues)) => return super::draft::problems(id, issues, cx),
        _ => {
            return placeholder_element(
                InlineProgress::new("ontology-load", "Reading the ontology…").into_any_element(),
            );
        }
    };
    let theme = cx.theme().clone();
    let model = studio.draft.document().model();
    let missing = model.relationships.len().saturating_sub(
        shell
            .workspace()
            .get(id)
            .and_then(|db| db.graph(TAB))
            .map_or(0, |g| g.relationships().len()),
    );
    let counts = format!(
        "{} node types · {} relationship types",
        model.nodes.len(),
        model.relationships.len()
    );
    let graph = graph_or(shell, TAB, || {
        if model.nodes.is_empty() {
            placeholder(EmptyState::new(tab_icon(TAB), "Add a node type to begin"))
        } else {
            types(id, studio, cx)
        }
    });
    let status = if studio.pending {
        "Checking…"
    } else if studio.unsaved(cx) {
        "Draft · unsaved"
    } else {
        "Stored"
    };
    let header = || {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.line)
    };
    let column = || {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
    };
    let left = column()
        .debug_selector(|| "ontology-graph".into())
        .border_r_1()
        .border_color(theme.line)
        .child(
            header()
                .child(
                    Button::new("ontology-add-node", "+ Node type")
                        .disabled(!studio.valid())
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.start_ontology_edit(id, Mode::Node, None, window, cx)
                        })),
                )
                .child(
                    Button::new("ontology-add-relationship", "+ Relationship")
                        .disabled(!studio.valid() || model.nodes.is_empty())
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.start_ontology_edit(id, Mode::Relationship, None, window, cx)
                        })),
                )
                .child(
                    div().debug_selector(|| "ontology-drift".into()).child(
                        Button::new("ontology-drift", "Drift")
                            .disabled(!studio.valid())
                            .on_click(
                                cx.listener(move |shell, _, _, cx| shell.check_drift(id, cx)),
                            ),
                    ),
                ),
        )
        .child(div().flex_1().min_h_0().child(graph))
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .border_t_1()
                .border_color(theme.line)
                .px_3()
                .py_2()
                .child(counts)
                .when(missing > 0, |d| {
                    d.child(format!(" · {missing} without matching endpoints"))
                })
                .when(!studio.problems.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(theme.warn)
                            .child("Showing the last valid graph."),
                    )
                }),
        );
    let right = column()
        .debug_selector(|| "ontology-document".into())
        .child(
            header()
                .child("YAML")
                .child(
                    SMALL
                        .apply(div())
                        .flex_1()
                        .text_color(theme.muted)
                        .child(status),
                )
                .child(
                    Button::new("ontology-validate", "Validate")
                        .disabled(studio.pending)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.validate_ontology(id, true, cx)
                        })),
                )
                .child(history::button(id, cx))
                .child(
                    div().debug_selector(|| "ontology-save".into()).child(
                        Button::new("ontology-save", "Save…")
                            .disabled(!studio.valid() || !studio.unsaved(cx))
                            .on_click(
                                cx.listener(move |shell, _, _, cx| shell.review_ontology(id, cx)),
                            ),
                    ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .p_2()
                .child(studio.editor.clone()),
        )
        .child(problems(studio, cx))
        .children(super::drift::panel(shell, id, cx));
    div()
        .size_full()
        .flex()
        .child(left)
        .child(right)
        .into_any_element()
}

fn problems(studio: &Studio, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let area = SMALL
        .apply(div())
        .border_t_1()
        .border_color(theme.line)
        .px_3()
        .py_2();
    if studio.problems.is_empty() {
        return area
            .text_color(if studio.pending {
                theme.muted
            } else {
                theme.ok
            })
            .child(if studio.pending {
                "Validating…"
            } else {
                "Valid ontology"
            })
            .into_any_element();
    }
    area.id("ontology-problems")
        .debug_selector(|| "ontology-problems".into())
        .max_h(px(146.))
        .overflow_y_scroll()
        .text_color(theme.danger)
        .child(format!("Problems ({})", studio.problems.len()))
        .children(studio.problems.iter().enumerate().map(|(i, problem)| {
            let row = div().id(("ontology-problem", i)).py_1();
            if let Some(position) = problem.position {
                let editor = studio.editor.clone();
                row.cursor_pointer()
                    .hover(|d| d.bg(theme.raised_2))
                    .child(format!(
                        "Line {}, column {} · {}",
                        position.line, position.column, problem.message
                    ))
                    .on_click(move |_, window, cx| {
                        window.focus(&editor.focus_handle(cx), cx);
                        editor.update(cx, |editor, cx| {
                            let offset = position.offset(editor.text());
                            editor.reveal(offset..offset, cx);
                        });
                    })
            } else {
                row.child(problem.message.clone())
            }
        }))
        .into_any_element()
}

/// The same list makes every type reachable on a host without a graph view.
fn types(id: DatabaseId, studio: &Studio, cx: &mut Context<Shell>) -> AnyElement {
    let model = studio.draft.document().model();
    let entries = model
        .nodes
        .keys()
        .cloned()
        .map(Type::Node)
        .chain(model.relationships.keys().cloned().map(Type::Relationship));
    div()
        .id("ontology-types")
        .size_full()
        .overflow_y_scroll()
        .children(entries.enumerate().map(|(i, entry)| {
            let key = match &entry {
                Type::Node(id) | Type::Relationship(id) => id,
            };
            let name = entry.name(model).unwrap_or(key);
            let label = if key == name {
                name.into()
            } else {
                format!("{name} · {key}")
            };
            ListRow::new(("ontology-type", i), label)
                .selected(Some(&entry) == studio.selected.as_ref())
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.select_ontology_type(id, Some(entry.clone()), true, cx)
                }))
        }))
        .into_any_element()
}

pub fn inspector(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let Some(id) = shell.workspace().active_id() else {
        return div().into_any_element();
    };
    let Some(studio) = shell.ontology.get(id) else {
        return SectionCaption::new("Ontology").rule().into_any_element();
    };
    let panel = div()
        .size_full()
        .flex()
        .flex_col()
        .child(SectionCaption::new("Ontology").rule());
    if let Some(form) = &studio.form {
        return panel
            .child(
                div()
                    .id("ontology-form")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(form.render(id, cx)),
            )
            .into_any_element();
    }
    let theme = cx.theme().clone();
    let Some(entry) = &studio.selected else {
        return panel
            .child(
                SMALL
                    .apply(div())
                    .p_3()
                    .text_color(theme.muted)
                    .child("Select a type to edit its name or properties."),
            )
            .child(div().flex_1().min_h_0().child(types(id, studio, cx)))
            .into_any_element();
    };
    let model = studio.draft.document().model();
    let name = entry.name(model).unwrap_or_default().to_owned();
    let kind = match entry {
        Type::Node(id) => format!("Node type · {id}"),
        Type::Relationship(id) => format!("Relationship type · {id}"),
    };
    let properties = entry.properties(model);
    panel
        .child(
            div()
                .flex()
                .flex_col()
                .px_3()
                .pt_3()
                .gap_2()
                .child(SMALL.apply(div()).text_color(theme.muted).child(kind))
                .child(name)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("ontology-rename", "Rename")
                                .disabled(!studio.valid())
                                .on_click(cx.listener(move |shell, _, window, cx| {
                                    shell.start_ontology_edit(id, Mode::Rename, None, window, cx)
                                })),
                        )
                        .child(
                            Button::new("ontology-property", "+ Property")
                                .disabled(!studio.valid())
                                .on_click(cx.listener(move |shell, _, window, cx| {
                                    shell.start_ontology_edit(id, Mode::Property, None, window, cx)
                                })),
                        ),
                ),
        )
        .child(SectionCaption::new("Properties").count(properties.len() as u64))
        .child(
            div()
                .id("ontology-properties")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(properties.into_iter().enumerate().map(|(i, (key, kind))| {
                    let key = key.to_owned();
                    ListRow::new(("ontology-property-row", i), format!("{key} · {kind}"))
                        .disabled(!studio.valid())
                        .on_click(cx.listener(move |shell, _, window, cx| {
                            shell.start_ontology_edit(
                                id,
                                Mode::Property,
                                Some((&key, kind.as_str())),
                                window,
                                cx,
                            )
                        }))
                })),
        )
        .into_any_element()
}
