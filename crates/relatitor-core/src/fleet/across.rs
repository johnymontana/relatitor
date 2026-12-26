//! Query across stores (#81, ADR-0039). Every selected database is a
//! separate read-only snapshot. Only result columns are aligned. There is
//! no join and node identities never cross a store boundary.

mod export;
pub use crate::across::{Entry, Progress, Totals, parameters};
pub type Stack = crate::across::Stack<std::path::PathBuf>;
pub type Target = crate::across::Target<std::path::PathBuf>;

use std::path::Path;
use std::sync::{Arc, mpsc::TryRecvError};

use super::{
    Row,
    read::{Event, Reads},
};
use crate::across::validate;
use crate::result::ResultSet;
use crate::session::{Params, RunOptions, SessionError};
use crate::settings::Guardrails;

impl Stack {
    pub(crate) fn new(rows: &[Row]) -> Self {
        Self::from_targets(rows.iter().enumerate().map(|(i, row)| {
            (
                row.path.clone(),
                super::context::source_label(i, &row.context_name()),
            )
        }))
    }
}

/// A run owns its progress, typed results and cancellation. The UI polls
/// without waiting for a store. Dropping a run cancels its remaining reads.
pub struct Across {
    reads: Reads<ResultSet>,
    stack: Arc<Stack>,
    pending: usize,
}

impl Across {
    pub fn start(
        targets: &[Row],
        settings: Option<&Path>,
        statement: &str,
        params: Params,
        guardrails: Guardrails,
    ) -> Result<Self, String> {
        if targets.is_empty() {
            return Err("Choose at least one database.".into());
        }
        validate(statement, &params)?;
        let statement = statement.to_owned();
        let options = RunOptions::from(&guardrails);
        let reads = Reads::start(targets, settings, move |session| {
            session.run(statement.clone(), params.clone(), options)
        })
        .map_err(|e| format!("Could not start the query. {e}"))?;
        let mut run = Self {
            reads,
            stack: Arc::new(Stack::new(targets)),
            pending: targets.len(),
        };
        run.poll();
        Ok(run)
    }

    pub fn stack(&self) -> &Stack {
        &self.stack
    }

    /// Change the visible rows only. The selected data and any export
    /// keep using the same target and data row indices.
    pub fn toggle_group(&mut self, index: usize) {
        Arc::make_mut(&mut self.stack).toggle_group(index);
    }

    /// Keep a completed run alive through the save dialog, even if the
    /// editor has already started a new run. Never clone its typed rows.
    pub fn completed(&self) -> Option<Arc<Stack>> {
        (self.pending == 0).then(|| self.stack.clone())
    }

    pub fn pending(&self) -> usize {
        self.pending
    }

    pub fn poll(&mut self) -> bool {
        if self.pending == 0 {
            return false;
        }
        let stack = Arc::make_mut(&mut self.stack);
        let mut changed = false;
        let before = self.pending;
        while self.pending > 0 {
            match self.reads.take() {
                Ok(Event::Started(i)) => stack.reading(i),
                Ok(Event::Done(i, result)) => {
                    stack.finish(i, result);
                    self.pending -= 1;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    stack.end_pending(SessionError::Closed);
                    self.pending = 0;
                }
            }
            changed = true;
        }
        if self.pending != before {
            stack.align();
        }
        changed
    }

    pub fn stop(&mut self) {
        self.poll();
        if self.pending == 0 {
            return;
        }
        self.reads.cancel();
        let stack = Arc::make_mut(&mut self.stack);
        stack.end_pending(SessionError::Cancelled);
        stack.align();
        self.pending = 0;
    }
}
