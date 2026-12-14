//! Compare the schemas of two to eight stores (#79, ADR-0039).
//! Columns start with registry facts and each readable store replaces those
//! with a complete, consistent read-only catalog. No cross-store query.

mod matrix;
pub use matrix::{Cell, Difference, Filter, Metric, Record, Section};

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;

use super::{
    Row,
    read::{Event, Reads},
};
use crate::catalog::{Catalog, ComparedCatalog, load_for_comparison};
use crate::session::SessionError;

pub const RANGE: RangeInclusive<usize> = 2..=8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Reading,
    Ready,
    Locked,
    Stopped,
    Failed(String),
}

impl State {
    pub fn pending(&self) -> bool {
        matches!(self, Self::Waiting | Self::Reading)
    }
    pub fn word(&self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Reading => "Reading",
            Self::Ready => "Read-only",
            Self::Locked => "Locked",
            Self::Stopped => "Stopped",
            Self::Failed(_) => "Failed",
        }
    }
}

pub struct Column {
    pub name: String,
    pub path: PathBuf,
    pub state: State,
    catalog: Option<Catalog>,
    declarations: std::collections::BTreeMap<String, String>,
}

impl Column {
    /// Loaded schema, if available, or the checkpoint catalog while offline.
    pub fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_ref()
    }

    fn finish(&mut self, result: Result<ComparedCatalog, SessionError>) {
        self.state = match result {
            Ok((catalog, declarations)) => {
                self.declarations = declarations;
                self.catalog = Some(catalog);
                State::Ready
            }
            Err(SessionError::Locked { .. }) => State::Locked,
            Err(SessionError::Cancelled) => State::Stopped,
            Err(e) => State::Failed(e.to_string()),
        };
    }
}

pub struct Comparison {
    columns: Vec<Column>,
    rows: Vec<Record>,
    reads: Reads<ComparedCatalog>,
}

impl Comparison {
    pub fn start(targets: &[Row], settings: Option<&Path>) -> Result<Self, String> {
        if !RANGE.contains(&targets.len()) {
            return Err("Choose two to eight databases.".into());
        }
        let columns = targets
            .iter()
            .map(|target| Column {
                path: target.path.clone(),
                name: target.name(),
                state: State::Waiting,
                catalog: target.catalog().cloned().map(Catalog::from),
                declarations: Default::default(),
            })
            .collect();
        let reads = Reads::start(targets, settings, load_for_comparison)
            .map_err(|e| format!("Could not start comparison. {e}"))?;
        let mut result = Self {
            columns,
            reads,
            rows: vec![],
        };
        if !result.poll() {
            result.rows = matrix::align(&result.columns);
        }
        Ok(result)
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }
    pub fn rows(&self) -> &[Record] {
        &self.rows
    }
    pub fn busy(&self) -> bool {
        self.columns.iter().any(|c| c.state.pending())
    }
    pub fn reference(&self) -> Option<usize> {
        self.columns.iter().position(|c| c.state == State::Ready)
    }

    pub fn stop(&mut self) {
        self.reads.cancel();
        for col in &mut self.columns {
            if col.state.pending() {
                col.state = State::Stopped;
            }
        }
    }

    /// Never waits for a store. A failed worker also ends its own waiting
    /// columns rather than leaving the comparison spinning indefinitely.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while self.busy() {
            match self.reads.take() {
                Ok(Event::Started(i)) => self.columns[i].state = State::Reading,
                Ok(Event::Done(i, result)) => self.columns[i].finish(result),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    for column in &mut self.columns {
                        if column.state.pending() {
                            column.finish(Err(SessionError::Closed));
                        }
                    }
                }
            }
            changed = true;
        }
        if changed {
            self.rows = matrix::align(&self.columns);
        }
        changed
    }
}
