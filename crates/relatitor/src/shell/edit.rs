//! The database header's Edit control and per-store writer leases (#66).
//! The session itself holds the lease. A timer only offers to release it.

pub(super) mod bulk;
pub(super) mod canvas;
pub(super) mod convert;
mod impact;
pub(super) mod review;
pub(super) mod validation;

use std::collections::HashMap;
use std::time::Duration;

use gpui::{AppContext as _, Context, InteractiveElement, Task, actions, div, prelude::*, px};
use relatitor_core::edit::Stage;
use relatitor_core::session::{SessionError, Store};
use relatitor_core::shell::{DatabaseId, Mode, OpenDatabase, OpenState, Scope};

use super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use super::{Shell, StatusMessage};
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::popover::{Popover, popover_panel};

actions!(database, [ToggleEdit, NextEditProblem, PreviousEditProblem]);

pub(super) fn on_actions<E: InteractiveElement>(
    this: E,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> E {
    let this = this
        .on_action(cx.listener(|shell, _: &NextEditProblem, _, cx| shell.move_edit_problem(1, cx)))
        .on_action(
            cx.listener(|shell, _: &PreviousEditProblem, _, cx| shell.move_edit_problem(-1, cx)),
        )
        .on_action(
            cx.listener(|shell, _: &convert::ConvertDates, _, cx| shell.convert_time_dates(cx)),
        )
        .on_action(cx.listener(|shell, _: &ToggleEdit, _, cx| shell.toggle_edit(cx)))
        .on_action(cx.listener(|shell, _: &bulk::BulkSelection, _, cx| shell.open_bulk(false, cx)))
        .on_action(cx.listener(|shell, _: &bulk::BulkFilter, _, cx| shell.open_bulk(true, cx)));
    let this = review::on_actions(this, cx);
    let this = review::committed::on_actions(this, shell, cx);
    review::recovery::on_actions(this, shell, cx)
        .on_action(cx.listener(|s, _: &canvas::CreateGraphNode, w, cx| {
            s.canvas_action(canvas::Command::Create, w, cx)
        }))
        .on_action(cx.listener(|s, _: &canvas::DrawRelationship, w, cx| {
            s.canvas_action(canvas::Command::Draw, w, cx)
        }))
        .on_action(cx.listener(|s, _: &canvas::ConnectNodes, w, cx| {
            s.canvas_action(canvas::Command::Connect, w, cx)
        }))
        .on_action(cx.listener(|s, _: &canvas::EditGraphElement, w, cx| {
            s.canvas_action(canvas::Command::Edit, w, cx)
        }))
        .on_action(cx.listener(|s, _: &canvas::DeleteGraphElements, w, cx| {
            s.canvas_action(canvas::Command::Delete, w, cx)
        }))
}

pub fn register_problem_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<NextEditProblem>(
        "database.next_edit_problem",
        "Show the next staged edit problem",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<PreviousEditProblem>(
        "database.previous_edit_problem",
        "Show the previous staged edit problem",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))
}

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<ToggleEdit>(
        "database.toggle_edit",
        "Enter or leave edit mode",
        ActionScope::Database,
        MapsTo::Relate("OpenMode::Writable"),
    ))
}

pub(super) const IDLE: Duration = Duration::from_mins(15);

#[derive(Default)]
pub(super) struct EditModes(HashMap<DatabaseId, Lease>);

#[derive(Default)]
struct Lease {
    /// None while the user is deciding whether to keep editing.
    timer: Option<Task<()>>,
    /// The staged changes belong to this lease, never to the visible tab.
    stage: Stage,
    canvas: canvas::Canvas,
    review: review::State,
    check: Option<validation::Check>,
    bulk: Option<bulk::Panel>,
    conversion: Option<convert::Panel>,
}

pub(super) fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.route.scope() != Scope::Database || shell.vault_help != shell.workspace().active_id() {
        shell.vault_help = None;
    }
    let Some(db) = shell.route.workspace().active() else {
        return;
    };
    if shell.edits.stage(db.id()).is_none() {
        return;
    }
    let options = shell.ask_guardrails(db.id()).run_options();
    if let Some(lease) = shell.edits.0.get_mut(&db.id()) {
        bulk::prepare(lease, db, options, cx);
        review::prepare(lease, db, options, cx);
    }
}

impl EditModes {
    pub(super) fn stage(&self, id: DatabaseId) -> Option<&Stage> {
        self.0.get(&id).map(|lease| &lease.stage)
    }

    // Inspector editing (#68) and canvas proposals (#70) use this.
    pub(super) fn stage_mut(&mut self, id: DatabaseId) -> Option<&mut Stage> {
        self.0
            .get_mut(&id)
            .filter(|lease| !lease.review.busy())
            .map(|lease| &mut lease.stage)
    }

    pub(super) fn drop_for(&mut self, id: DatabaseId) {
        self.0.remove(&id);
    }
}

impl Shell {
    pub(super) fn edit_warning(
        &mut self,
        id: DatabaseId,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.session_message(id, StatusMessage::warning(message), cx);
    }

    /// Called by Leave, Release and Close. An idle invitation never bypasses
    /// the same check as leaving from the header.
    pub(super) fn can_leave_edit(&mut self, id: DatabaseId, cx: &mut Context<Self>) -> bool {
        if self.edits.busy(id) {
            self.edit_warning(id, "Wait for the current edit to finish.", cx);
            return false;
        }
        if self.edits.stage(id).is_some_and(|stage| !stage.is_empty()) {
            self.activate_database(id, cx);
            self.edit_warning(
                id,
                "Commit or discard the staged changes before leaving edit mode.",
                cx,
            );
            return false;
        }
        true
    }

    pub(super) fn toggle_edit(&mut self, cx: &mut Context<Self>) {
        self.switch_edit(None, cx);
    }

    pub(super) fn switch_edit(
        &mut self,
        proposal: Option<review::Proposal>,
        cx: &mut Context<Self>,
    ) {
        let Some(db) = self.route.workspace().active() else {
            return;
        };
        if self.route.scope() != Scope::Database || db.state() != &OpenState::Open {
            return;
        }
        let id = db.id();
        if let Some(reason) = self.composed.write_restriction(id) {
            self.edit_warning(id, reason, cx);
            return;
        }
        if db.mode() == Mode::Remote {
            self.edit_warning(
                id,
                "Editing requires a local writer lease. This remote connection is read-only.",
                cx,
            );
            return;
        }
        // The palette and write proposals share the header's restriction.
        // Keep this reader in place without starting a writer handoff.
        if unbootstrapped_vault(db) {
            self.vault_help = Some(id);
            self.edit_warning(id, Store::VAULT_READ_ONLY, cx);
            return;
        }
        let entering = db.mode().is_read_only();
        if proposal.is_some() && !entering {
            return;
        }
        if self.serve.served_read_write(id) {
            self.edit_warning(id, "Stop read-write serving in Operate before editing.", cx);
            return;
        }
        if self.query.get(id).is_some_and(|tab| tab.is_busy(cx)) {
            self.edit_warning(
                id,
                "Wait for Query to finish before changing edit mode.",
                cx,
            );
            return;
        }
        if !entering && !self.can_leave_edit(id, cx) {
            return;
        }
        let Some(op) = self.begin_notice(id, cx) else {
            return;
        };
        let Some(old) = self.route.workspace_mut().begin_session_change(id) else {
            return;
        };
        self.edits.drop_for(id);
        self.clear_reader_correction(id);
        cx.notify();
        let change = cx.background_spawn(async move {
            if entering {
                match old.enter_edit() {
                    Ok(session) => (Ok(session), None),
                    Err(refusal) => (refusal.reader, Some(refusal.reason)),
                }
            } else {
                (old.leave_edit(), None)
            }
        });
        cx.spawn(async move |this, cx| {
            let (result, refused) = change.await;
            let mut result = Some(result);
            let unwanted = this.update(cx, |shell, cx| {
                let workspace = shell.route.workspace_mut();
                let unwanted = workspace.finish_open(id, result.take().expect("taken once"));
                if let Some(db) = workspace.get(id).filter(|db| db.state() == &OpenState::Open) {
                    if db.mode() == Mode::Editing {
                        shell.edits.0.insert(id, Lease::default());
                        shell.keep_editing(id, cx);
                        if let Some(proposal) = proposal {
                            shell.resolve_write(id, proposal, cx);
                        }
                    }
                    if let Some(reason) = refused {
                        let message = match reason {
                            SessionError::Locked { .. } =>
                                "Another process holds the writer lease. The database remains read-only.".to_owned(),
                            other => format!("Cannot edit this database. It remains read-only. {other}"),
                        };
                        shell.set_notice(op, Some(StatusMessage::warning(message)), cx);
                    } else {
                        shell.set_notice(op, None, cx);
                    }
                }
                cx.notify();
                unwanted
            }).ok().flatten().or_else(|| result.take().and_then(Result::ok));
            // The window or database closed while the engine was opening.
            if let Some(session) = unwanted {
                cx.background_spawn(async move { drop(session) }).detach();
            }
        }).detach();
    }

    /// Activity in one database never postpones the offer in another.
    pub(super) fn edit_activity(&mut self, cx: &mut Context<Self>) {
        if self.route.scope() == Scope::Database
            && let Some(id) = self.route.workspace().active_id()
            && self
                .edits
                .0
                .get(&id)
                .is_some_and(|lease| lease.timer.is_some())
        {
            self.keep_editing(id, cx);
        }
    }

    fn keep_editing(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(lease) = self.edits.0.get_mut(&id) else {
            return;
        };
        let timer = cx.background_executor().timer(IDLE);
        let task = cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |shell, cx| {
                if let Some(lease) = shell.edits.0.get_mut(&id) {
                    lease.timer = None;
                    cx.notify();
                }
            })
            .ok();
        });
        if lease.timer.replace(task).is_none() {
            cx.notify();
        }
    }

    /// The window can outlive the quit callback. Release now, including a
    /// lease held by a database in a background tab.
    pub(super) fn release_editors(&mut self) {
        for id in self.edits.0.drain().map(|(id, _)| id) {
            drop(self.route.workspace_mut().begin_close(id));
        }
    }
}

fn unbootstrapped_vault(db: &OpenDatabase) -> bool {
    db.session()
        .is_some_and(|session| session.store().unbootstrapped_vault())
}

fn vault_help(id: DatabaseId, open: bool, cx: &mut Context<Shell>) -> gpui::Div {
    let weak = cx.weak_entity();
    let trigger =
        Button::new("vault-why", "Why read-only?").on_click(cx.listener(move |shell, _, _, cx| {
            shell.vault_help = (!open).then_some(id);
            cx.notify();
        }));
    let mut help = Popover::new("vault-help", open)
        .trigger(trigger)
        .on_dismiss(move |_, cx| {
            weak.update(cx, |shell, cx| {
                shell.vault_help = None;
                cx.notify();
            })
            .ok();
        });
    if open {
        let reason = format!(
            "{} To edit a copy, choose .rl file and Parquet, back up outside the notes folder, then open the new file.",
            Store::VAULT_READ_ONLY
        );
        help = help.content(
            popover_panel(cx.theme())
                .w(px(340.))
                .debug_selector(|| "vault-explanation".into())
                .child(
                    div()
                        .id("vault-reason")
                        .role(gpui::Role::Status)
                        .aria_label(reason.clone())
                        .child(reason),
                )
                .child(
                    Button::new("vault-backup", "Back up and convert…").on_click(cx.listener(
                        |shell, _, window, cx| {
                            shell.vault_help = None;
                            shell.show_back_up(window, cx);
                        },
                    )),
                ),
        );
    }
    div()
        .flex_none()
        .debug_selector(|| "vault-why".into())
        .child(help)
}

pub(super) fn control(shell: &Shell, cx: &mut Context<Shell>) -> Option<gpui::Div> {
    let db = shell.route.workspace().active()?;
    if shell.composed.write_restriction(db.id()).is_some() {
        return None;
    }
    if db.mode() == Mode::Remote {
        let id = db.id();
        return Some(
            div().debug_selector(|| "remote-disconnect".into()).child(
                Button::new("remote-disconnect", "Disconnect")
                    .on_click(cx.listener(move |s, _, _, cx| s.close_database(id, cx))),
            ),
        );
    }
    if unbootstrapped_vault(db) {
        return Some(vault_help(db.id(), shell.vault_help == Some(db.id()), cx));
    }
    let editing = db.mode() == Mode::Editing;
    let label = if editing { "Leave edit mode" } else { "Edit" };
    Some(
        div().debug_selector(|| "edit-toggle".into()).child(
            Button::new("edit-toggle", label)
                .disabled(db.state() != &OpenState::Open)
                .on_click(cx.listener(|shell, _, _, cx| shell.toggle_edit(cx))),
        ),
    )
}

pub(super) fn idle_offer(shell: &Shell, cx: &mut Context<Shell>) -> Option<gpui::Div> {
    let id = shell.route.workspace().active_id()?;
    if shell.edits.0.get(&id)?.timer.is_some() {
        return None;
    }
    let theme = cx.theme().clone();
    Some(
        SMALL
            .apply(div())
            .debug_selector(|| "edit-idle".into())
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .px(px(16.))
            .py(px(6.))
            .bg(theme.ground)
            .border_b_1()
            .border_color(theme.line)
            .child("Idle for 15 minutes. Release the writer lease?")
            .child(div().debug_selector(|| "edit-release".into()).child(
                Button::new("edit-release", "Release").on_click(cx.listener(
                    |shell, _, window, cx| {
                        window.focus(&shell.focus_handle, cx);
                        shell.toggle_edit(cx);
                    },
                )),
            ))
            .child(div().debug_selector(|| "edit-keep".into()).child(
                Button::new("edit-keep", "Keep editing").on_click(cx.listener(
                    move |shell, _, window, cx| {
                        window.focus(&shell.focus_handle, cx);
                        shell.keep_editing(id, cx);
                    },
                )),
            )),
    )
}
