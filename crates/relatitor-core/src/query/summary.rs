//! The status line's words: what a result holds and how long it took.
//!
//! The row limit only trims what is kept and shown (ADR-0048), so these words
//! say "showing the first N", never that anything was protected.

use std::time::Duration;

use crate::result::{Plan, ResultSet, group_thousands};

/// What a result holds, counted once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResultSummary {
    /// The rows kept.
    pub rows: usize,
    /// The rows the statement returned, before the row limit.
    pub total_rows: u64,
    /// Whether rows were dropped by the row limit.
    pub truncated: bool,
    /// Distinct nodes in the kept rows, also inside paths, lists and maps.
    pub nodes: usize,
    /// Distinct relationships in the kept rows.
    pub relationships: usize,
}

impl ResultSummary {
    pub fn of(result: &ResultSet) -> Self {
        let graph = result.graph();
        Self {
            rows: result.rows.len(),
            total_rows: result.total_rows,
            truncated: result.truncated,
            nodes: graph.nodes.len(),
            relationships: graph.relationships.len(),
        }
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", group_thousands(n), if n == 1 { one } else { many })
}

/// How long a statement took, in short words: `41 ms`, `1.2 s`, `2 min 5 s`.
pub fn took_text(took: Duration) -> String {
    let millis = took.as_millis();
    if millis < 1_000 {
        format!("{millis} ms")
    } else if millis < 60_000 {
        format!("{:.1} s", took.as_secs_f64())
    } else {
        let secs = took.as_secs();
        format!("{} min {} s", secs / 60, secs % 60)
    }
}

/// The status line of a result: `12 rows · 4 nodes · 3 relationships · 41 ms`.
pub fn status_line(summary: &ResultSummary, took: Duration) -> String {
    [
        count(summary.rows, "row", "rows"),
        count(summary.nodes, "node", "nodes"),
        count(summary.relationships, "relationship", "relationships"),
        took_text(took),
    ]
    .join(" · ")
}

/// The note shown when the row limit dropped rows: `showing the first 1,000
/// of 52,310`. `None` when every row was kept.
pub fn truncation_note(summary: &ResultSummary) -> Option<String> {
    truncation_note_for_rows(summary.rows, summary.total_rows, summary.truncated)
}

/// Format the display limit from row counts without extracting a graph.
pub fn truncation_note_for_rows(rows: usize, total_rows: u64, truncated: bool) -> Option<String> {
    truncated.then(|| {
        let total = usize::try_from(total_rows).unwrap_or(usize::MAX);
        format!(
            "showing the first {} of {}",
            group_thousands(rows),
            group_thousands(total)
        )
    })
}

/// The status line of a plan: `plan with 7 operators · 2 notifications ·
/// 3 ms`.
pub fn plan_line(plan: &Plan, notifications: usize, took: Duration) -> String {
    let operators = plan.operators().count();
    [
        format!("plan with {}", count(operators, "operator", "operators")),
        count(notifications, "notification", "notifications"),
        took_text(took),
    ]
    .join(" · ")
}
