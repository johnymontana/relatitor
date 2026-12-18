//! One statement as the user sent it, and what came back.

use std::time::{Duration, SystemTime};

use super::{ParamRow, params_from_rows};
use crate::explore::scatter::RankedOrigin;
use crate::result::{Notification, Plan, ResultSet};
use crate::session::{Explained, Params, RunOptions, SessionError};

/// What to do with a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunKind {
    /// Run it and keep its rows (`relate query`).
    Run,
    /// Plan it without running it: the plan and the engine's notifications
    /// (`EXPLAIN`).
    Explain,
    /// Run it and keep its rows and the plan with what each operator did
    /// (`PROFILE`).
    Profile,
}

impl RunKind {
    pub const ALL: [RunKind; 3] = [RunKind::Run, RunKind::Explain, RunKind::Profile];

    /// The button's word.
    pub fn title(self) -> &'static str {
        match self {
            Self::Run => "Run",
            Self::Explain => "Explain",
            Self::Profile => "Profile",
        }
    }
}

/// One statement as the user sent it.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryRequest {
    /// The statement as written. Values are never written into it.
    pub statement: String,
    pub params: Params,
    pub kind: RunKind,
    /// Set only when Explore submits its ranked selection to Query.
    pub ranked_origin: Option<RankedOrigin>,
    /// The guardrails it runs under. The timeout is always set (ADR-0048).
    pub options: RunOptions,
}

/// First editable input that differs from the submitted request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorDifference {
    Statement,
    Options,
    Parameters,
}

impl QueryRequest {
    /// Compare the editable inputs with the request as sent. A draft that
    /// cannot yet be parsed cannot describe the displayed result.
    pub fn matches_editor(&self, statement: &str, rows: &[ParamRow], options: &RunOptions) -> bool {
        self.editor_difference(statement, rows, options).is_none()
    }

    pub fn editor_difference(
        &self,
        statement: &str,
        rows: &[ParamRow],
        options: &RunOptions,
    ) -> Option<EditorDifference> {
        if self.statement != statement {
            Some(EditorDifference::Statement)
        } else if self.options != *options {
            Some(EditorDifference::Options)
        } else if params_from_rows(rows).is_ok_and(|params| params == self.params) {
            None
        } else {
            Some(EditorDifference::Parameters)
        }
    }
}

/// What a statement gave back.
#[derive(Debug, Clone, PartialEq)]
pub enum QueryOutput {
    /// The rows of a Run or a Profile. A profile's [`ResultSet::plan`] is
    /// `Some`.
    Rows(ResultSet),
    /// The plan of an Explain, with the engine's notifications.
    Plan(Explained),
}

impl QueryOutput {
    /// The rows, for a Run or a Profile.
    pub fn rows(&self) -> Option<&ResultSet> {
        match self {
            Self::Rows(rows) => Some(rows),
            Self::Plan(_) => None,
        }
    }

    /// The plan, for an Explain or a Profile.
    pub fn plan(&self) -> Option<&Plan> {
        match self {
            Self::Rows(rows) => rows.plan.as_ref(),
            Self::Plan(explained) => Some(&explained.plan),
        }
    }

    /// What the engine said about the statement when it planned it. Empty
    /// for a plain Run.
    pub fn notifications(&self) -> &[Notification] {
        match self {
            Self::Rows(rows) => &rows.notifications,
            Self::Plan(explained) => &explained.notifications,
        }
    }
}

/// A statement that completed.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryResult {
    pub request: QueryRequest,
    pub output: QueryOutput,
    /// How long it took, from sending to the result.
    pub took: Duration,
    /// When the store it ran on was loaded: the snapshot the result is of.
    pub snapshot_at: SystemTime,
}

/// A statement that did not complete: refused, failed, timed out or stopped.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryFailure {
    pub request: QueryRequest,
    pub error: SessionError,
    /// How long it ran before it ended.
    pub took: Duration,
}
