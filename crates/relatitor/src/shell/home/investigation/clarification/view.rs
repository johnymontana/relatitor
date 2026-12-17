//! Show the original locally, then the exact three values to copy.
use super::super::view::control;
use super::*;
use crate::icons::Icon;
use crate::ui::{
    pill::Pill,
    popover::{Popover, popover_panel},
};
use gpui::Focusable;

fn field(selector: &'static str, title: &'static str, input: &Entity<TextInput>) -> Div {
    column()
        .flex_1()
        .min_w(px(150.))
        .child(SMALL.text(title))
        .child(
            div()
                .debug_selector(move || selector.into())
                .child(input.clone()),
        )
}

fn direction(task: &str, link: &PathStep) -> String {
    CandidatePath {
        from: task.into(),
        steps: vec![link.clone()],
    }
    .words()
}

impl Form {
    pub(in crate::shell::home::investigation) fn render(
        &self,
        shell: &Entity<Shell>,
        cx: &mut Context<Shell>,
    ) -> Div {
        let path = self.task.origin().path().display();
        let title = row()
            .child(HEADING.text("Add clarification"))
            .child(div().flex_1())
            .child(control(
                shell,
                "clarification-cancel",
                "Cancel draft",
                false,
                |s, _| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        if let Some(job) = tab.job.take() {
                            job.cancel();
                        }
                        tab.page = Page::Compare;
                        tab.notice = None;
                    }
                },
            ));
        let mut content = column().p_3().bg(cx.theme().raised).child(
            div()
                .debug_selector(|| "clarification-task".into())
                .child(format!("Original task · {}", cell_text(self.task.value()))),
        );
        let route = format!("Citation route · {} · Local only", self.route);
        content = content.child(
            div()
                .id("clarification-route")
                .role(gpui::Role::Heading)
                .aria_label(route.clone())
                .debug_selector(|| "clarification-route".into())
                .child(route),
        );
        let mut actions = row();
        let (selector, action) = match &self.step {
            Step::Pending(_) => ("clarification-wait", "Review in progress…"),
            Step::Destination => {
                content = content.child(self.compose_view(shell, cx));
                ("clarification-reselect", "Select destination task again")
            }
            Step::Preview {
                preview,
                acknowledged,
            } => {
                content = content.child(shared_fields(preview));
                let notes = preview.target().notes();
                content = content
                    .child(HEADING.text(format!("Existing notes on this link · {}", notes.len())));
                for (i, note) in notes.iter().enumerate() {
                    content = content.child(
                        div()
                            .debug_selector(move || format!("clarification-note-{i}"))
                            .child(format!(
                                "#{} · {}",
                                note.node.id,
                                cell_text(&Value::Node(note.node.clone()))
                            )),
                    );
                }
                actions = actions.child(control(
                    shell,
                    "clarification-revise",
                    "Revise draft",
                    false,
                    |s, _| {
                        if let Some(form) = s.form()
                            && matches!(form.step, Step::Preview { .. })
                        {
                            form.step = Step::Draft;
                        }
                    },
                ));
                if preview.duplicates().next().is_some() {
                    content = content.child(div().text_color(cx.theme().warn).child(
                        "Possible duplicate · An existing note has the same wording or reference.",
                    ));
                    actions = actions.child(control(
                        shell,
                        "clarification-duplicate",
                        if *acknowledged {
                            "Duplicate reviewed"
                        } else {
                            "I reviewed the duplicate"
                        },
                        *acknowledged,
                        |s, _| {
                            if let Some(form) = s.form()
                                && let Step::Preview {
                                    preview,
                                    acknowledged,
                                } = &mut form.step
                            {
                                preview.acknowledge_duplicates();
                                *acknowledged = true;
                            }
                        },
                    ));
                }
                ("clarification-stage", "Enter Edit mode and review")
            }
            Step::Mapping {
                vocabulary: vocab,
                destination,
            } => {
                actions = actions.child(control(
                    shell,
                    "clarification-back",
                    "Back to wording",
                    false,
                    |s, _| {
                        if let Some(form) = s.form()
                            && matches!(form.step, Step::Mapping { .. })
                        {
                            form.step = Step::Draft;
                        }
                    },
                ));
                content = content.child(self.mapping_view(vocab, destination, shell, cx));
                if matches!(destination, Destination::Proposal) {
                    ("clarification-types-review", "Review ontology proposal…")
                } else {
                    ("clarification-preview", "Preview note and link")
                }
            }
            Step::Draft => {
                content = content.child(self.compose_view(shell, cx));
                ("clarification-map", "Choose destination mapping")
            }
        };
        actions = actions.child(div().flex_1()).child(
            div().debug_selector(move || selector.into()).child(
                Button::new(selector, action)
                    .disabled(self.step.blocked())
                    .on_click(cx.listener(|s, _, window, cx| {
                        if let Some(tab) = s.fleet.investigation_mut()
                            && let Page::Clarification(form) = &tab.page
                            && matches!(form.step, Step::Draft)
                            && form.excerpt_bytes(cx).is_err()
                        {
                            tab.notice = None;
                            window.focus(&form.excerpt.focus_handle(cx), cx);
                        } else {
                            s.advance_clarification(cx);
                        }
                        cx.notify();
                    })),
            ),
        );
        column()
            .flex_1()
            .min_h_0()
            .child(title)
            .child(
                div()
                    .debug_selector(|| "clarification-destination".into())
                    .child(if matches!(self.step, Step::Destination) {
                        "Destination selection required".to_owned()
                    } else {
                        format!("Destination · {path}")
                    }),
            )
            .child(
                div()
                    .id(gpui::ElementId::Name(format!("{selector}-scroll").into()))
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(content),
            )
            .child(actions)
    }

    fn compose_view(&self, shell: &Entity<Shell>, cx: &App) -> Div {
        let Value::Node(record) = self.source.value() else {
            unreachable!()
        };
        let mut fields = row().child("Quote from");
        for (i, (key, value)) in record.properties.iter().enumerate() {
            if let Value::String(text) = value
                && !text.trim().is_empty()
            {
                if self.field == *key {
                    fields = fields.child(
                        Pill::new(("source-property", i), format!("Selected · {key}"))
                            .tone(crate::ui::pill::PillTone::Accent),
                    );
                    continue;
                }
                let name = key.clone();
                fields = fields.child(control(
                    shell,
                    format!("clarification-field-{i}"),
                    key.clone(),
                    false,
                    move |s, cx| {
                        if let Some(form) = s.form()
                            && matches!(form.step, Step::Draft | Step::Destination)
                        {
                            form.field = name.clone();
                            form.restore_source(cx);
                        }
                    },
                ));
            }
        }
        fields =
            fields.child(SMALL.text("Drag or use Shift and the arrow keys to select a passage."));
        let input = self.source_text.read(cx);
        let selected = input.selection();
        let count = input.text()[selected.clone()].chars().count();
        let selection = self.selection(cx);
        let range = if selected.is_empty() {
            format!("0/{MAX_EXCERPT} selected")
        } else {
            let start = input.text()[..selected.start].chars().count();
            let mut label = format!(
                "Characters {}–{} · {count}/{MAX_EXCERPT} selected",
                start + 1,
                start + count
            );
            if let Err(problem) = &selection {
                label.push_str(" · ");
                label.push_str(problem);
            }
            label
        };
        let excerpt = self.excerpt.read(cx).text();
        let count = excerpt.chars().count();
        let checked = self.excerpt_bytes(cx);
        let hint = match &checked {
            Ok(bytes) => {
                let start = self.original()[..bytes.start].chars().count();
                format!(
                    "Source characters {}–{} · Commit copies only these three fields.",
                    start + 1,
                    start + count
                )
            }
            Err(problem) => problem.to_string(),
        };
        let counter = format!("{count}/{MAX_EXCERPT} characters · {hint}");
        column()
            .child(HEADING.text("Evidence · local draft"))
            .child(SMALL.text(self.source.origin().path().display().to_string()))
            .child(fields)
            .child(
                div()
                    .debug_selector(|| "clarification-source".into())
                    .child(self.source_text.clone()),
            )
            .child(
                row()
                    .child(control(
                        shell,
                        "clarification-use-selection",
                        "Use selection",
                        selection.is_err(),
                        Shell::use_selection,
                    ))
                    .child(control(
                        shell,
                        "clarification-restore",
                        "Restore source",
                        false,
                        Shell::restore_source,
                    ))
                    .child(
                        SMALL
                            .apply(div())
                            .id("clarification-selection")
                            .role(gpui::Role::Status)
                            .aria_label(range.clone())
                            .debug_selector(|| "clarification-selection".into())
                            .when(selection.is_err() && !selected.is_empty(), |d| {
                                d.text_color(cx.theme().warn)
                            })
                            .child(range),
                    ),
            )
            .child(
                row()
                    .child(field(
                        "clarification-wording",
                        "Clarification",
                        &self.wording,
                    ))
                    .child(field(
                        "clarification-reference",
                        "Reference to copy",
                        &self.reference,
                    )),
            )
            .child(field(
                "clarification-excerpt",
                "Excerpt to copy",
                &self.excerpt,
            ))
            .child(
                SMALL
                    .apply(div())
                    .id("clarification-counter")
                    .role(gpui::Role::Status)
                    .aria_label(counter.clone())
                    .debug_selector(|| "clarification-counter".into())
                    .when(checked.is_err(), |d| {
                        d.debug_selector(|| "clarification-excerpt-error".into())
                            .text_color(cx.theme().warn)
                    })
                    .child(counter),
            )
    }

    fn mapping_view(
        &self,
        vocab: &Vocabulary,
        destination: &Destination,
        shell: &Entity<Shell>,
        cx: &mut Context<Shell>,
    ) -> Div {
        let mut panel = column().child(HEADING.text("Destination vocabulary"));
        for (i, (step, fields)) in vocab.links.iter().enumerate() {
            let link = step.clone();
            let selected =
                matches!(destination, Destination::Existing {mapping, ..} if &mapping.link == step);
            panel = panel.child(
                row()
                    .child(control(
                        shell,
                        format!("clarification-link-{i}"),
                        direction(&vocab.task_label, step),
                        selected,
                        move |s, _| {
                            if let Some(f) = s.form()
                                && let Step::Mapping {
                                    vocabulary,
                                    destination,
                                } = &mut f.step
                            {
                                *destination = Destination::existing(vocabulary, &link);
                            }
                        },
                    ))
                    .child(SMALL.text(format!("String properties · {}", fields.len()))),
            );
        }
        panel = panel.child(row().child(control(
            shell,
            "clarification-propose",
            "Propose new types",
            matches!(destination, Destination::Proposal),
            |s, _| {
                if let Some(f) = s.form()
                    && let Step::Mapping { destination, .. } = &mut f.step
                {
                    *destination = Destination::Proposal;
                }
            },
        )));
        match destination {
            Destination::Unavailable => return panel.child(format!(
                "No existing links for {}. Propose new types to review a separate ontology change.",
                vocab.task_label
            )),
            Destination::Existing { mapping, picker } => {
                let names = &vocab.links[&mapping.link];
                panel = panel.child(format!(
                    "Selected link · {}",
                    direction(&vocab.task_label, &mapping.link)
                ));
                if names.len() < 3 {
                    panel = panel.child(div().debug_selector(|| "clarification-missing-fields".into())
                        .text_color(cx.theme().warn)
                        .child(format!("{} has {} of the 3 string properties needed. Choose another link or propose new types.", mapping.link.to, names.len())));
                } else {
                    panel = panel.child(SMALL.text("Choose three different string properties. Clear a selection to use it for another role."));
                }
                let mut fields = row();
                for (role, value) in [
                    (Role::Wording, &self.wording),
                    (Role::Reference, &self.reference),
                    (Role::Excerpt, &self.excerpt),
                ] {
                    let active = picker.as_ref().filter(|p| p.role == role);
                    fields = fields.child(
                        column()
                            .flex_1()
                            .min_w(px(270.))
                            .child(property_picker(role, mapping, names, active, cx))
                            .child(
                                SMALL
                                    .apply(div())
                                    .truncate()
                                    .debug_selector(move || {
                                        format!("clarification-sample-{}", role.title())
                                    })
                                    .child(value.read(cx).text().to_owned()),
                            ),
                    );
                }
                return panel.child(fields);
            }
            Destination::Proposal => {}
        }
        panel = panel
            .child("Review and save the ontology separately. Saving it creates no note.")
            .child(
                row()
                    .child(field("clarification-label", "New label", &self.label))
                    .child(field("clarification-kind", "New relationship", &self.kind))
                    .child(control(
                        shell,
                        "clarification-direction",
                        if self.forward {
                            "Task → note"
                        } else {
                            "Note → task"
                        },
                        false,
                        |s, _| {
                            if let Some(f) = s.form()
                                && matches!(
                                    f.step,
                                    Step::Mapping {
                                        destination: Destination::Proposal,
                                        ..
                                    }
                                )
                            {
                                f.forward = !f.forward;
                            }
                        },
                    )),
            );
        panel.child(
            row()
                .child(field(
                    "clarification-text-key",
                    "Wording property",
                    &self.properties[0],
                ))
                .child(field(
                    "clarification-reference-key",
                    "Reference property",
                    &self.properties[1],
                ))
                .child(field(
                    "clarification-excerpt-key",
                    "Excerpt property",
                    &self.properties[2],
                )),
        )
    }
}

fn property_picker(
    role: Role,
    mapping: &NoteMapping,
    names: &std::collections::BTreeSet<String>,
    picker: Option<&Picker>,
    cx: &mut Context<Shell>,
) -> Popover {
    let title = role.title();
    let value = mapping.field(role);
    let label = format!(
        "{title} · {}",
        if value.is_empty() {
            "Choose property"
        } else {
            value
        }
    );
    let trigger = Pill::new(format!("clarification-property-{title}"), label.clone())
        .bounded_label(px(264.), label)
        .icon(Icon::ChevronDown)
        .disabled(names.is_empty())
        .on_click(cx.listener(move |s, _, _, cx| {
            s.set_clarification_picker(Some(role), cx);
        }));
    let weak = cx.entity().downgrade();
    let popover = Popover::new(format!("clarification-choices-{title}"), picker.is_some())
        .trigger(
            div()
                .debug_selector(move || format!("clarification-pick-{title}"))
                .child(trigger),
        )
        .on_dismiss(move |_, cx| {
            weak.update(cx, |s, cx| s.set_clarification_picker(None, cx))
                .ok();
        });
    let Some(picker) = picker else { return popover };
    let needle = picker.filter.read(cx).text().trim().to_lowercase();
    let mut choices = column()
        .id("clarification-options")
        .max_h(px(190.))
        .overflow_y_scroll();
    let mut empty = true;
    for (i, name) in names.iter().enumerate() {
        if !name.to_lowercase().contains(&needle) {
            continue;
        }
        empty = false;
        let option = div().debug_selector(move || format!("clarification-option-{i}"));
        if let Some(owner) = mapping.assigned_to(name) {
            let label = if owner == role {
                format!("Selected · {name}")
            } else {
                format!("Used by {} · {name}", owner.title())
            };
            choices = choices.child(SMALL.apply(option).truncate().child(label));
        } else {
            let name = name.clone();
            let button = Pill::new(("clarification-option", i), name.clone())
                .bounded_label(px(310.), name.clone())
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.choose_clarification_property(role, &name);
                    cx.notify();
                }));
            choices = choices.child(option.child(button));
        }
    }
    popover.content(
        popover_panel(cx.theme())
            .w(px(340.))
            .debug_selector(|| "clarification-field-picker".into())
            .child(HEADING.text(format!("{title} property")))
            .child(picker.filter.clone())
            .child(choices.when(empty, |d| {
                d.child("No string properties match this search.")
            }))
            .child(control(
                &cx.entity(),
                "clarification-clear",
                "Clear selection",
                value.is_empty(),
                move |s, _| {
                    s.choose_clarification_property(role, "");
                },
            )),
    )
}

fn shared_fields(preview: &Preview) -> Div {
    let draft = preview.draft();
    let map = preview.mapping();
    let mut panel = column()
        .child(HEADING.text(format!("New {} · three string properties", map.link.to)))
        .child(
            div()
                .debug_selector(|| "clarification-link".into())
                .child(direction(draft.task.owner().name(), &map.link)),
        );
    for (selector, role, value) in [
        (
            "clarification-share-wording",
            Role::Wording,
            draft.wording.as_str(),
        ),
        (
            "clarification-share-reference",
            Role::Reference,
            draft.citation.reference(),
        ),
        (
            "clarification-share-excerpt",
            Role::Excerpt,
            draft.citation.excerpt(),
        ),
    ] {
        let name = map.field(role);
        let role = role.title();
        panel = panel.child(
            div()
                .debug_selector(move || selector.into())
                .child(format!("{role} · {}.{name} · {value:?}", map.link.to)),
        );
    }
    panel.child("The link has no properties. Commit adds the note and link together. Both original records stay unchanged.")
}
