//! Context labels and cached ontology names in Fleet (AF1, AF22).
//! Only confirming the frozen check starts readers for user databases.

use std::time::SystemTime;

use super::{Destination, Fleet, Shell, Tool};
use crate::{
    shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    theme::ActiveTheme,
    typography::{HEADING, SMALL},
    ui::button::{Button, ButtonKind},
};
use gpui::{AnyElement, Context, Focusable, actions, div, prelude::*, px};
use relatitor_core::{
    fleet::{
        Row,
        compare::RANGE,
        context::{OntologyCheck, State, version_label},
        table::GroupBy,
    },
    query::history::when_text,
    session::CancelToken,
    settings::{FleetEdit, StoreIdentity},
};

actions!(
    fleet,
    [
        GroupFilename,
        GroupOntology,
        EditName,
        ResetName,
        CheckNames
    ]
);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Fleet;
    use MapsTo::AppOnly;
    r.register(ActionEntry::new::<GroupFilename>(
        "fleet.group_filename",
        "Group by filename",
        Fleet,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<GroupOntology>(
        "fleet.group_ontology",
        "Group by ontology name",
        Fleet,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<EditName>(
        "fleet.edit_name",
        "Edit the previewed context name",
        Fleet,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<ResetName>(
        "fleet.reset_name",
        "Reset the previewed context name",
        Fleet,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<CheckNames>(
        "fleet.check_names",
        "Check ontology names…",
        Fleet,
        MapsTo::Relate("db.ontology.get"),
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &GroupFilename, _, cx| s.fleet.group(GroupBy::Filename, cx)))
        .on_action(cx.listener(|s, _: &GroupOntology, _, cx| s.fleet.group(GroupBy::Ontology, cx)))
        .on_action(cx.listener(|s, _: &EditName, window, cx| {
            if s.fleet.tool.is_none() && s.fleet.table.preview().is_some() {
                window.focus(&s.fleet.name.read(cx).focus_handle(cx), cx);
            }
        }))
        .on_action(cx.listener(|s, _: &ResetName, _, cx| s.correct_name(true, cx)))
        .on_action(
            cx.listener(|s, _: &CheckNames, _, cx| s.fleet.choose(Destination::CheckNames, cx)),
        )
}

/// Show the identifier and version even on unnamed documents. A stale
/// document is only a dated hint and cannot supply a current group.
pub(super) fn details(row: &Row) -> String {
    let facts = &row.context;
    let mut parts = vec![facts.group_label().to_owned()];
    match &facts.state {
        State::Busy => parts.push("Writer active".into()),
        State::Failed(reason) => parts.push(reason.clone()),
        _ => {}
    }
    let now = SystemTime::now();
    if let Some(at) = facts
        .attempted_at
        .filter(|at| Some(*at) != facts.checked_at)
    {
        parts.push(format!("Tried {}", when_text(at, now)));
    }
    if let Some(at) = facts.checked_at {
        if facts.has_stale_hint() {
            let hint = facts.last.as_ref().map_or("No ontology", |doc| {
                doc.name.as_deref().unwrap_or("Unnamed ontology")
            });
            parts.push(format!("Previously {hint}"));
        }
        if let Some(doc) = &facts.last {
            parts.push(version_label(doc));
            if let Some(id) = &doc.id {
                parts.push(format!("ID {id}"));
            }
        }
        parts.push(format!("Checked {}", when_text(at, now)));
    }
    parts.join(" · ")
}

impl Fleet {
    /// The filtered, path-attributed selection shared by Fleet tools.
    pub(in crate::shell) fn selected_contexts(&self) -> Vec<Row> {
        self.table.targets()
    }

    pub(super) fn group(&mut self, by: GroupBy, cx: &mut Context<Shell>) {
        if self.tool.is_none() {
            self.table.group_by(by);
            self.sync_list(cx);
            self.reveal_cursor();
            cx.notify();
        }
    }

    pub(super) fn choose(&mut self, destination: Destination, cx: &mut Context<Shell>) {
        if self.tool.is_some() {
            return;
        }
        let count = self.table.selected().len();
        self.notice = None;
        if destination == Destination::Compare && !RANGE.contains(&count) {
            self.notice = Some("Choose two to eight databases.".into());
        } else if count == 0 {
            self.notice = Some("Check the databases to include.".into());
        } else {
            let review = match destination {
                Destination::Compare => Review::Compare(self.selected_contexts()),
                Destination::QueryAcross => Review::QueryAcross(self.selected_contexts()),
                Destination::CheckNames if self.checking => return,
                Destination::CheckNames => Review::CheckNames(self.table.ontology_check()),
            };
            self.tool = Some(Tool::Review(review));
        }
        cx.notify();
    }
}

impl Shell {
    pub(super) fn correct_name(&mut self, reset: bool, cx: &mut Context<Self>) {
        let fleet = &mut self.fleet;
        if fleet.tool.is_some() {
            return;
        }
        let Some(row) = fleet.table.preview() else {
            return;
        };
        let key = row.identity();
        let text = if reset {
            ""
        } else {
            fleet.name.read(cx).text()
        };
        fleet.table.correct_context(&key, text);
        fleet.notice = None;
        fleet.name_for = None;
        fleet.sync_list(cx);
        cx.notify();
        self.persist_contexts([(key, FleetEdit::Name)], cx);
    }

    /// Queue in UI order. The writer merges each field separately. Flush
    /// on a worker so a settings lease never blocks interaction.
    pub(super) fn persist_contexts(
        &mut self,
        edits: impl IntoIterator<Item = (StoreIdentity, FleetEdit)>,
        cx: &mut Context<Self>,
    ) {
        let mut queued = false;
        let rows = &self.fleet.table.snapshot().rows;
        for (key, edit) in edits {
            let Ok(i) = rows.binary_search_by(|r| r.path.cmp(&key.path)) else {
                continue;
            };
            let Some(store) = &self.persist.store else {
                self.fleet.notice =
                    Some("Settings unavailable. Fleet changes are temporary.".into());
                cx.notify();
                return;
            };
            store.save_fleet_edit(&key, &rows[i].context, edit);
            queued = true;
        }
        if queued {
            self.flush_fleet_contexts(cx);
        }
    }

    pub(super) fn flush_fleet_contexts(&mut self, cx: &mut Context<Self>) {
        if let Some(store) = self.persist.store.clone() {
            let flush = cx.background_spawn(async move { store.flush() });
            cx.spawn(async move |this, cx| {
                if let Err(e) = flush.await {
                    this.update(cx, |s, cx| {
                        s.fleet.notice = Some(format!("Could not save Fleet preferences. {e}"));
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }
    }

    /// A save, restore or uncertain write supersedes even a pending read.
    /// Invalidate rather than claiming a draft was read back from disk.
    pub(in crate::shell) fn invalidate_fleet_ontology(
        &mut self,
        key: StoreIdentity,
        cx: &mut Context<Self>,
    ) {
        if self
            .fleet
            .table
            .snapshot()
            .rows
            .iter()
            .any(|r| r.path == key.path)
        {
            self.fleet.table.invalidate_ontology(&key);
            self.fleet.sync_list(cx);
            cx.notify();
            self.persist_contexts([(key, FleetEdit::Check)], cx);
        } else {
            self.fleet.invalidated.insert(key);
        }
    }

    fn confirm_targets(&mut self, cx: &mut Context<Self>) {
        let Some(Tool::Review(review)) = &self.fleet.tool else {
            return;
        };
        let targets = self.fleet.selected_contexts();
        let current = targets.len() == review.targets().len()
            && targets
                .iter()
                .zip(review.targets())
                .all(|(r, before)| r.same_store(before));
        let Some(Tool::Review(review)) = self.fleet.tool.take() else {
            return;
        };
        self.fleet.notice = None;
        if !current {
            self.fleet.notice = Some("The selection changed. Review the databases again.".into());
            cx.notify();
            return;
        }
        match review {
            Review::Compare(_) => {
                match super::compare::CompareTab::new(
                    &targets,
                    self.fleet.sources.settings_path.as_deref(),
                    cx,
                ) {
                    Ok(tab) => self.fleet.tool = Some(Tool::Compare(tab)),
                    Err(e) => self.fleet.notice = Some(e),
                }
            }
            Review::QueryAcross(_) => {
                self.fleet.tool = Some(Tool::QueryAcross(Box::new(super::across::QueryTab::new(
                    &self.fleet.table,
                    cx,
                ))));
            }
            Review::CheckNames(check) => {
                self.fleet.checking = true;
                let settings = self.fleet.sources.settings_path.clone();
                let read = cx.background_spawn(async move {
                    check.run(settings.as_deref(), &CancelToken::new())
                });
                cx.spawn(async move |this, cx| {
                    let result = read.await;
                    this.update(cx, |s, cx| {
                        s.fleet.checking = false;
                        match result {
                            Ok(checks) => {
                                let accepted = s.fleet.table.apply_checks(checks);
                                s.persist_contexts(
                                    accepted.into_iter().map(|key| (key, FleetEdit::Check)),
                                    cx,
                                );
                            }
                            Err(e) => {
                                s.fleet.notice =
                                    Some(format!("Could not check ontology names. {e}"))
                            }
                        }
                        s.fleet.sync_list(cx);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
        cx.notify();
    }
}

pub(super) enum Review {
    Compare(Vec<Row>),
    QueryAcross(Vec<Row>),
    CheckNames(OntologyCheck),
}

impl Review {
    pub(super) fn targets(&self) -> &[Row] {
        match self {
            Self::Compare(rows) | Self::QueryAcross(rows) => rows,
            Self::CheckNames(check) => check.targets(),
        }
    }

    pub(super) fn render(&self, _: &Shell, cx: &mut Context<Shell>) -> AnyElement {
        let (title, action, help) = match self {
            Self::Compare(_) => (
                "Compare",
                "Start comparison",
                "Read schemas and counts in separate read-only snapshots.",
            ),
            Self::QueryAcross(_) => (
                "Query across",
                "Open query editor",
                "These databases start checked. Review any changes in the editor before Run.",
            ),
            Self::CheckNames(_) => (
                "Check ontology names",
                "Start check",
                "Read db.ontology.get in separate read-only snapshots. Fleet caches names, IDs, versions and check times.",
            ),
        };
        let rows = self.targets();
        div()
            .debug_selector(|| "fleet-review".into())
            .flex()
            .flex_col()
            .gap(px(12.))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(div().debug_selector(|| "fleet-review-back".into()).child(
                        Button::new("fleet-review-back", "Back").on_click(cx.listener(
                            |s, _, _, cx| {
                                s.fleet.tool = None;
                                cx.notify();
                            },
                        )),
                    ))
                    .child(HEADING.text(format!("{title} · {} selected", rows.len())))
                    .child(div().flex_1())
                    .child(
                        div().debug_selector(|| "fleet-review-start".into()).child(
                            Button::new("fleet-review-start", action)
                                .kind(ButtonKind::Primary)
                                .on_click(cx.listener(|s, _, _, cx| s.confirm_targets(cx))),
                        ),
                    ),
            )
            .child(help)
            .child(target_list(rows, cx))
            .into_any_element()
    }
}

pub(in crate::shell) fn target_list(rows: &[Row], cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    div()
        .id("fleet-target-list")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .children(rows.iter().enumerate().map(|(i, row)| {
            div()
                .id(("fleet-target", i))
                .debug_selector(move || format!("fleet-target-{i}"))
                .border_b_1()
                .border_color(theme.line)
                .p_2()
                .overflow_x_scroll()
                .child(format!("{} · {}", row.context_name(), row.status_name()))
                .child(
                    SMALL
                        .apply(div())
                        .whitespace_nowrap()
                        .text_color(theme.muted)
                        .child(row.path.display().to_string()),
                )
        }))
        .into_any_element()
}
