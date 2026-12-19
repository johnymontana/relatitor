//! Explicit maintenance of a fixed set of Fleet rows. Scanning, reading
//! previews and running each confirmed operation are background work.
mod ontology_targets;

use super::{Shell, Tool};
use crate::{
    shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    theme::ActiveTheme,
    typography::{HEADING, SMALL},
    ui::{button::Button, tooltip::Tooltip},
};
use gpui::{
    AnyElement, AppContext as _, Context, PathPromptOptions, Window, actions, div, prelude::*, px,
};
use ontology_targets::Targets;
use relatitor_core::{
    fleet::{
        Row,
        maintenance::{self, Action, Entry, InUse, Outcome},
    },
    ontology::Document,
};
use std::path::PathBuf;

actions!(
    fleet,
    [
        Maintenance,
        BackupSelected,
        CheckpointSelected,
        CopyOntology,
        NextOntologyRemoval,
        ToggleOntologyDiff
    ]
);
pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Fleet;
    r.register(ActionEntry::new::<Maintenance>(
        "fleet.maintenance",
        "Review fleet actions",
        Fleet,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<BackupSelected>(
        "fleet.backup",
        "Back up selected databases…",
        Fleet,
        MapsTo::Relate("relate clone"),
    ))?;
    r.register(ActionEntry::new::<CheckpointSelected>(
        "fleet.checkpoint",
        "Checkpoint selected databases…",
        Fleet,
        MapsTo::Relate(".checkpoint"),
    ))?;
    r.register(ActionEntry::new::<CopyOntology>(
        "fleet.ontology",
        "Copy an ontology to selected databases…",
        Fleet,
        MapsTo::Relate("db.ontology.set"),
    ))?;
    r.register(ActionEntry::new::<NextOntologyRemoval>(
        "fleet.next_ontology_removal",
        "Next removal in the ontology preview",
        Fleet,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<ToggleOntologyDiff>(
        "fleet.toggle_ontology_diff",
        "Switch between ontology changes and the YAML line diff",
        Fleet,
        MapsTo::AppOnly,
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &Maintenance, window, cx| s.maintain(None, window, cx)))
        .on_action(cx.listener(|s, _: &BackupSelected, window, cx| {
            s.maintain(Some(Choice::Simple(SimpleChoice::Backup)), window, cx)
        }))
        .on_action(cx.listener(|s, _: &CheckpointSelected, window, cx| {
            s.maintain(Some(Choice::Simple(SimpleChoice::Checkpoint)), window, cx)
        }))
        .on_action(cx.listener(|s, _: &CopyOntology, window, cx| {
            s.maintain(Some(Choice::Ontology), window, cx)
        }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Choice {
    Simple(SimpleChoice),
    Ontology,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SimpleChoice {
    Backup,
    Checkpoint,
}

impl Choice {
    fn title(self) -> &'static str {
        match self {
            Self::Simple(SimpleChoice::Backup) => "Back up",
            Self::Simple(SimpleChoice::Checkpoint) => "Checkpoint",
            Self::Ontology => "Copy ontology",
        }
    }
}

pub(super) struct Panel {
    back: gpui::FocusHandle,
    rows: Vec<Row>,
    state: State,
}

enum State {
    Choose(Option<String>),
    Selecting,
    Previewing,
    Review(Review),
    Running(Choice, Vec<Outcome>),
    Finished(Vec<Outcome>),
}

enum Review {
    Simple {
        choice: SimpleChoice,
        entries: Vec<Entry>,
    },
    Ontology(Targets),
}

impl Shell {
    fn maintenance_use(&self) -> InUse {
        InUse {
            open: self
                .workspace()
                .iter()
                .map(|db| db.database().path().to_owned())
                .collect(),
            served: self.serve.fleet_ports().into_keys().collect(),
        }
    }
    fn batch(&mut self) -> Option<&mut Panel> {
        if let Some(Tool::Maintenance(batch)) = &mut self.fleet.tool {
            Some(batch)
        } else {
            None
        }
    }

    pub(super) fn maintain(
        &mut self,
        choice: Option<Choice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fleet.tool.is_none() {
            let rows = self.fleet.selected_contexts();
            if rows.is_empty() {
                self.fleet.notice = Some("Select databases to maintain.".into());
                cx.notify();
                return;
            }
            let back = cx.focus_handle();
            if choice.is_none() {
                window.focus(&back, cx);
            }
            self.fleet.tool = Some(Tool::Maintenance(Box::new(Panel {
                back,
                rows,
                state: State::Choose(None),
            })));
            cx.notify();
        }
        let Some(choice) = choice else { return };
        let Some(panel) = self.batch().filter(|p| matches!(p.state, State::Choose(_))) else {
            return;
        };
        panel.state = State::Selecting;
        if choice == Choice::Simple(SimpleChoice::Checkpoint) {
            self.preview_maintenance(choice, None, window, cx);
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: choice == Choice::Ontology,
            directories: choice == Choice::Simple(SimpleChoice::Backup),
            multiple: false,
            prompt: Some("Preview".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = chosen.await;
            this.update_in(cx, |s, window, cx| {
                if let Ok(Ok(Some(paths))) = answer {
                    s.preview_maintenance(choice, paths.into_iter().next(), window, cx);
                } else if let Some(batch) = s.batch() {
                    let message = match answer {
                        Ok(Err(e)) => Some(e.to_string()),
                        _ => None,
                    };
                    batch.state = State::Choose(message);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn preview_maintenance(
        &mut self,
        choice: Choice,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let busy = self.maintenance_use();
        let settings = self.persist.store.clone();
        let Some(panel) = self.batch() else { return };
        let Some(settings) = settings else {
            panel.state = State::Choose(Some("Settings are unavailable.".into()));
            cx.notify();
            return;
        };
        let rows = panel.rows.clone();
        let source = path.clone();
        panel.state = State::Previewing;
        cx.notify();
        let job = cx.background_spawn(async move {
            let action = match (choice, path) {
                (Choice::Simple(SimpleChoice::Checkpoint), _) => Action::Checkpoint,
                (Choice::Simple(SimpleChoice::Backup), Some(folder)) => Action::Backup(folder),
                (Choice::Ontology, Some(file)) => {
                    Action::Ontology(Box::new(Document::from_file(&file).map_err(|issues| {
                        issues
                            .into_iter()
                            .map(|p| p.message)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })?))
                }
                _ => return Err("Choose a path first.".to_string()),
            };
            let entries = maintenance::preview(&rows, action, &settings, &busy);
            Ok((rows, entries))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            this.update_in(cx, |s, window, cx| {
                let in_fleet = super::showing(s.route());
                if let Some(panel) = s.batch() {
                    panel.state = match result {
                        Ok((rows, entries)) => match choice {
                            Choice::Simple(choice) => {
                                State::Review(Review::Simple { choice, entries })
                            }
                            Choice::Ontology => {
                                let path = source.expect("ontology preview requires a source file");
                                let focus = cx.focus_handle().tab_stop(true);
                                if in_fleet {
                                    window.focus(&focus, cx);
                                }
                                State::Review(Review::Ontology(Targets::new(
                                    path, rows, entries, focus,
                                )))
                            }
                        },
                        Err(reason) => State::Choose(Some(reason)),
                    };
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn confirm_maintenance(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.persist.store.clone() else {
            return;
        };
        let Some(panel) = self.batch() else { return };
        let (choice, entries) = match &mut panel.state {
            State::Review(Review::Simple { choice, entries })
                if entries.iter().any(|entry| entry.skip_reason().is_none()) =>
            {
                (Choice::Simple(*choice), std::mem::take(entries))
            }
            State::Review(Review::Ontology(targets)) if targets.ready() > 0 => {
                let (rows, entries) = targets.take();
                panel.rows = rows;
                (Choice::Ontology, entries)
            }
            _ => return,
        };
        panel.state = State::Running(choice, Vec::new());
        cx.notify();
        cx.spawn(async move |this, cx| {
            for entry in entries {
                // Check open databases and child processes again before
                // every item. If the window is gone, do not start a new one.
                let Ok((busy, job)) = this.update(cx, |s, cx| {
                    (s.maintenance_use(), cx.background_executor().clone())
                }) else {
                    return;
                };
                let store = settings.clone();
                let result = job.spawn(async move { entry.confirm(&store, &busy) }).await;
                if this
                    .update(cx, |s, cx| {
                        if let Some(panel) = s.batch()
                            && let State::Running(choice, results) = &mut panel.state
                        {
                            let changed = *choice == Choice::Ontology
                                && !matches!(result, Outcome::Skipped(_));
                            let key = panel.rows[results.len()].identity();
                            results.push(result);
                            if changed {
                                s.invalidate_fleet_ontology(key, cx);
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            this.update(cx, |s, cx| {
                if let Some(panel) = s.batch()
                    && let State::Running(_, results) = &mut panel.state
                {
                    panel.state = State::Finished(std::mem::take(results));
                    s.fleet.refresh(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Panel {
    pub(super) fn render(&self, _: &Shell, cx: &mut Context<Shell>) -> AnyElement {
        let busy = matches!(
            self.state,
            State::Selecting | State::Previewing | State::Running(..)
        );
        let mut controls = div()
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(
                Button::new("maintenance-back", "Back")
                    .track_focus(&self.back)
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, window, cx| {
                        window.focus(&s.fleet.list_focus, cx);
                        s.fleet.tool = None;
                        cx.notify();
                    })),
            )
            .child(HEADING.text(format!("Fleet actions · {} selected", self.rows.len())));
        let message = match &self.state {
            State::Choose(reason) => {
                for (key, choice) in [
                    ("fleet-backup", Choice::Simple(SimpleChoice::Backup)),
                    ("fleet-checkpoint", Choice::Simple(SimpleChoice::Checkpoint)),
                    ("fleet-ontology", Choice::Ontology),
                ] {
                    controls = controls.child(div().debug_selector(move || key.into()).child(
                        Button::new(key, choice.title()).on_click(cx.listener(
                            move |s, _, window, cx| s.maintain(Some(choice), window, cx),
                        )),
                    ));
                }
                reason
                    .clone()
                    .unwrap_or("Choose an action to see the plan before making changes.".into())
            }
            State::Selecting => "Choose a path…".to_string(),
            State::Previewing => "Checking the selected databases…".to_string(),
            State::Review(review) => {
                let (choice, ready, scope) = match review {
                    Review::Simple { choice, entries } => (
                        Choice::Simple(*choice),
                        entries.iter().filter(|e| e.skip_reason().is_none()).count(),
                        None,
                    ),
                    Review::Ontology(targets) => (
                        Choice::Ontology,
                        targets.ready(),
                        Some(targets.confirmation()),
                    ),
                };
                let confirm = Button::new(
                    "fleet-confirm",
                    format!("Confirm · {} ({ready})", choice.title()),
                )
                .when_some(scope.clone(), Button::aria_label)
                .disabled(ready == 0)
                .on_click(cx.listener(|s, _, _, cx| s.confirm_maintenance(cx)));
                controls = controls.child(
                    div()
                        .id("fleet-confirm-scope")
                        .debug_selector(|| "fleet-confirm".into())
                        .when_some(scope, |d, label| d.tooltip(Tooltip::text(label, None)))
                        .child(confirm),
                );
                match choice {
                    Choice::Simple(SimpleChoice::Backup) => "Check the output paths. Each copy will be verified against the source.",
                    Choice::Simple(SimpleChoice::Checkpoint) => "Each database enters edit mode for one checkpoint. Its writer lease is released before the next.",
                    Choice::Ontology => "Confirm saves the document only to destinations marked Save. Each is checked again. Graph constraints stay unchanged.",
                }.to_owned()
            }
            State::Running(choice, done) => format!(
                "{} · {} of {} complete",
                choice.title(),
                done.len(),
                self.rows.len()
            ),
            State::Finished(done) => format!(
                "Finished · {} completed · {} skipped · {} failed",
                done.iter()
                    .filter(|v| matches!(v, Outcome::Completed(_)))
                    .count(),
                done.iter()
                    .filter(|v| matches!(v, Outcome::Skipped(_)))
                    .count(),
                done.iter()
                    .filter(|v| matches!(v, Outcome::Failed(_)))
                    .count()
            ),
        };
        let list = match &self.state {
            State::Review(Review::Ontology(targets)) => targets.render(cx),
            _ => self.list(cx),
        };
        SMALL
            .apply(div())
            .debug_selector(|| "fleet-maintenance".into())
            .flex()
            .flex_col()
            .gap(px(12.))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(controls)
            .child(message)
            .child(list)
            .into_any_element()
    }

    fn list(&self, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut list = div()
            .id("maintenance-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for (i, row) in self.rows.iter().enumerate() {
            let mut item = div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .p_2()
                .border_b_1()
                .border_color(theme.line)
                .child(row.path.display().to_string());
            match &self.state {
                State::Review(Review::Simple { choice, entries }) => {
                    let entry = &entries[i];
                    if let Some(reason) = entry.skip_reason() {
                        item = item.child(
                            div()
                                .text_color(theme.warn)
                                .child(format!("Skip · {reason}")),
                        );
                    } else if let Some(path) = entry.destination() {
                        item = item.child(format!("Back up to {}", path.display()));
                    } else {
                        item = item.child(Choice::Simple(*choice).title())
                    }
                }
                State::Running(_, results) | State::Finished(results) => {
                    if matches!(results.get(i), Some(Outcome::Completed(_))) {
                        item = item.debug_selector(move || format!("fleet-completed-{i}"));
                    }
                    item = item.child(match results.get(i) {
                        Some(Outcome::Completed(detail)) => format!("Completed · {detail}"),
                        Some(Outcome::Failed(detail)) => format!("Failed · {detail}"),
                        Some(Outcome::Skipped(detail)) => format!("Skipped · {detail}"),
                        None if i == results.len() => "In progress…".into(),
                        None => "Waiting".into(),
                    });
                }
                _ => {}
            }
            list = list.child(item);
        }
        list.into_any_element()
    }
}
