use super::*;
use crate::shell::home::investigation::view::back;
use relatitor_core::{
    fleet::references::{ComparedRecord, SnapshotNode, compare_records},
    result::Value,
};

fn comparison_status(
    id: impl Into<gpui::ElementId>,
    text: impl Into<gpui::SharedString>,
) -> impl IntoElement {
    let text = text.into();
    div()
        .id(id)
        .min_w_0()
        .max_w_full()
        .role(gpui::Role::Status)
        .aria_label(text.clone())
        .child(text)
}

impl Investigation {
    pub(in crate::shell::home::investigation) fn comparison(&self, shell: &Entity<Shell>) -> Div {
        let bindings = self
            .selected
            .iter()
            .map(|pick| pick.reference(self).map(|r| r.snapshot_node()))
            .collect::<Vec<_>>();
        let groups = compare_records(self.selected.iter().zip(&bindings).map(|(pick, binding)| {
            let node = binding.unwrap_or(None);
            (node, pick.record(self).reference.as_deref())
        }));
        let count = groups.len();
        let total = self.selected.len();
        let summary = format!(
            "{count} record{} · {total} occurrence{}",
            if count == 1 { "" } else { "s" },
            if total == 1 { "" } else { "s" }
        );
        let heading = row()
            .flex_none()
            .child(back(shell))
            .child(HEADING.text("Compare records"))
            .child(comparison_status("fleet-record-count", summary))
            .child(self.handoff.review_button(shell));
        // Keep the two choices beside the action, outside the scrolling records.
        let mut roles = row().flex_none().debug_selector(|| "fleet-roles".into());
        for (name, pick) in [("Citation", self.citation), ("Task", self.task)] {
            let label = match pick {
                Some(pick) => format!(
                    "{name} · {} · {}",
                    pick.hit(self).context,
                    pick.record(self).title()
                ),
                None => format!("{name} · Choose a record"),
            };
            roles = roles.child(comparison_status(name, label));
        }
        roles = roles.child(control(
            shell,
            "fleet-clarify",
            "Add clarification…",
            self.busy() || self.stale || self.citation.is_none() || self.task.is_none(),
            Shell::start_clarification,
        ));
        let shell = shell.clone();
        let results_id = self.results_id.clone();
        let selected = self.selected.clone();
        let records = gpui::container_query(move |size, _, cx| {
            let mut list = column()
                .id("fleet-compare-records")
                .debug_selector(|| "fleet-compare-records".into())
                .size_full()
                .overflow_y_scroll();
            if let Some(tab) = shell.read(cx).fleet.investigation()
                && Arc::ptr_eq(&results_id, &tab.results_id)
                && tab.selected == selected
            {
                // Reserve 88 px for labels. Stack one record at a time if
                // the two sets of role controls would be cramped.
                let width = f32::from(size.width);
                let across = if width < 920. {
                    1
                } else {
                    ((width - 88.) / 360.) as usize
                };
                for (i, chunk) in groups.chunks(across).enumerate() {
                    list = list.child(tab.record_table(chunk, &bindings, i * across, &shell, cx));
                }
            }
            list
        });
        column()
            .flex_1()
            .min_h_0()
            .child(heading)
            .child(roles)
            .child(records.flex_1().min_h_0())
    }

    fn record_table(
        &self,
        groups: &[ComparedRecord],
        bindings: &[Result<Option<SnapshotNode>, Issue>],
        start: usize,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let row = |field: &'static str| {
            div()
                .id(field)
                .role(gpui::Role::Row)
                .flex()
                .flex_none()
                .min_w_0()
                .border_b_1()
                .border_color(cx.theme().line)
                .child(
                    div()
                        .id("field")
                        .role(gpui::Role::RowHeader)
                        .aria_label(field)
                        .w(px(88.))
                        .flex_none()
                        .px_2()
                        .py_1()
                        .text_color(cx.theme().muted)
                        .child(field),
                )
        };
        let mut header = row("Record");
        let mut fields = ["Wording", "Project", "Release", "Status", "Date", "Source"].map(row);
        for (offset, group) in groups.iter().enumerate() {
            let i = start + offset;
            // Mapped and direct occurrences of the same node can have
            // different wording fields. Keep the user's exact route.
            let pick = group
                .occurrences
                .iter()
                .map(|&j| self.selected[j])
                .find(|&p| self.citation == Some(p) || self.task == Some(p))
                .unwrap_or(self.selected[group.occurrences[0]]);
            let hit = pick.hit(self);
            let record = pick.record(self);
            let heading = format!("{} · {}", hit.context, record.title());
            let mut item = column()
                .id(("record", i))
                .role(gpui::Role::ColumnHeader)
                .aria_label(heading.clone())
                .flex_1()
                .gap_1()
                .p_2()
                .debug_selector(move || format!("fleet-comparison-{i}"))
                .child(HEADING.text(heading));
            if group.occurrences.len() > 1 {
                item = item.child(comparison_status(
                    ("fleet-same-node", i),
                    "These occurrences reach the same node in this snapshot.",
                ));
            }
            if group.shared_reference
                && let Some(reference) = &record.reference
            {
                item = item.child(comparison_status(
                    ("fleet-shared-reference", i),
                    format!("Shared reference · Separate records name {reference}."),
                ));
            }
            for &index in &group.occurrences {
                item = item.child(self.occurrence(
                    index,
                    group.bound,
                    bindings[index].as_ref().err().copied(),
                    shell,
                    cx,
                ));
            }
            header = header.child(item);
            let wording = record
                .wording_property(&[])
                .and_then(|key| record.text(key));
            let source = pick.source(self);
            let values = [
                wording,
                record.project.as_deref(),
                record.release.as_deref(),
                record.status.as_deref(),
                record.date.as_deref(),
                Some(source.as_str()),
            ];
            for (j, (field, value)) in fields.iter_mut().zip(values).enumerate() {
                let value = value.unwrap_or("—").to_owned();
                field.extend([div()
                    .id(("value", i))
                    .role(gpui::Role::Cell)
                    .debug_selector(move || format!("fleet-field-{i}-{j}"))
                    .aria_label(value.clone())
                    .min_w_0()
                    .flex_1()
                    .px_2()
                    .py_1()
                    .child(value)
                    .into_any_element()]);
            }
        }
        column()
            .id(("fleet-record-table", start))
            .role(gpui::Role::Table)
            .gap_0()
            .flex_none()
            .bg(cx.theme().raised)
            .child(header)
            .children(fields)
    }

    fn occurrence(
        &self,
        i: usize,
        bound: bool,
        issue: Option<Issue>,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> Div {
        let pick = self.selected[i];
        let hit = pick.hit(self);
        let route = pick.route(self);
        let origin = column()
            .debug_selector(move || format!("fleet-origin-{i}"))
            .gap_1()
            .border_t_1()
            .border_color(cx.theme().line)
            .pt_1()
            .child(
                div()
                    .id(("fleet-route", i))
                    .role(gpui::Role::Heading)
                    .aria_label(route.clone())
                    .child(route.clone()),
            );
        let expanded = self.expanded_origins.contains(&pick);
        let cited = self.citation == Some(pick);
        let task = self.task == Some(pick);
        let buttons = row()
            .gap_1()
            .child(view::button(
                shell,
                format!("fleet-handoff-add-{i}"),
                |id| {
                    Button::new(id, "Add to handoff")
                        .aria_label(format!("Add to handoff · {} · {route}", hit.context))
                        .disabled(!bound || self.busy() || self.stale)
                },
                move |s, _, cx| s.add_to_handoff(pick, cx),
            ))
            .child(control(
                shell,
                format!("fleet-origin-details-{i}"),
                if expanded {
                    "Hide details"
                } else {
                    "Show details"
                },
                false,
                move |s, _| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        if expanded {
                            tab.expanded_origins.retain(|p| *p != pick);
                        } else {
                            tab.expanded_origins.push(pick);
                        }
                    }
                },
            ))
            .child(self.inspect_button(pick, format!("fleet-compare-inspect-{i}"), shell))
            .child(view::button(
                shell,
                format!("fleet-cite-{i}"),
                |id| {
                    let label = if cited {
                        "Clear citation"
                    } else {
                        "Select for citation"
                    };
                    Button::new(id, label)
                        .aria_label(format!("{label} · {} · {route}", hit.context))
                        .disabled(
                            self.busy()
                                || !bound
                                || self.task.is_some_and(|task| task.db == pick.db),
                        )
                },
                move |s, _, _| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        tab.citation = (!cited).then_some(pick);
                    }
                },
            ))
            .child(view::button(
                shell,
                format!("fleet-task-{i}"),
                |id| {
                    let label = if task { "Clear task" } else { "Select as task" };
                    Button::new(id, label)
                        .aria_label(format!("{label} · {} · {route}", hit.context))
                        .disabled(
                            self.busy()
                                || !bound
                                || self.citation.is_some_and(|source| source.db == pick.db),
                        )
                },
                move |s, _, _| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        tab.task = (!task).then_some(pick);
                    }
                },
            ));
        origin
            .when_some(issue, |d, issue| {
                d.child(comparison_status(
                    ("fleet-binding-error", i),
                    inspect::unavailable(issue),
                ))
            })
            .child(buttons)
            .when(expanded, |d| {
                let mut details = column()
                    .debug_selector(move || format!("fleet-origin-passage-{i}"))
                    .child(hit.passage.clone())
                    .children(hit.reasons.iter().map(|r| SMALL.text(reason(r))));
                for (name, value) in &pick.record(self).node.properties {
                    if let Value::String(text) = value {
                        details = details.child(format!("{name} · {text}"));
                    }
                }
                d.child(if let Position::Path(path, step) = pick.position {
                    details.children(hit.trace.paths[path].steps[..=step].iter().map(link_text))
                } else {
                    details
                })
            })
    }
}
