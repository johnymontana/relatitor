//! Query across a frozen set of browser source incarnations. One instance
//! represents one run. Its indices never refer to the live Fleet list.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{Entry, MAX_READERS, Progress, Stack, parameters, validate};
use crate::result::{ResultSet, Value};
use crate::session::SessionError;
use crate::viewer::source::{Source, decode_rows};

/// These bound transferred data and the padded union table. They cannot
/// constrain engine work. Each engine still needs its own read guardrails.
const MAX_RESPONSE: usize = 16 << 20;
const MAX_COLUMNS: usize = 256;
const MAX_CELLS: usize = 250_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reviewed {
    pub source: Source,
    pub label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report<'a> {
    columns: &'a [String],
    partial: bool,
    targets: Vec<Observation<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Observation<'a> {
    source: Source,
    label: &'a str,
    status: &'static str,
    message: String,
    elapsed_ms: u32,
    shown: usize,
    total: Option<u64>,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    rows: Option<Vec<Vec<&'a Value>>>,
}

pub struct BrowserRun {
    stack: Stack<Source>,
    statement: String,
    wire: String,
    elapsed: Vec<u32>,
    remaining: usize,
}

impl BrowserRun {
    pub fn start(targets: Vec<Reviewed>, statement: &str, json: &str) -> Result<Self, String> {
        if targets.is_empty() {
            return Err("Choose at least one database.".into());
        }
        let mut sources = BTreeSet::new();
        if targets.iter().any(|t| !sources.insert(t.source)) {
            return Err("Choose each database only once.".into());
        }
        let params = parameters(json)?;
        validate(statement, &params)?;
        Ok(Self {
            statement: statement.to_owned(),
            wire: serde_json::to_string(&params).map_err(|e| e.to_string())?,
            elapsed: vec![0; targets.len()],
            stack: Stack::from_targets(targets.into_iter().map(|t| (t.source, t.label))),
            remaining: MAX_RESPONSE,
        })
    }

    pub fn statement(&self) -> &str {
        &self.statement
    }

    pub fn wire(&self) -> &str {
        &self.wire
    }

    /// Grant one slot in review order. The worker pool applies its own
    /// global limit and serializes this source with unrelated operations.
    pub fn claim(&mut self) -> Option<usize> {
        let targets = self.stack.targets();
        if targets
            .iter()
            .filter(|t| matches!(t.progress, Progress::Reading))
            .count()
            >= MAX_READERS
        {
            return None;
        }
        let i = targets
            .iter()
            .position(|t| matches!(t.progress, Progress::Waiting))?;
        self.stack.reading(i);
        Some(i)
    }

    fn admit(&mut self, wire: &str) -> Result<ResultSet, SessionError> {
        let limit = || SessionError::Unsupported {
            message: "Query across result limit reached. Select fewer columns, rows or databases."
                .into(),
        };
        let remaining = self.remaining.checked_sub(wire.len()).ok_or_else(limit)?;
        let data = decode_rows(wire).map_err(|message| SessionError::Engine { message })?;
        if data.query_kind.writes() {
            return Err(SessionError::Engine {
                message: "Expected a read-only result.".into(),
            });
        }
        // Count the distinct name/occurrence pairs before allocating any
        // padded rows. A narrow table can otherwise amplify a sparse union.
        if data.columns.len() > MAX_COLUMNS || data.rows.len() > 1000 {
            return Err(limit());
        }
        let width = self.stack.union_width(&data);
        if width > MAX_COLUMNS
            || width.saturating_mul(self.stack.totals().shown + data.rows.len()) > MAX_CELLS
        {
            return Err(limit());
        }
        self.remaining = remaining;
        Ok(data)
    }

    /// A claim settles only once. A stale source, including one replaced
    /// during the read, cannot donate data to this run.
    pub fn settle(
        &mut self,
        index: usize,
        current: Option<Source>,
        elapsed_ms: u32,
        reply: Result<&str, SessionError>,
    ) {
        let Some(t) = self.stack.targets().get(index) else {
            return;
        };
        if t.progress != Progress::Reading {
            return;
        }
        let result = if current == Some(t.path) {
            reply.and_then(|wire| self.admit(wire))
        } else {
            Err(SessionError::Closed)
        };
        self.elapsed[index] = elapsed_ms;
        self.stack.finish(index, result);
        self.stack.align();
    }

    pub fn stop(&mut self) {
        self.stack.end_pending(SessionError::Cancelled);
        self.stack.align();
    }

    pub fn complete(&self) -> bool {
        self.stack.targets().iter().all(|t| !t.progress.pending())
    }

    /// Repeated progress messages contain no result cells. Only the final
    /// snapshot projects rows in union order. Source identity never occupies
    /// a user column, even when a query returns an alias named "database".
    pub fn report(&self) -> Result<String, String> {
        let complete = self.complete();
        let columns = &self.stack.columns()[1..];
        let mut targets = Vec::new();
        for (i, target) in self.stack.targets().iter().enumerate() {
            let (status, shown, total) = match &target.progress {
                Progress::Waiting => ("waiting", 0, None),
                Progress::Reading => ("running", 0, None),
                Progress::Done { shown, total } => ("done", *shown, Some(*total)),
                Progress::TimedOut => ("timeout", 0, None),
                Progress::Locked => ("locked", 0, None),
                Progress::Stopped => ("stopped", 0, None),
                Progress::Failed(SessionError::Closed) => ("disconnected", 0, None),
                Progress::Failed(SessionError::Unsupported { .. }) => ("limit", 0, None),
                Progress::Failed(_) => ("failed", 0, None),
            };
            targets.push(Observation {
                source: target.path,
                label: target.name(),
                status,
                message: target.progress.label(),
                elapsed_ms: self.elapsed[i],
                shown,
                total,
                truncated: total.is_some_and(|count| count > shown as u64),
                rows: complete.then(|| {
                    (0..shown)
                        .map(|row| {
                            let entry = Entry::Row { target: i, row };
                            (1..=columns.len())
                                .map(|col| self.stack.cell(entry, col).unwrap_or(&Value::Null))
                                .collect()
                        })
                        .collect()
                }),
            });
        }
        serde_json::to_string(&Report {
            columns,
            partial: self.stack.partial(),
            targets,
        })
        .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests;
