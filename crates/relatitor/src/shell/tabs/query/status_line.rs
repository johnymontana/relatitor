//! The status line under the result: the elapsed time while a statement runs,
//! then what came back. The words come from the core
//! ([`relatitor_core::query::status_line`]); none calls the row limit
//! protection (ADR-0048).

use std::time::{Duration, SystemTime};

use gpui::{ClipboardItem, Context, IntoElement, div, prelude::*, px};
use relatitor_core::query::{
    QueryOutput, ResultSummary, plan_line, status_line as summary_line, took_text, truncation_note,
};
use relatitor_core::session::{Rejection, SessionError};
use relatitor_core::shell::{DatabaseId, ResultSlot};

use super::state::QueryTab;
use crate::icons::{Icon, icon};
use crate::query_runner::RunState;
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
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

/// What the status line says when there is no result: nothing has run yet,
/// or the last result was moved into a pinned tab (issue #29), which is the
/// only way a statement that ran leaves no result (issue #39).
pub fn empty_text(pinned: bool) -> &'static str {
    if pinned {
        "The last result was pinned. Run a statement for a new one."
    } else {
        "Nothing has run yet."
    }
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
    if !runner.is_busy() && matches!(slot, ResultSlot::Empty) && tab.last_request.is_some() {
        status.text = empty_text(true).to_owned();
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
        .gap(px(8.))
        .h(px(if error.is_some() { 34. } else { 26. }))
        .px(px(12.))
        .bg(theme.ground)
        .border_t_1()
        .border_color(theme.line)
        .text_color(theme.muted)
        .child(icon(status.icon).size(px(12.)))
        .child(div().whitespace_nowrap().child(status.text))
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
