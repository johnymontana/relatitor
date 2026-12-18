//! The status line under the result: the elapsed time while a statement runs,
//! then what came back. The words come from the core
//! ([`relatitor_core::query::status_line`]); none calls the row limit
//! protection (ADR-0048).

use std::time::{Duration, SystemTime};

use gpui::{AnyElement, ClipboardItem, Context, IntoElement, div, prelude::*, px};
use relatitor_core::query::{
    EditorDifference, QueryFailure, QueryOutput, QueryResult, ResultSummary, plan_line,
    status_line as summary_line, took_text, truncation_note,
};
use relatitor_core::session::{Rejection, SessionError};
use relatitor_core::shell::{OpenDatabase, ResultSlot};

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

pub(super) enum Status<'a> {
    Running(Duration),
    Stopping(Duration),
    Empty(EmptyReason),
    Failed(&'a QueryFailure),
    Ready(&'a QueryResult),
}

impl<'a> Status<'a> {
    pub(super) fn of(
        state: &RunState,
        elapsed: Option<Duration>,
        slot: &'a ResultSlot,
        failure: Option<&'a QueryFailure>,
        empty: EmptyReason,
    ) -> Self {
        match (state, failure, slot) {
            (RunState::Running { .. }, _, _) => Self::Running(elapsed.unwrap_or_default()),
            (RunState::Stopping { .. }, _, _) => Self::Stopping(elapsed.unwrap_or_default()),
            (_, Some(failure), _) => Self::Failed(failure),
            (_, None, ResultSlot::Empty) => Self::Empty(empty),
            (_, None, ResultSlot::Ready(result)) => Self::Ready(result),
        }
    }
}

pub(super) fn status_text(
    status: &Status<'_>,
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
    match status {
        Status::Running(elapsed) => {
            plain(Icon::Clock, format!("Running · {}", took_text(*elapsed)))
        }
        Status::Stopping(elapsed) => {
            plain(Icon::Stop, format!("Stopping… · {}", took_text(*elapsed)))
        }
        Status::Empty(reason) => plain(Icon::Play, reason.text().to_owned()),
        Status::Failed(failure) => plain(
            Icon::Warning,
            format!(
                "{} did not complete · {}",
                failure.request.kind.title(),
                took_text(failure.took)
            ),
        ),
        Status::Ready(result) => {
            let (text, note) = match (&result.output, summary) {
                (QueryOutput::Plan(explained), _) => (
                    plan_line(&explained.plan, explained.notifications.len(), result.took),
                    None,
                ),
                (QueryOutput::Rows(_), Some(summary)) => {
                    (summary_line(summary, result.took), truncation_note(summary))
                }
                (QueryOutput::Rows(_), None) => (took_text(result.took), None),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EmptyReason {
    Initial,
    Pinned,
    Committed,
}

impl EmptyReason {
    pub(super) fn text(self) -> &'static str {
        match self {
            Self::Initial => "Nothing has run yet.",
            Self::Pinned => "The last result was pinned. Run a statement for a new one.",
            Self::Committed => "Result cleared after commit. Run a statement for fresh rows.",
        }
    }
}

/// Explain why the visible result may not describe the editor. A diagnostic
/// belongs to the last attempt, even once editing has removed the underline.
pub(super) fn last_result(
    db: &OpenDatabase,
    tab: &QueryTab,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let ResultSlot::Ready(result) = db.result() else {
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
    } else if let Some(failure) = db.query_failure() {
        if !failure.request.matches_editor(editor, &rows, &options) {
            "Editor changed since last attempt"
        } else {
            match failure.error {
                SessionError::Cancelled => "Current run stopped",
                SessionError::TimedOut { .. } => "Current run timed out",
                _ => "Current run failed",
            }
        }
    } else {
        match result.request.editor_difference(editor, &rows, &options)? {
            EditorDifference::Statement => "Editor changed",
            EditorDifference::Options => "Guardrails changed",
            EditorDifference::Parameters => "Parameters changed",
        }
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

/// The status line for this database’s latest attempt.
pub fn render(
    db: &OpenDatabase,
    tab: &QueryTab,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let runner = tab.runner.read(cx);
    let visible = Status::of(
        runner.state(),
        runner.elapsed(),
        db.result(),
        db.query_failure(),
        tab.empty,
    );
    let mut status = status_text(
        &visible,
        tab.summary.as_ref(),
        db.session().map(|s| s.snapshot_time()),
        SystemTime::now(),
    );
    if tab.view == super::ResultView::Graph
        && tab.history.shown().is_none()
        && matches!(visible, Status::Ready(result) if result.output.rows().is_some())
    {
        status.text = format!("Original result · {}", status.text);
    }
    let error = match visible {
        Status::Failed(failure) => match &failure.error {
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
        .when(matches!(visible, Status::Failed(_)), |el| {
            el.child(
                div().debug_selector(|| "explain-failure".into()).child(
                    Button::new("explain-failure", "Explain in Ask")
                        .on_click(cx.listener(|s, _, window, cx| s.explain_failure(window, cx))),
                ),
            )
        })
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
                    .debug_selector(|| "query-earlier-snapshot".into())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .whitespace_nowrap()
                    .child(icon(Icon::History).size(px(12.)))
                    .child(snapshot),
            )
        })
}
