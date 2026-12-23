//! A returning reviewer's local baseline (AF6, #704). The table compares
//! discovery metadata. Only Mark reviewed and Read additions open snapshots.
use std::time::SystemTime;

use gpui::{AnyElement, Context, actions, div, prelude::*, px};
use relatitor_core::{
    fleet::{
        Row,
        review::{self, Additions, Baseline, State},
    },
    query::history::when_text,
    result::{Node, Value, collection_summary, node_caption, table::cell_text},
    session::CancelToken,
    settings::{FleetEdit, StoreIdentity},
};

use super::{Shell, showing};
use crate::{
    shell::{
        inspector::sources::field_value,
        registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    },
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::{Button, ButtonKind},
        section_caption::SectionCaption,
    },
};

actions!(
    fleet,
    [SinceReview, MarkReviewed, ReadAdditions, ClearReviews]
);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Fleet;
    use MapsTo::{AppOnly, Relate};
    r.register(ActionEntry::new::<SinceReview>(
        "fleet.since_review",
        "Toggle Since review",
        Fleet,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<MarkReviewed>(
        "fleet.mark_reviewed",
        "Mark the previewed database reviewed",
        Fleet,
        Relate("relate query --read-only"),
    ))?;
    r.register(ActionEntry::new::<ReadAdditions>(
        "fleet.read_additions",
        "Read additions since review",
        Fleet,
        Relate("relate query --read-only"),
    ))?;
    r.register(ActionEntry::new::<ClearReviews>(
        "fleet.clear_reviews",
        "Clear local review history…",
        Fleet,
        AppOnly,
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &SinceReview, _, cx| s.toggle_since_review(cx)))
        .on_action(cx.listener(|s, _: &MarkReviewed, _, cx| s.review_checkpoint(Read::Mark, cx)))
        .on_action(
            cx.listener(|s, _: &ReadAdditions, _, cx| s.review_checkpoint(Read::Additions, cx)),
        )
        .on_action(cx.listener(|s, _: &ClearReviews, _, cx| s.confirm_clear_reviews(cx)))
}

#[derive(Default)]
pub(super) struct Panel {
    confirming: bool,
    source: Option<Row>,
    pending: Option<CancelToken>,
    evidence: Option<Additions>,
    selected: Option<usize>,
}

impl Panel {
    pub(super) fn confirming(&self) -> bool {
        self.confirming
    }

    pub(super) fn sync(&mut self, preview: Option<&Row>) {
        if let Some(source) = &self.source
            && !preview.is_some_and(|row| row.same_observation(source))
        {
            self.reset();
        }
    }

    pub(super) fn reset(&mut self) {
        if let Some(stop) = self.pending.take() {
            stop.cancel();
        }
        *self = Self::default();
    }
}

enum Read {
    Mark,
    Additions,
}
enum Outcome {
    Marked(Baseline),
    Evidence(Additions),
}

impl Shell {
    fn toggle_since_review(&mut self, cx: &mut Context<Self>) {
        if self.fleet.tool.is_some() {
            return;
        }
        let table = &mut self.fleet.table;
        table.filter_since_review(!table.since_review());
        self.fleet.sync_list(cx);
        self.fleet.reveal_cursor();
        cx.notify();
    }

    fn review_checkpoint(&mut self, read: Read, cx: &mut Context<Self>) {
        let fleet = &mut self.fleet;
        if fleet.tool.is_some() || fleet.review.pending.is_some() || fleet.review.confirming {
            return;
        }
        let Some(row) = fleet.table.preview().cloned() else {
            return;
        };
        let old = fleet.table.reviews().get(&row.path).cloned();
        let settings = self.persist.store.as_ref().map(|s| s.store_path());
        let stop = CancelToken::new();
        fleet.review = Panel {
            pending: Some(stop.clone()),
            source: Some(row.clone()),
            ..Default::default()
        };
        fleet.notice = None;
        let before = row.clone();
        let job = stop.clone();
        let work = cx.background_spawn(async move {
            match read {
                Read::Mark => review::mark(&before, settings.as_deref(), &job).map(Outcome::Marked),
                Read::Additions => old
                    .ok_or_else(|| "Mark this database reviewed first.".to_owned())
                    .and_then(|old| review::additions(&before, &old, settings.as_deref(), &job))
                    .map(Outcome::Evidence),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |s, cx| {
                if stop.is_cancelled() {
                    return;
                }
                let fleet = &mut s.fleet;
                fleet.review.pending = None;
                cx.notify();
                if !showing(&s.route)
                    || fleet.tool.is_some()
                    || !fleet
                        .table
                        .preview()
                        .is_some_and(|current| current.same_observation(&row))
                {
                    fleet.review.reset();
                    return;
                }
                match result {
                    Err(message) => fleet.notice = Some(message),
                    Ok(Outcome::Evidence(added)) => fleet.review.evidence = Some(added),
                    Ok(Outcome::Marked(baseline)) => {
                        fleet
                            .table
                            .restore_reviews([(row.path.clone(), baseline.clone())]);
                        fleet.sync_list(cx);
                        fleet.reveal_cursor();
                        s.persist_contexts(
                            [(row.identity(), FleetEdit::MarkReviewed(baseline))],
                            cx,
                        );
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn confirm_clear_reviews(&mut self, cx: &mut Context<Self>) {
        let fleet = &mut self.fleet;
        if fleet.tool.is_none()
            && !fleet.table.reviews().is_empty()
            && fleet.review.pending.is_none()
        {
            fleet.review.confirming = true;
            cx.notify();
        }
    }

    fn clear_reviews(&mut self, cx: &mut Context<Self>) {
        let fleet = &mut self.fleet;
        if !fleet.review.confirming || fleet.tool.is_some() {
            return;
        }
        fleet.review.reset();
        let previous = fleet.table.clear_reviews();
        fleet.sync_list(cx);
        fleet.reveal_cursor();
        if let Some(store) = &self.persist.store {
            // A reviewed store may no longer be listed. Never rewrite the
            // context or the evidence mapping when forgetting that marker.
            for (path, old) in previous {
                store.save_fleet_edit(
                    &StoreIdentity::new(path, None),
                    &Default::default(),
                    FleetEdit::ForgetReview(old),
                );
            }
            self.flush_fleet_contexts(cx);
        }
        cx.notify();
    }
}

pub(super) fn controls(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let table = &shell.fleet.table;
    let active = table.since_review();
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .when(active || !table.snapshot().rows.is_empty(), |d| {
            d.child(
                div().debug_selector(|| "fleet-since-review".into()).child(
                    Button::new(
                        "fleet-since-review",
                        if active {
                            "Since review · On"
                        } else {
                            "Since review"
                        },
                    )
                    .kind(if active {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Default
                    })
                    .aria_label(if active {
                        "Since review on · Show all checkpoints"
                    } else {
                        "Since review off · Hide unchanged checkpoints"
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_since_review(cx))),
                ),
            )
        })
        .when(!table.reviews().is_empty(), |d| {
            d.child(
                div().debug_selector(|| "fleet-clear-reviews".into()).child(
                    Button::new("fleet-clear-reviews", "Clear reviews…")
                        .disabled(shell.fleet.review.pending.is_some())
                        .on_click(cx.listener(|s, _, _, cx| s.confirm_clear_reviews(cx))),
                ),
            )
        })
        .into_any_element()
}

fn label(
    id: impl Into<gpui::ElementId>,
    text: impl Into<gpui::SharedString>,
) -> gpui::Stateful<gpui::Div> {
    let text = text.into();
    div()
        .id(id)
        .role(gpui::Role::Label)
        .aria_label(text.clone())
        .child(text)
}

pub(super) fn confirmation(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(8.))
        .child(label(
            "clear-review-scope",
            format!(
                "Clear local review history for all {} databases, including missing files?",
                shell.fleet.table.reviews().len()
            ),
        ))
        .child(
            Button::new("fleet-keep-reviews", "Cancel").on_click(cx.listener(|s, _, _, cx| {
                s.fleet.review.confirming = false;
                cx.notify();
            })),
        )
        .child(
            div()
                .debug_selector(|| "fleet-confirm-clear-reviews".into())
                .child(
                    Button::new("fleet-confirm-clear-reviews", "Clear all")
                        .kind(ButtonKind::Danger)
                        .on_click(cx.listener(|s, _, _, cx| s.clear_reviews(cx))),
                ),
        )
        .into_any_element()
}

pub(super) fn preview(shell: &Shell, row: &Row, cx: &mut Context<Shell>) -> AnyElement {
    let panel = &shell.fleet.review;
    let table = &shell.fleet.table;
    let old = table.reviews().get(&row.path);
    let state = table.review_state(row);
    let mut hint = state.explanation().to_owned();
    if let Some(old) = old {
        if old.at() <= SystemTime::now() {
            hint.push_str(&format!(
                " Reviewed {}.",
                when_text(old.at(), SystemTime::now())
            ));
        }
        if !old.has_ids() {
            hint.push_str(" Only the checkpoint was saved. Additions unavailable.");
        }
    }
    let busy = panel.pending.is_some();
    let unavailable = busy || panel.confirming;
    let can_mark = review::can_mark(row);
    let can_read = old.is_some_and(Baseline::has_ids) && !matches!(state, State::Uncertain(_));
    let mark = Button::new(
        "fleet-mark-reviewed",
        if busy { "Reading…" } else { "Mark reviewed" },
    )
    .disabled(unavailable || !can_mark)
    .on_click(cx.listener(|s, _, _, cx| s.review_checkpoint(Read::Mark, cx)));
    let read = Button::new("fleet-read-additions", "Read additions")
        .disabled(unavailable || !can_read)
        .on_click(cx.listener(|s, _, _, cx| s.review_checkpoint(Read::Additions, cx)));
    let buttons = div()
        .flex()
        .flex_wrap()
        .gap(px(5.))
        .child(
            div()
                .debug_selector(|| "fleet-mark-reviewed".into())
                .child(mark),
        )
        .when(old.is_some(), |d| {
            d.child(
                div()
                    .debug_selector(|| "fleet-read-additions".into())
                    .child(read),
            )
        });
    let muted = cx.theme().muted;
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(5.))
        .child(SectionCaption::new(format!("Review · {}", state.label())).rule())
        .child(SMALL.apply(label("review-state", hint.clone()))
            .aria_label(format!("Review · {} · {hint}", state.label())).text_color(muted))
        .when(can_mark, |d| {
            d.child(SMALL.apply(label("review-disclosure",
                "Marking reads this store and saves its checkpoint and up to 1,024 node IDs locally.",
            )).text_color(muted))
        })
        .child(buttons)
        .when_some(panel.evidence.as_ref(), |d, e| {
            d.child(evidence(e, panel.selected, cx))
        })
        .into_any_element()
}

fn evidence(added: &Additions, selected: Option<usize>, cx: &mut Context<Shell>) -> AnyElement {
    let note = if added.limited {
        "First 20 node IDs absent at review. More may exist."
    } else if added.nodes.is_empty() {
        "No additional node IDs. Edits, removals and reused IDs are outside this check."
    } else {
        "Node IDs absent at review. Choose one to see the source evidence in this snapshot."
    };
    div()
        .debug_selector(|| "fleet-additions".into())
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(5.))
        .child(SMALL.apply(label("additions-note", note)))
        .children(added.nodes.iter().enumerate().map(|(i, node)| {
            let title = node_caption(node);
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .debug_selector(move || format!("fleet-evidence-link-{i}"))
                                .child(
                                    Button::new(("fleet-addition", i), format!("#{}", node.id))
                                        .aria_label(format!("Inspect node #{} · {title}", node.id))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            let selected = &mut s.fleet.review.selected;
                                            *selected = (*selected != Some(i)).then_some(i);
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(SMALL.apply(div()).min_w_0().truncate().child(title)),
                )
                .when(selected == Some(i), |d| d.child(properties(node)))
        }))
        .into_any_element()
}

fn properties(node: &Node) -> AnyElement {
    div()
        .debug_selector(|| "fleet-review-properties".into())
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(3.))
        .child(SMALL.apply(label(
            "review-node",
            format!("Node #{} · {} properties", node.id, node.properties.len()),
        )))
        .children(
            node.properties
                .iter()
                .take(12)
                .enumerate()
                .map(|(i, (name, value))| {
                    let display = match value {
                        Value::String(s) => field_value(s.clone(), 128),
                        Value::Bytes(_) | Value::Vector(_) => value.type_name().to_string(),
                        _ => collection_summary(value).unwrap_or_else(|| cell_text(value)),
                    };
                    let line = format!(
                        "{} · {} = {display}",
                        field_value(name.clone(), 40),
                        value.type_name()
                    );
                    SMALL
                        .apply(label(("review-property", i), line))
                        .flex_none()
                        .whitespace_nowrap()
                        .overflow_x_scroll()
                }),
        )
        .when(node.properties.len() > 12, |d| {
            d.child(SMALL.apply(label("review-more", "First 12 properties shown.")))
        })
        .into_any_element()
}
