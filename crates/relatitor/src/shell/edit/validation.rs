//! Background checks belong to the writer lease and the exact stage revision.
use super::{EditModes, Shell};
use crate::{theme::ActiveTheme, typography::SMALL, ui::button::Button};
use gpui::{AppContext as _, Context, Div, FocusHandle, div, prelude::*, px};
use relatitor_core::{
    edit::{Problem, Validation},
    session::{CancelToken, SessionError},
    shell::DatabaseId,
};

pub(super) struct Check {
    revision: u64,
    cancel: CancelToken,
    outcome: Option<Result<Validation, SessionError>>,
    approved: bool,
    selected: usize,
    navigation: [FocusHandle; 3],
}

impl Drop for Check {
    fn drop(&mut self) {
        if self.outcome.is_none() {
            self.cancel.cancel();
        }
    }
}

impl EditModes {
    fn check(&self, id: DatabaseId) -> Option<&Check> {
        let lease = self.0.get(&id)?;
        lease
            .check
            .as_ref()
            .filter(|c| c.revision == lease.stage.revision())
    }

    pub(in crate::shell) fn validation(&self, id: DatabaseId) -> Option<&Validation> {
        self.check(id)?.outcome.as_ref()?.as_ref().ok()
    }

    pub(super) fn selected_problem(&self, id: DatabaseId) -> Option<&Problem> {
        self.validation(id)?
            .problems()
            .get(self.check(id)?.selected)
    }

    pub(super) fn approved(&self, id: DatabaseId) -> bool {
        self.check(id).is_some_and(|check| check.approved)
    }

    // The review dialog takes this snapshot at Commit (#72).
    pub(in crate::shell) fn approval(&self, id: DatabaseId) -> Option<Validation> {
        self.check(id)?
            .approved
            .then(|| self.validation(id).cloned())
            .flatten()
    }
}

pub(in crate::shell) fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(db) = shell.route.workspace().active() else {
        return;
    };
    let id = db.id();
    let Some(stage) = shell.edits.stage(id) else {
        return;
    };
    if stage.is_empty() {
        if let Some(lease) = shell.edits.0.get_mut(&id) {
            lease.check = None;
        }
        return;
    }
    if shell.edits.check(id).is_some() {
        return;
    }
    let Some(session) = db.session() else { return };
    let revision = stage.revision();
    let pending = stage.validate(session, shell.ask_guardrails(id).run_options());
    let cancel = pending.cancel_token();
    let Some(lease) = shell.edits.0.get_mut(&id) else {
        return;
    };
    lease.check = Some(Check {
        revision,
        cancel: cancel.clone(),
        outcome: None,
        approved: false,
        selected: 0,
        // Keep the buttons' identities while a replacement report is pending.
        navigation: lease
            .check
            .as_ref()
            .map(|c| c.navigation.clone())
            .unwrap_or_else(|| std::array::from_fn(|_| cx.focus_handle())),
    });
    let job = cx.background_spawn(async move { pending.wait() });
    cx.spawn(async move |this, cx| {
        let result = job.await;
        this.update(cx, |s, cx| {
            if !cancel.is_cancelled()
                && let Some(lease) = s.edits.0.get_mut(&id)
                && lease.stage.revision() == revision
                && let Some(check) = lease.check.as_mut()
                && check.revision == revision
            {
                check.outcome = Some(result);
                s.edits.reveal_problem(id, false);
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
}

// A nonempty report always starts at zero and keeps the selection in range.
// Convert a backward step to its forward equivalent before wrapping.
fn problem_index(current: usize, offset: isize, count: usize) -> usize {
    let distance = offset.unsigned_abs() % count;
    let step = if offset < 0 {
        count - distance
    } else {
        distance
    };
    let remaining = count - current;
    if step >= remaining {
        step - remaining
    } else {
        current + step
    }
}

impl Shell {
    fn toggle_approval(&mut self, id: DatabaseId, revision: u64, cx: &mut Context<Self>) {
        if !self.edits.busy(id)
            && self.route.workspace().active_id() == Some(id)
            && let Some(lease) = self.edits.0.get_mut(&id)
            && lease.stage.revision() == revision
            && let Some(current) = lease.check.as_mut()
            && current.revision == revision
            && matches!(&current.outcome,Some(Ok(v)) if !v.blocked() && !v.problems().is_empty())
        {
            current.approved = !current.approved;
            cx.notify();
        }
    }

    pub(in crate::shell) fn move_edit_problem(&mut self, offset: isize, cx: &mut Context<Self>) {
        let Some(id) = self.route.workspace().active_id() else {
            return;
        };
        let Some(count) = self.edits.validation(id).map(|v| v.problems().len()) else {
            return;
        };
        if count > 0
            && !self.edits.busy(id)
            && let Some(check) = self.edits.0.get_mut(&id).and_then(|l| l.check.as_mut())
        {
            check.selected = problem_index(check.selected, offset, count);
            self.edits.reveal_problem(id, true);
            cx.notify();
        }
    }
}

pub(in crate::shell) fn bar(shell: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let id = shell.route.workspace().active_id()?;
    let check = shell.edits.check(id)?;
    let revision = check.revision;
    let theme = cx.theme().clone();
    let bar = SMALL
        .apply(div())
        .debug_selector(|| "edit-checks".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(6.))
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line);
    let result = match &check.outcome {
        None => bar.child("Checking staged changes…"),
        Some(Err(error)) => bar
            .child(div().flex_1().child(format!("Checks failed · {error}")))
            .child(
                Button::new("edit-check-retry", "Retry").on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(lease) = s.edits.0.get_mut(&id)
                            && lease.stage.revision() == revision
                        {
                            lease.check = None;
                            cx.notify();
                        }
                    },
                )),
            ),
        Some(Ok(report)) if report.problems().is_empty() => {
            bar.child("Staged changes passed checks")
        }
        Some(Ok(report)) => {
            let count = report.problems().len();
            let problem = &report.problems()[check.selected];
            let state = if problem.blocking {
                "Blocked"
            } else if check.approved {
                "Override recorded"
            } else {
                "Warning"
            };
            let description = format!(
                "{state} · {} of {count} · {}",
                check.selected + 1,
                problem.description()
            );
            let change = shell.edits.stage(id)?.at(problem.index)?;
            let target = change.review_target(report.property_diff(problem.index).as_ref());
            let announcement = format!("{description} · {target} · {}", problem.review_marker());
            let [show, previous, next] = &check.navigation;
            let navigate =
                |selector: &'static str, label: &'static str, offset, focus: &FocusHandle| {
                    div().debug_selector(move || selector.into()).child(
                        Button::new(selector, label)
                            .track_focus(focus)
                            .disabled(shell.edits.busy(id))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.route.workspace().active_id() == Some(id)
                                    && s.edits.check(id).is_some_and(|c| c.revision == revision)
                                {
                                    s.move_edit_problem(offset, cx);
                                }
                            })),
                    )
                };
            let mut row = bar
                .child(
                    div()
                        .id("edit-problem")
                        .debug_selector(|| "edit-problem".into())
                        .role(gpui::Role::Status)
                        .aria_label("Staged edit issue")
                        .aria_value(announcement)
                        .a11y_synthetic_children(|tree| {
                            tree.parent_node().set_live(accesskit::Live::Polite)
                        })
                        .flex_1()
                        .min_w_0()
                        .child(description),
                )
                .child(navigate("edit-show-field", "Show in Review", 0, show));
            if count > 1 {
                row = row
                    .child(navigate(
                        "edit-previous-problem",
                        "Previous issue",
                        -1,
                        previous,
                    ))
                    .child(navigate("edit-next-problem", "Next issue", 1, next));
            }
            if !report.blocked() {
                let label = if check.approved {
                    "Undo override"
                } else {
                    "Override ontology warnings"
                };
                let button = Button::new("edit-override", label)
                    .disabled(shell.edits.busy(id))
                    .on_click(cx.listener(move |s, _, _, cx| s.toggle_approval(id, revision, cx)));
                row = row.child(
                    div()
                        .debug_selector(|| "edit-override".into())
                        .child(button),
                );
            }
            row
        }
    };
    Some(result)
}
