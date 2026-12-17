//! The status line under the result: the elapsed time while a statement runs,
//! then what came back. The words come from the core
//! ([`relatitor_core::query::status_line`]); none calls the row limit
//! protection (ADR-0048).

use std::time::{Duration, SystemTime};

use gpui::{AnyElement, ClipboardItem, Context, IntoElement, div, prelude::*, px};
use relatitor_core::query::{
    QueryOutput, ResultSummary, plan_line, status_line as summary_line, took_text, truncation_note,
};
use relatitor_core::session::{Rejection, SessionError};
use relatitor_core::shell::{DatabaseId, OpenDatabase, ResultSlot};

use super::state::QueryTab;
use crate::icons::{Icon, icon};
use crate::query_runner::RunState;
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;

/// What the status line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusText {
    pub icon: Icon,
    pub text: String,
    /// `showing the first 1,000 of 52,310`, when the row limit dropped rows.
    pub note: Option<String>,
    /// Set when the result is of an older snapshot than the one open now.
    pub snapshot: Option<String>,
}

/// The status line for a runner in `state` and the database's last result in
/// `slot`. `summary` is the result's counts; `current` is when the store open
/// now was loaded, and `now` the time to measure ages from.
pub fn status_text(
    state: &RunState,
    elapsed: Option<Duration>,
    slot: &ResultSlot,
    summary: Option<&ResultSummary>,
    current: Option<SystemTime>,
    now: SystemTime,
) -> StatusText {
    let plain = |icon, text: String| StatusText {
        icon,
        text,
        note: None,
        snapshot: None,
    };
    match state {
        RunState::Running { .. } => {
            return plain(
                Icon::Clock,
                format!("Running · {}", took_text(elapsed.unwrap_or_default())),
            );
        }
        RunState::Stopping { .. } => {
            return plain(
                Icon::Stop,
                format!("Stopping… · {}", took_text(elapsed.unwrap_or_default())),
            );
        }
        _ => {}
    }
    match slot {
        ResultSlot::Empty => plain(Icon::Play, empty_text(false).to_owned()),
        ResultSlot::Failed(failure) => plain(
            Icon::Warning,
            format!(
                "{} did not complete · {}",
                failure.request.kind.title(),
                took_text(failure.took)
            ),
        ),
        ResultSlot::Ready(result) => {
            let (text, note) = match (&result.output, summary) {
                (QueryOutput::Plan(explained), _) => (
                    plan_line(&explained.plan, explained.notifications.len(), result.took),
                    None,
                ),
                (QueryOutput::Rows(_), Some(summary)) => {
                    (summary_line(summary, result.took), truncation_note(summary))
                }
                (QueryOutput::Rows(rows), None) => {
                    let summary = ResultSummary::of(rows);
                    (
                        summary_line(&summary, result.took),
                        truncation_note(&summary),
                    )
                }
            };
            let snapshot = current
                .filter(|current| *current != result.snapshot_at)
                .map(|_| {
                    let age = now.duration_since(result.snapshot_at).unwrap_or_default();
                    format!(
                        "from an earlier snapshot, loaded {} ago",
                        took_text(Duration::from_secs(age.as_secs()))
                    )
                });
            StatusText {
                icon: Icon::Check,
                text,
                note,
                snapshot,
            }
        }
    }
}

/// Initial and pinned-result states. A commit has a separate message.
pub fn empty_text(pinned: bool) -> &'static str {
    if pinned {
        "The last result was pinned. Run a statement for a new one."
    } else {
        "Nothing has run yet."
    }
}

/// Explain why the visible result may not describe the editor. A diagnostic
/// belongs to the last attempt, even once editing has removed the underline.
pub(super) fn last_result(
    db: &OpenDatabase,
    tab: &QueryTab,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let ResultSlot::Ready(result) = db.displayed_result() else {
        return None;
    };
    if tab.history.shown().is_some() {
        return None;
    }
    let editor = tab.editor.read(cx).text();
    let rows = tab.params.to_rows(cx);
    let options = tab.guardrails.run_options();
    let reason = if tab.runner.read(cx).is_busy() {
        "Running another statement"
    } else if let ResultSlot::Failed(failure) = db.result() {
        if !failure.request.matches_editor(editor, &rows, &options) {
            "Editor changed since last attempt"
        } else {
            match failure.error {
                SessionError::Cancelled => "Current run stopped",
                SessionError::TimedOut { .. } => "Current run timed out",
                _ => "Current run failed",
            }
        }
    } else if result.request.matches_editor(editor, &rows, &options) {
        return None;
    } else if result.request.statement != editor {
        "Editor changed"
    } else if result.request.options != options {
        "Guardrails changed"
    } else {
        "Parameters changed"
    };
    let id = db.id();
    let theme = cx.theme().clone();
    let open = tab.show_result_statement;
    let toggle = Button::new(
        "last-result-cypher",
        if open { "Hide Cypher" } else { "Show Cypher" },
    )
    .icon(if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    })
    .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_result_statement(id, cx)));
    Some(
        SMALL
            .apply(div())
            .debug_selector(|| "last-result".into())
            .flex_none()
            .px(px(12.))
            .py(px(4.))
            .bg(theme.raised)
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(theme.warn)
                            .child(icon(Icon::History).size(px(12.)))
                            .child("Last successful result"),
                    )
                    .child(tab.result_stamp.clone())
                    .child(
                        div()
                            .debug_selector(move || format!("last-result-{reason}"))
                            .text_color(theme.muted)
                            .child(reason),
                    )
                    .child(toggle),
            )
            .when(open, |this| {
                this.child(
                    MONO.apply(div())
                        .id("last-result-statement")
                        .debug_selector(|| "last-result-statement".into())
                        .max_h(px(96.))
                        .overflow_y_scroll()
                        .child(result.request.statement.clone()),
                )
            })
            .into_any_element(),
    )
}

/// The status line of database `id`'s Query tab.
pub fn render(
    shell: &Shell,
    id: DatabaseId,
    tab: &QueryTab,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let db = shell.route().workspace().get(id);
    let runner = tab.runner.read(cx);
    let slot = db.map_or(&ResultSlot::Empty, |db| db.result());
    let mut status = status_text(
        runner.state(),
        runner.elapsed(),
        slot,
        tab.summary.as_ref(),
        db.and_then(|db| db.session()).map(|s| s.snapshot_time()),
        SystemTime::now(),
    );
    if !runner.is_busy()
        && tab.view == super::ResultView::Graph
        && tab.history.shown().is_none()
        && matches!(slot, ResultSlot::Ready(result) if result.output.rows().is_some())
    {
        status.text = format!("Original result · {}", status.text);
    }
    if !runner.is_busy() && matches!(slot, ResultSlot::Empty) {
        if tab.cleared_by_commit {
            status.text = "Result cleared after commit. Run a statement for fresh rows.".into();
        } else if tab.last_request.is_some() {
            status.text = empty_text(true).to_owned();
        }
    }
    let error = match slot {
        ResultSlot::Failed(failure) if !runner.is_busy() => match &failure.error {
            SessionError::Rejected {
                reason: Rejection::Invalid,
                message,
                ..
            } => Some(message.clone()),
            _ => None,
        },
        _ => None,
    };
    SMALL
        .apply(div())
        .debug_selector(|| "query-status".into())
        .flex()
        .flex_none()
        .items_center()
        .flex_wrap()
        .gap_x(px(8.))
        .min_h(px(if error.is_some() { 34. } else { 26. }))
        .px(px(12.))
        .bg(theme.ground)
        .border_t_1()
        .border_color(theme.line)
        .text_color(theme.muted)
        .child(icon(status.icon).size(px(12.)))
        .child(
            div()
                .id("query-result-summary")
                .debug_selector(|| "query-result-summary".into())
                .role(gpui::Role::Status)
                .aria_label(status.text.clone())
                .child(status.text),
        )
        .when_some(error, |this, message| {
            this.child(
                div().debug_selector(|| "query-copy-error".into()).child(
                    Button::new("query-copy-error", "Copy error")
                        .icon(Icon::Copy)
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(message.clone()))
                        }),
                ),
            )
        })
        .when(
            matches!(slot, ResultSlot::Failed(_)) && !runner.is_busy(),
            |el| {
                el.child(
                    div().debug_selector(|| "explain-failure".into()).child(
                        Button::new("explain-failure", "Explain in Ask").on_click(
                            cx.listener(|s, _, window, cx| s.explain_failure(window, cx)),
                        ),
                    ),
                )
            },
        )
        .when_some(status.note, |this, note| {
            this.child(
                div()
                    .debug_selector(|| "query-truncation".into())
                    .whitespace_nowrap()
                    .text_color(theme.text)
                    .child(note),
            )
        })
        .when_some(status.snapshot, |this, snapshot| {
            this.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .whitespace_nowrap()
                    .child(icon(Icon::History).size(px(12.)))
                    .child(snapshot),
            )
        })
}
