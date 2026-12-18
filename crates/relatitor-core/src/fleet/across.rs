//! Query across stores (#81, ADR-0039). Every selected database is a
//! separate read-only snapshot. Only result columns are aligned. There is
//! no join and node identities never cross a store boundary.

mod export;
mod stack;
pub use stack::{Entry, Progress, Stack, Target, Totals};

use std::path::Path;
use std::sync::{Arc, mpsc::TryRecvError};

use super::{
    Row,
    read::{Event, Reads},
};
use crate::cypher::{TokenKind, tokenize};
use crate::query::{ParamKind, missing_parameters, parse_param};
use crate::result::{ResultSet, Value};
use crate::session::{Params, RunOptions, SessionError};
use crate::settings::Guardrails;

/// The field accepts a single JSON object, converted with the same typed
/// parameter parser as Query. Text is never substituted into a statement.
pub fn parameters(text: &str) -> Result<Params, String> {
    if text.trim().is_empty() {
        return Ok(Params::new());
    }
    match parse_param(ParamKind::Json, text) {
        Ok(Value::Map(map)) => Ok(map),
        _ => Err("Enter parameters as a JSON object.".into()),
    }
}

fn validate(statement: &str, params: &Params) -> Result<(), String> {
    let mut started = false;
    let mut ended = false;
    for token in tokenize(statement) {
        if matches!(token.kind, TokenKind::Comment | TokenKind::Whitespace) {
            continue;
        }
        if ended {
            return Err("Run one statement at a time.".into());
        }
        if &statement[token.range] == ";" {
            ended = true;
        } else {
            started = true;
        }
    }
    if !started {
        return Err("Enter a statement.".into());
    }
    let missing = missing_parameters(statement, params);
    if !missing.is_empty() {
        return Err(format!("Missing parameters: ${}", missing.join(", $")));
    }
    Ok(())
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
