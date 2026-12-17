//! A measured list keeps both long parameter blocks and large groups readable.
use super::{Op, Shell};
use crate::{
    theme::ActiveTheme,
    typography::{MONO, SMALL},
    ui::{
        button::{Button, ButtonKind},
        switch::Switch,
        virtual_list::VirtualList,
    },
};
use gpui::{Context, Div, div, prelude::*, px};

pub(super) fn row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

pub(in crate::shell) fn panel(shell: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let id = shell.route.workspace().active_id()?;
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
        if matches!(op, Op::Commit) {
            button = button.kind(ButtonKind::Primary);
        }
        div().debug_selector(move || name.into()).child(
            button.on_click(cx.listener(move |s, _, _, cx| s.review_action(id, revision, op, cx))),
        )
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
    if let Some(impact) = &summary.impact {
        body = body.child(impact.row(true, cx));
    }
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
    } else if review
        .clarification
        .as_ref()
        .is_some_and(|(group, _)| stage.group(0) == Some(*group))
    {
        body=body.child("Fleet clarification · Current task and notes checked. Commit or discard the note and link together.");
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
    let owner = cx.entity().downgrade();
    let list = VirtualList::new("review-changes", &summary.rows, move |index, _, cx| {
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
        let remove = |op: Op, label: &'static str, selector: &'static str| {
            let owner = owner.clone();
            div()
                .debug_selector(move || format!("{selector}-{index}"))
                .child(
                    Button::new((selector, index), label)
                        .disabled(lease.review.busy)
                        .on_click(move |_, _, cx| {
                            owner
                                .update(cx, |s, cx| s.review_action(id, revision, op, cx))
                                .ok();
                        }),
                )
        };
        let mut item = div()
            .flex()
            .flex_col()
            .gap_1()
            .py_2()
            .border_b_1()
            .border_color(theme.line);
        if let Some((group, count)) = lease.stage.group_heading(index) {
            item = item.child(
                row()
                    .child(format!("Group · {count} changes"))
                    .child(remove(
                        Op::RemoveGroup(group),
                        "Remove group",
                        "review-group",
                    )),
            );
        }
        let mut description = row().child(format!("{}. {}", index + 1, change.description()));
        if let Some(problem) = shell.read(cx).edits.selected_problem(id)
            && problem.index == index
            && let Some(key) = &problem.missing_property
        {
            description = description.child(
                div()
                    .text_color(theme.warn)
                    .debug_selector(move || format!("review-missing-{index}"))
                    .child(format!("Missing required property · {key}")),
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
        item.child(description.child(remove(Op::Remove(index), "Remove", "review-remove")))
            .child(MONO.apply(div()).w_full().child(change.review_text()))
            .into_any_element()
    });
    body = body.child(div().h(px(190.)).min_h_0().child(list));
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
    let controls = row()
        .child(
            div().debug_selector(|| "review-checkpoint".into()).child(
                Switch::new("review-checkpoint", summary.checkpoint)
                    .label("Checkpoint before committing")
                    .disabled(review.busy)
                    .on_change(cx.listener(move |s, on: &bool, _, cx| {
                        s.review_action(id, revision, Op::Checkpoint(*on), cx)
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
