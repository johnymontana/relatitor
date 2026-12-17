//! Show the original locally, then the exact three values to copy.
use super::super::view::control;
use super::*;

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
        cx: &App,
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
                content = content.child(self.compose_view(shell));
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
                link,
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
                content = content.child(self.mapping_view(vocab, link.as_ref(), shell));
                if link.is_some() {
                    ("clarification-preview", "Preview note and link")
                } else {
                    ("clarification-types-review", "Review ontology proposal…")
                }
            }
            Step::Draft => {
                content = content.child(self.compose_view(shell));
                ("clarification-map", "Choose destination mapping")
            }
        };
        actions = actions.child(div().flex_1()).child(control(
            shell,
            selector,
            action,
            self.step.blocked(),
            Shell::advance_clarification,
        ));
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

    fn compose_view(&self, shell: &Entity<Shell>) -> Div {
        let Value::Node(record) = self.source.value() else {
            unreachable!()
        };
        let mut fields = row().child("Quote from");
        for (i, (key, value)) in record.properties.iter().enumerate() {
            if let Value::String(text) = value
                && !text.trim().is_empty()
            {
                let name = key.clone();
                fields = fields.child(control(
                    shell,
                    format!("clarification-field-{i}"),
                    key.clone(),
                    self.field == *key,
                    move |s, cx| {
                        if let Some(form) = s.form()
                            && matches!(form.step, Step::Draft | Step::Destination)
                        {
                            form.field = name.clone();
                            let excerpt = first_excerpt(form.original());
                            form.excerpt
                                .update(cx, |input, cx| input.set_text(&excerpt, cx));
                        }
                    },
                ));
            }
        }
        let guidance = format!(
            "Keep one exact passage of up to {MAX_EXCERPT} characters. Commit copies only these three fields."
        );
        column()
            .child(HEADING.text("Evidence · local draft"))
            .child(SMALL.text(self.source.origin().path().display().to_string()))
            .child(fields)
            .child(self.original().to_owned())
            .child(field(
                "clarification-wording",
                "Clarification",
                &self.wording,
            ))
            .child(field(
                "clarification-reference",
                "Reference to copy",
                &self.reference,
            ))
            .child(field(
                "clarification-excerpt",
                "Excerpt to copy",
                &self.excerpt,
            ))
            .child(SMALL.text(guidance))
    }

    fn mapping_view(
        &self,
        vocab: &Vocabulary,
        selected: Option<&PathStep>,
        shell: &Entity<Shell>,
    ) -> Div {
        let mut panel = column().child(HEADING.text("Destination vocabulary"));
        if vocab.links.is_empty() {
            panel = panel.child("No existing relationships found for this label.");
        }
        for (i, (step, fields)) in vocab.links.iter().enumerate() {
            let link = step.clone();
            let list = fields.iter().cloned().collect::<Vec<_>>().join(", ");
            panel = panel.child(
                row()
                    .child(control(
                        shell,
                        format!("clarification-link-{i}"),
                        direction(&vocab.task_label, step),
                        selected == Some(step),
                        move |s, _| {
                            if let Some(f) = s.form()
                                && let Step::Mapping { link: current, .. } = &mut f.step
                            {
                                *current = Some(link.clone());
                            }
                        },
                    ))
                    .child(format!("String properties · {list}")),
            );
        }
        panel = panel.child(row().child(control(
            shell,
            "clarification-propose",
            "Propose new types",
            selected.is_none(),
            |s, _| {
                if let Some(f) = s.form()
                    && let Step::Mapping { link, .. } = &mut f.step
                {
                    *link = None;
                }
            },
        )));
        if let Some(step) = selected {
            panel = panel.child(format!(
                "Selected link · {}",
                direction(&vocab.task_label, step)
            ));
        } else {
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
                                    && matches!(f.step, Step::Mapping { link: None, .. })
                                {
                                    f.forward = !f.forward;
                                }
                            },
                        )),
                );
        }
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
    for (selector, role, name, value) in [
        (
            "clarification-share-wording",
            "Wording",
            &map.text,
            draft.wording.as_str(),
        ),
        (
            "clarification-share-reference",
            "Reference",
            &map.citation,
            draft.citation.reference(),
        ),
        (
            "clarification-share-excerpt",
            "Excerpt",
            &map.excerpt,
            draft.citation.excerpt(),
        ),
    ] {
        panel = panel.child(
            div()
                .debug_selector(move || selector.into())
                .child(format!("{role} · {}.{name} · {value:?}", map.link.to)),
        );
    }
    panel.child("The link has no properties. Commit adds the note and link together. Both original records stay unchanged.")
}
