//! A measured list keeps both long parameter blocks and large groups readable.
use super::{Backup, DatabaseId, GroupId, Op, RecoveryPlan, Shell, Summary};
use crate::{
    theme::ActiveTheme,
    typography::{MONO, SMALL},
    ui::{
        button::{Button, ButtonKind},
        switch::Switch,
        virtual_list::{self, VirtualList, VirtualListState},
    },
};
use gpui::{App, Bounds, Context, Div, Window, canvas, div, fill, point, prelude::*, px, size};

pub(super) fn row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

pub(in crate::shell) fn panel(shell: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let id = shell.route.workspace().active_id()?;
    if let Some(receipt) = shell.commit_receipt(id) {
        return Some(receipt.render(id, shell, cx));
    }
    let lease = shell.edits.0.get(&id)?;
    let review = &lease.review;
    let stage = &lease.stage;
    let summary = review.summary.as_ref()?;
    if !review.open && stage.is_empty() && !stage.can_redo() {
        return review.receipt.as_ref().map(|r| r.render(id, cx));
    }
    let revision = summary.revision;
    let theme = cx.theme().clone();
    let button = |name: &'static str, label: &'static str, op: Op, disabled: bool| {
        let mut button = Button::new(name, label).disabled(disabled || review.busy);
        if matches!(op, Op::Open) {
            button = button.track_focus(&summary.open_focus);
        }
        if matches!(op, Op::Undo) {
            button = button.track_focus(&summary.undo_focus);
        }
        if matches!(op, Op::ReviewBackup | Op::CreateBackup) {
            button = button.track_focus(&summary.backup_focus);
        }
        if matches!(op, Op::Commit) {
            button = button.kind(ButtonKind::Primary);
        }
        div()
            .debug_selector(move || name.into())
            .child(button.on_click(
                cx.listener(move |s, _, window, cx| s.review_action(id, revision, op, window, cx)),
            ))
    };
    let counts = summary.counts;
    let mut head = row().child(format!(
        "{} staged · {} creates · {} updates · {} deletes",
        counts.total(),
        counts.creates,
        counts.updates,
        counts.deletes
    ));
    if review.open {
        head = head.child(button("review-close", "Hide", Op::Close, false));
        if !stage.is_empty() {
            let label = if summary.large {
                "Restore size"
            } else {
                "Expand review"
            };
            head = head.child(button("review-resize", label, Op::Resize, false));
        }
    } else {
        head = head.child(button("review-open", "Review…", Op::Open, false));
    }
    head = head
        .child(button("review-undo", "Undo", Op::Undo, !stage.can_undo()))
        .child(button("review-redo", "Redo", Op::Redo, !stage.can_redo()));
    let mut body = SMALL
        .apply(div())
        .debug_selector(|| "review-panel".into())
        .flex()
        .flex_col()
        .gap_1()
        .px_3()
        .py_1()
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
        .child(head);
    if !review.open {
        return Some(body);
    }
    body = body.key_context("StagedReview");
    if let Some(impact) = &summary.impact {
        body = body.child(impact.row(true, cx));
    }
    let clarification = review
        .clarification
        .as_ref()
        .filter(|(group, _)| stage.indivisible_group(0) == Some(*group));
    if review.busy {
        body = body.child(if stage.is_empty() {
            if review.ask {
                "Resolving Ask targets…"
            } else {
                "Checking the current task, vocabulary and linked notes…"
            }
        } else {
            "Committing reviewed changes…"
        });
    } else if let Some((group, evidence)) = clarification {
        let dependency =
            "The link in change 2 needs the note created in change 1. Commit or discard both.";
        body = body.child(
            row()
                .debug_selector(|| "review-clarification".into())
                .child(
                    div()
                        .id("clarification-dependency")
                        .role(gpui::Role::Status)
                        .aria_label(format!("{} · {dependency}", evidence.heading))
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(evidence.heading.clone()))
                        .child(div().text_color(theme.muted).child(dependency)),
                )
                .child(button(
                    "review-remove-clarification",
                    "Remove note and link",
                    Op::RemoveGroup(*group),
                    false,
                )),
        );
    } else if review.ask && !stage.is_empty() {
        body = body.child(
            "From Ask · Review the resolved targets and statements below before committing.",
        );
    }
    if let Some(failure) = &review.error {
        body = body.child(
            div()
                .debug_selector(|| "review-error".into())
                .text_color(theme.danger)
                .child(format!("Nothing committed · {failure}")),
        );
    }
    if stage.is_empty() {
        return Some(body);
    }
    body = body
        .child(
            row()
                .child(
                    div()
                        .debug_selector(|| "review-position".into())
                        .child(stage.review_position(summary.cursor).unwrap()),
                )
                .child(
                    div()
                        .text_color(theme.muted)
                        .child("↑ ↓ move · Page Up / Down scroll · Enter toggles Cypher"),
                ),
        )
        .child(changes(
            id,
            summary,
            clarification.map(|(group, _)| *group),
            cx,
        ));
    if review.discarding {
        return Some(
            body.child(
                row()
                    .child("Discard all changes and their undo history?")
                    .child(button("review-keep", "Keep editing", Op::Keep, false))
                    .child(button(
                        "review-discard-confirm",
                        "Discard all",
                        Op::ConfirmDiscard,
                        false,
                    )),
            ),
        );
    }
    if counts.deletes > 0 {
        let explanation = "A checkpoint saves committed data in this database. A backup makes a separate copy you can reopen.";
        let mut options = row().child(div().w_full().whitespace_normal().child(explanation));
        if !shell
            .workspace()
            .get(id)?
            .session()
            .is_some_and(RecoveryPlan::supported)
        {
            let reason = "Edit locks this .rl file. Copy as script keeps the changes staged. Save the script before discarding, then leave Edit, use Operate → Back up and convert and recheck IDs before restaging.";
            options = options.child(
                div()
                    .id("backup-locked")
                    .debug_selector(|| "backup-locked".into())
                    .role(gpui::Role::Status)
                    .aria_label(reason)
                    .w_full()
                    .whitespace_normal()
                    .text_color(theme.warn)
                    .child(reason),
            );
        } else {
            let mut status = None;
            match &review.backup {
                Backup::Optional | Backup::Failed(_) => {
                    options = options.child(button(
                        "backup-review",
                        "Review backup…",
                        Op::ReviewBackup,
                        false,
                    ));
                    if let Backup::Failed(reason) = &review.backup {
                        status = Some(("backup-failed", reason.clone(), theme.danger));
                    }
                }
                Backup::Review(plan) => {
                    options = options.child(button(
                        "backup-create",
                        "Create verified backup",
                        Op::CreateBackup,
                        false,
                    ));
                    status = Some((
                        "backup-path",
                        format!("New file · {}", plan.destination().display()),
                        theme.text,
                    ));
                }
                Backup::Running { path, .. } => {
                    options = options.child(button(
                        "backup-cancel",
                        "Cancel request",
                        Op::CancelBackup,
                        false,
                    ));
                    status = Some((
                        "backup-running",
                        format!(
                            "Copying and checking counts · {} · Cancellation cannot stop the copy.",
                            path.display()
                        ),
                        theme.text,
                    ));
                }
                Backup::Verified(copy) => {
                    status = Some((
                        "backup-verified",
                        format!(
                            "Counts verified · {} · {}",
                            copy.counts(),
                            copy.path().display()
                        ),
                        theme.ok,
                    ));
                }
            }
            if matches!(review.backup, Backup::Review(_) | Backup::Failed(_)) {
                options = options.child(button(
                    "backup-skip",
                    "Continue without backup",
                    Op::SkipBackup,
                    false,
                ));
            }
            if let Some((name, text, color)) = status {
                options = options.child(
                    div()
                        .id("recovery-status")
                        .debug_selector(move || name.into())
                        .role(gpui::Role::Status)
                        .aria_label(text.clone())
                        .max_h(px(60.))
                        .overflow_y_scroll()
                        .w_full()
                        .whitespace_normal()
                        .text_color(color)
                        .child(text),
                );
            }
        }
        body = body.child(options);
    }
    let controls = row()
        .child(
            div().debug_selector(|| "review-checkpoint".into()).child(
                Switch::new("review-checkpoint", summary.checkpoint)
                    .label("Checkpoint before committing")
                    .disabled(review.busy)
                    .on_change(cx.listener(move |s, on: &bool, window, cx| {
                        s.review_action(id, revision, Op::Checkpoint(*on), window, cx)
                    })),
            ),
        )
        .child(button("review-copy", "Copy as script", Op::Copy, false))
        .child(button("review-discard", "Discard…", Op::Discard, false))
        .child(button(
            "review-commit",
            "Commit",
            Op::Commit,
            !shell.edits.can_commit(id),
        ));
    Some(body.child(controls))
}

// Keep focus on the list while a row enters or leaves the virtual viewport.
fn navigate<A: gpui::Action>(
    id: DatabaseId,
    revision: u64,
    op: Op,
    cx: &Context<Shell>,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    cx.listener(move |s, _, window, cx| {
        s.review_action(id, revision, op, window, cx);
        cx.stop_propagation();
    })
}

fn changes(id: DatabaseId, summary: &Summary, pinned: Option<GroupId>, cx: &Context<Shell>) -> Div {
    let owner = cx.entity().downgrade();
    let revision = summary.revision;
    let cursor = summary.cursor;
    let rows = VirtualListState::from_measured(&summary.rows);
    let expanded = summary.expanded;
    let expanded_values = summary.expanded_values;
    let list = VirtualList::new("review-changes", &rows, move |index, _, cx| {
        let Some(shell) = owner.upgrade() else {
            return div().into_any_element();
        };
        let Some(lease) = shell.read(cx).edits.0.get(&id) else {
            return div().into_any_element();
        };
        if lease.stage.revision() != revision {
            return div().into_any_element();
        }
        let Some(change) = lease.stage.at(index) else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let control = |op: Op, label: &'static str, selector: &'static str| {
            let owner = owner.clone();
            div()
                .debug_selector(move || format!("{selector}-{index}"))
                .child(
                    Button::new((selector, index), label)
                        .aria_label(format!(
                            "{label} · Change {} · {}",
                            index + 1,
                            change.description()
                        ))
                        .disabled(lease.review.busy)
                        .on_click(move |_, window, cx| {
                            owner
                                .update(cx, |s, cx| s.review_action(id, revision, op, window, cx))
                                .ok();
                        }),
                )
        };
        let expanded = expanded == Some(index);
        let mut item = div()
            .when(index == cursor, |d| {
                d.bg(theme.raised)
                    .debug_selector(move || format!("review-current-{index}"))
            })
            .flex()
            .flex_col()
            .gap_1()
            .py(px(4.))
            .px_2()
            .border_b_1()
            .border_color(theme.line);
        if let Some((group, count)) = lease.stage.group_heading(index)
            && Some(group) != pinned
        {
            item = item.child(
                row()
                    .child(format!("Group · {count} changes"))
                    .child(control(
                        Op::RemoveGroup(group),
                        "Remove group",
                        "review-group",
                    )),
            );
        }
        let label = if expanded { "Collapse" } else { "Show Cypher" };
        let diff = shell
            .read(cx)
            .edits
            .validation(id)
            .and_then(|report| report.property_diff(index));
        let heading = format!("{}. {}", index + 1, change.review_target(diff.as_ref()));
        let mut description = row()
            .child(control(Op::Details(index), label, "review-details"))
            .child(
                div()
                    .debug_selector(move || format!("review-description-{index}"))
                    .child(heading),
            );
        if let Some(problem) = shell.read(cx).edits.selected_problem(id)
            && problem.index == index
        {
            let selector = if problem.missing_property().is_some() {
                "review-missing"
            } else {
                "review-problem"
            };
            description = description.child(
                div()
                    .text_color(if problem.blocking {
                        theme.danger
                    } else {
                        theme.warn
                    })
                    .debug_selector(move || format!("{selector}-{index}"))
                    .child(problem.review_marker()),
            );
        }
        if let Some(error) = lease
            .review
            .error
            .as_ref()
            .filter(|e| e.index == Some(index))
        {
            description = description.child(
                div()
                    .text_color(theme.danger)
                    .debug_selector(move || format!("review-failed-{index}"))
                    .child(format!("Failed · {}", error.error)),
            );
        }
        let values = if let Some(diff) = diff {
            let show = expanded_values == Some(index);
            let (mut text, long) = diff.review_text(show);
            if diff.last != index && !diff.deleted {
                text.push_str(&format!(" · final write in change {}", diff.last + 1));
            }
            if long {
                let label = if show { "Fold values" } else { "Show values" };
                description = description.child(control(Op::Values(index), label, "review-values"));
            }
            Some(
                MONO.apply(div())
                    .debug_selector(move || format!("review-diff-{index}"))
                    .w_full()
                    .whitespace_normal()
                    .child(text),
            )
        } else {
            None
        };
        if lease.stage.indivisible_group(index).is_none() {
            description = description.child(control(Op::Remove(index), "Remove", "review-remove"));
        }
        item.child(description)
            .children(values)
            .when(expanded, |d| {
                d.child(
                    MONO.apply(div())
                        .debug_selector(move || format!("review-statement-{index}"))
                        .w_full()
                        .whitespace_normal()
                        .child(change.review_text()),
                )
            })
            .into_any_element()
    })
    .track_focus(&summary.list_focus);

    let scroll = summary.rows.clone();
    let thumb = canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            // GPUI only knows the pixel heights of measured rows. Include
            // unvisited rows by tracking the visible fraction of each item.
            let top = scroll.logical_scroll_top();
            let Some(first) = scroll.bounds_for_item(top.item_ix) else {
                return;
            };
            let start = top.item_ix as f32 + top.offset_in_item / first.size.height;
            let mut end = start;
            for i in top.item_ix..scroll.item_count() {
                let Some(item) = scroll.bounds_for_item(i) else {
                    break;
                };
                end = i as f32 + ((bounds.bottom() - item.top()) / item.size.height).min(1.);
                if item.bottom() >= bounds.bottom() {
                    break;
                }
            }
            let count = scroll.item_count() as f32;
            let visible = end - start;
            if visible >= count {
                return;
            }
            let height = bounds.size.height;
            let length = (height * (visible / count)).max(px(14.)).min(height);
            let fraction = (start / (count - visible)).clamp(0., 1.);
            let origin = point(bounds.left(), bounds.top() + (height - length) * fraction);
            window.paint_quad(fill(bounds, cx.theme().line));
            window.paint_quad(fill(
                Bounds::new(origin, size(bounds.size.width, length)),
                cx.theme().muted,
            ));
        },
    )
    .size_full();
    div()
        .debug_selector(|| "review-list".into())
        .h(px(if summary.large {
            super::LARGE_HEIGHT
        } else {
            190.
        }))
        .min_h_0()
        .flex()
        .gap_2()
        .capture_action(navigate::<virtual_list::ScrollUp>(
            id,
            revision,
            Op::Select(cursor.saturating_sub(1)),
            cx,
        ))
        .capture_action(navigate::<virtual_list::ScrollDown>(
            id,
            revision,
            Op::Select(cursor + 1),
            cx,
        ))
        .capture_action(navigate::<virtual_list::ScrollToTop>(
            id,
            revision,
            Op::Select(0),
            cx,
        ))
        .capture_action(navigate::<virtual_list::ScrollToBottom>(
            id,
            revision,
            Op::Select(rows.count() - 1),
            cx,
        ))
        .capture_action(navigate::<virtual_list::PageUp>(
            id,
            revision,
            Op::Page(-1.),
            cx,
        ))
        .capture_action(navigate::<virtual_list::PageDown>(
            id,
            revision,
            Op::Page(1.),
            cx,
        ))
        .child(div().flex_1().min_w_0().child(list))
        .child(
            div()
                .debug_selector(|| "review-scroll".into())
                .w(px(5.))
                .child(thumb),
        )
}
