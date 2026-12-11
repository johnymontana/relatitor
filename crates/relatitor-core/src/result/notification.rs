//! What the engine says about a statement when it plans it: performance
//! hints, unknown names, deprecations. The Query workspace shows each one
//! beside the query, with its remedy (story Q3), and the Ask loop feeds them
//! back to the model (ADR-0032).

use serde::{Deserialize, Serialize};

/// How serious a notification is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Severity {
    Information,
    Warning,
}

impl Severity {
    /// The name the engine prints: `INFORMATION` or `WARNING`.
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Information => "INFORMATION",
            Severity::Warning => "WARNING",
        }
    }
}

/// What a notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Category {
    /// The statement may be slow.
    Performance,
    /// A label, relationship type or property key the store does not know.
    Unrecognized,
    /// A deprecated feature.
    Deprecation,
    /// A note about a schema statement.
    Schema,
    /// A planner hint that could not be followed.
    Hint,
}

impl Category {
    /// The name the engine prints, for example `PERFORMANCE`.
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Performance => "PERFORMANCE",
            Category::Unrecognized => "UNRECOGNIZED",
            Category::Deprecation => "DEPRECATION",
            Category::Schema => "SCHEMA",
            Category::Hint => "HINT",
        }
    }
}

/// One notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    /// The Neo4j-style status code, for example
    /// `Neo.ClientNotification.Statement.UnknownLabelWarning`.
    pub code: String,
    /// The GQLSTATUS code, for example `01N50`.
    pub gql_status: String,
    pub severity: Severity,
    pub category: Category,
    /// A short title, for example `Unknown label`.
    pub title: String,
    /// What the engine found in this statement.
    pub description: String,
    /// How to fix it, when the engine offers a fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
    /// The plan operator the notification is about, as its id in [`crate::result::Plan`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_id: Option<usize>,
}
