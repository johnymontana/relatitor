//! The Query tab's notices: one line under the editor saying why a statement
//! did not run or did not complete, or what a guardrail change did.
//!
//! Each is built from a typed value, never from an engine message's text
//! (ADR-0045). An engine message is shown only as the detail after the
//! notice. Every notice carries an icon as well as its colour.

use crate::ui::code_editor::SyntaxError;
use gpui::{App, IntoElement, div, prelude::*, px};
use relatitor_core::query::{MissingParameters, ParamError, QueryFailure, RunKind, duration_text};
use relatitor_core::session::{Rejection, SessionError};
use relatitor_core::shell::OpenDatabase;

use crate::icons::{Icon, icon};
use crate::theme::Theme;
use crate::typography::SMALL;
use crate::ui::pill::PillTone;

/// One notice: an icon, a tone and words, and the engine's own message when
/// there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryNotice {
    pub icon: Icon,
    pub tone: PillTone,
    pub text: String,
    /// The engine's message, shown after the text as it is.
    pub detail: Option<String>,
}

impl QueryNotice {
    fn new(icon: Icon, tone: PillTone, text: impl Into<String>) -> Self {
        Self {
            icon,
            tone,
            text: text.into(),
            detail: None,
        }
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// The notice for an Explain that safe mode refused. Relate 1.6.0 will not
/// even plan a read with no `LIMIT` under safe mode (#218, ADR-0031).
pub const EXPLAIN_SAFE_MODE_TEXT: &str =
    "Safe mode will not plan a read without a LIMIT: add a LIMIT, or turn safe mode off.";

/// The notice for a statement of `kind` that did not complete. An Explain
/// that safe mode refused says that planning needs a `LIMIT`; every other
/// failure reads as [`notice_for_error`] says.
pub fn notice_for_failure(err: &SessionError, kind: RunKind) -> QueryNotice {
    match (kind, err) {
        (
            RunKind::Explain,
            SessionError::Rejected {
                reason: Rejection::SafeMode,
                message,
                ..
            },
        ) => QueryNotice::new(Icon::Shield, PillTone::Warning, EXPLAIN_SAFE_MODE_TEXT)
            .detail(message.clone()),
        (
            _,
            SessionError::Rejected {
                reason: Rejection::Invalid,
                message,
                ..
            },
        ) => QueryNotice::new(
            Icon::Error,
            PillTone::Danger,
            // Without an unambiguous source position, show the summary.
            // Copy error in the status line preserves the full excerpt.
            message.lines().next().unwrap_or(message),
        ),
        _ => notice_for_error(err),
    }
}

/// The notice for a statement that did not complete.
pub fn notice_for_error(err: &SessionError) -> QueryNotice {
    match err {
        SessionError::Rejected {
            reason: Rejection::ReadOnly,
            ..
        } => QueryNotice::new(
            Icon::Lock,
            PillTone::Warning,
            "Query is read-only. Changes must be staged in edit mode.",
        ),
        SessionError::Rejected {
            reason: Rejection::SafeMode,
            message,
            ..
        } => QueryNotice::new(
            Icon::Shield,
            PillTone::Warning,
            "Safe mode refused this statement: add a LIMIT, or turn safe mode off.",
        )
        .detail(message.clone()),
        SessionError::Rejected {
            reason: Rejection::Invalid,
            message,
            ..
        } => QueryNotice::new(Icon::Error, PillTone::Danger, message.clone()),
        SessionError::TimedOut { limit } => QueryNotice::new(
            Icon::Clock,
            PillTone::Warning,
            format!(
                "Stopped after {}: the statement timeout. Change its length in the timeout pill.",
                duration_text(*limit)
            ),
        ),
        SessionError::Cancelled => QueryNotice::new(Icon::Stop, PillTone::Neutral, "Stopped."),
        SessionError::Closed => QueryNotice::new(
            Icon::Warning,
            PillTone::Warning,
            "The database was closed before the statement ran.",
        ),
        other => QueryNotice::new(Icon::Error, PillTone::Danger, "The statement failed.")
            .detail(other.to_string()),
    }
}

/// A second statement while one runs is refused, not queued (#156).
pub fn busy_notice() -> QueryNotice {
    QueryNotice::new(
        Icon::Clock,
        PillTone::Warning,
        "A statement is running. Stop it or wait for it to end.",
    )
}

/// Parameters the statement uses with no value: nothing was sent.
pub fn missing_params_notice(missing: &MissingParameters) -> QueryNotice {
    QueryNotice::new(
        Icon::Warning,
        PillTone::Warning,
        format!("{}. Give it in Params.", missing),
    )
}

/// A Params row that is not a value. `row` counts from 0; `name` is the row's
/// name, if it has one.
pub fn bad_param_notice(row: usize, name: &str, err: &ParamError) -> QueryNotice {
    let which = if name.is_empty() {
        format!("Parameter row {}", row + 1)
    } else {
        format!("Parameter ${name}")
    };
    QueryNotice::new(Icon::Warning, PillTone::Warning, format!("{which} {err}."))
}

/// The editor is empty.
pub fn empty_statement_notice() -> QueryNotice {
    QueryNotice::new(Icon::Info, PillTone::Neutral, "Write a statement to run.")
}

/// Safe mode cannot change while a statement runs (ADR-0048).
pub fn safe_mode_busy_notice() -> QueryNotice {
    QueryNotice::new(
        Icon::Clock,
        PillTone::Warning,
        "Safe mode cannot change while a statement runs.",
    )
}

/// The store is being opened again for a change of safe mode.
pub fn reopening_notice(on: bool) -> QueryNotice {
    QueryNotice::new(
        Icon::Sync,
        PillTone::Neutral,
        format!("Turning safe mode {}: opening the store again…", on_off(on)),
    )
}

/// Safe mode changed: the store was opened again, so the snapshot is newer.
pub fn refreshed_notice(on: bool) -> QueryNotice {
    QueryNotice::new(
        Icon::Shield,
        if on {
            PillTone::Confirmed
        } else {
            PillTone::Warning
        },
        format!(
            "Safe mode {}. The store was opened again and the snapshot refreshed.",
            on_off(on)
        ),
    )
}

/// Safe mode could not change. A store in memory cannot be opened again.
pub fn safe_mode_failed_notice(err: &SessionError) -> QueryNotice {
    match err {
        SessionError::Unsupported { .. } => QueryNotice::new(
            Icon::Warning,
            PillTone::Warning,
            "Safe mode cannot change for this store: it cannot be opened again.",
        ),
        other => QueryNotice::new(
            Icon::Error,
            PillTone::Danger,
            "Safe mode did not change: the store could not be opened again.",
        )
        .detail(other.to_string()),
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The colour of a notice's tone.
pub fn tone_colour(tone: PillTone, theme: &Theme) -> gpui::Rgba {
    match tone {
        PillTone::Neutral => theme.muted,
        PillTone::Confirmed => theme.ok,
        PillTone::Warning => theme.warn,
        PillTone::Danger => theme.danger,
        PillTone::Accent => theme.accent,
    }
}

/// The notice line under the editor.
pub fn notice_line(notice: &QueryNotice, theme: &Theme) -> impl IntoElement + use<> {
    SMALL
        .apply(div())
        .debug_selector(|| "query-notice".into())
        .flex()
        .flex_none()
        .items_start()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .border_b_1()
        .border_color(theme.line)
        .bg(theme.ground)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(tone_colour(notice.tone, theme))
                .child(icon(notice.icon).size(px(12.)))
                .child(notice.text.clone()),
        )
        .when_some(notice.detail.clone(), |this, detail| {
            this.child(
                div()
                    .min_w_0()
                    .text_color(theme.muted)
                    .truncate()
                    .child(detail),
            )
        })
}

pub(super) fn underline(failure: &QueryFailure, editor: &str) -> Option<SyntaxError> {
    match &failure.error {
        err @ SessionError::Rejected {
            reason: Rejection::Invalid,
            message,
            ..
        } if editor == failure.request.statement => {
            relatitor_core::cypher::error_position(editor, err).map(|position| SyntaxError {
                position,
                message: message.clone(),
            })
        }
        _ => None,
    }
}

/// An inline marker already explains a syntax failure. Other failures
/// remain visible alongside transient action notices, including pin eviction.
pub(super) fn diagnostic(
    db: &OpenDatabase,
    tab: &super::QueryTab,
    cx: &App,
) -> Option<QueryNotice> {
    let failure = db.query_failure()?;
    (!tab.runner.read(cx).is_busy() && tab.editor.read(cx).syntax_error().is_none())
        .then(|| notice_for_failure(&failure.error, failure.request.kind))
}
