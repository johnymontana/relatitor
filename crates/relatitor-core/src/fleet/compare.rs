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
    read::{Event, Reads, Source},
};
use crate::catalog::{Catalog, ComparedCatalog, load_for_comparison};
use crate::session::SessionError;
use crate::store::FileId;

pub const RANGE: RangeInclusive<usize> = 2..=8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Reading,
    Ready(Box<ComparedCatalog>),
    Failed(SessionError),
}

impl State {
    pub fn ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }
    pub fn locked(&self) -> bool {
        matches!(self, Self::Failed(SessionError::Locked { .. }))
    }
    pub fn pending(&self) -> bool {
        matches!(self, Self::Waiting | Self::Reading)
    }
    pub fn word(&self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Reading => "Reading",
            Self::Ready(_) => "Read-only",
            Self::Failed(SessionError::Locked { .. }) => "Locked",
            Self::Failed(SessionError::Cancelled) => "Stopped",
            Self::Failed(_) => "Failed",
        }
    }
}

pub struct Column {
    pub name: String,
    pub path: PathBuf,
    pub state: State,
    file_id: Option<FileId>,
    preview: Option<Catalog>,
    pub(super) retried: bool,
}

impl Column {
    pub(super) fn source(&self) -> Source {
        Source {
            path: self.path.clone(),
            file_id: self.file_id,
        }
    }

    pub fn catalog(&self) -> Option<&Catalog> {
        match &self.state {
            State::Ready(data) => Some(&data.0),
            _ => self.preview.as_ref(),
        }
    }

    /// Pending reads have no outcome. Never suggest fields from a checkpoint.
    pub fn readable_catalog(&self) -> Option<Result<&Catalog, SessionError>> {
        match &self.state {
            State::Ready(data) => Some(Ok(&data.0)),
            State::Failed(error) => Some(Err(error.clone())),
            State::Waiting | State::Reading => None,
        }
    }

    fn finish(&mut self, result: Result<ComparedCatalog, SessionError>) {
        self.state = match result {
            Ok(data) => State::Ready(Box::new(data)),
            Err(e) => State::Failed(e),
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
                file_id: target.context.file_id(),
                name: target.name(),
                state: State::Waiting,
                preview: target.catalog().cloned().map(Catalog::from),
                retried: false,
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

    /// Retry the originally selected file. The worker checks the current writer lease
    /// even if discovery still shows the writer that prompted this retry.
    pub fn retry(&mut self, i: usize, target: &Row, settings: Option<&Path>) -> Result<(), String> {
        if self.busy() || self.columns.get(i).is_none_or(|c| c.path != target.path) {
            return Err("Wait for this comparison to finish and retry the same database.".into());
        }
        self.reads = Reads::fresh([(i, self.columns[i].source())], settings, |_, s| {
            load_for_comparison(s)
        })
        .map_err(|e| format!("Could not retry the schema read. {e}"))?;
        self.columns[i].retried = true;
        self.columns[i].state = State::Waiting;
        self.rows = matrix::align(&self.columns);
        Ok(())
    }
    pub fn rows(&self) -> &[Record] {
        &self.rows
    }
    pub fn busy(&self) -> bool {
        self.columns.iter().any(|c| c.state.pending())
    }
    pub fn reference(&self) -> Option<usize> {
        self.columns.iter().position(|c| c.state.ready())
    }

    pub fn stop(&mut self) {
        self.reads.cancel();
        for col in &mut self.columns {
            if col.state.pending() {
                col.finish(Err(SessionError::Cancelled));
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
                            column.finish(Err(SessionError::Engine {
                                message: "The schema reader ended without a result.".into(),
                            }));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ColdCatalog;

    #[test]
    fn readable_stores_exclude_checkpoint_only_catalogs_with_their_reason() {
        let path = PathBuf::from("exporter.rl");
        let mut column = Column {
            name: "Coding".into(),
            path: path.clone(),
            file_id: None,
            state: State::Waiting,
            preview: Some(
                ColdCatalog {
                    nodes: 1,
                    relationships: 0,
                    indexes: vec![],
                    constraints: vec![],
                }
                .into(),
            ),
            retried: false,
        };
        assert!(column.readable_catalog().is_none());
        for error in [
            SessionError::Locked { path: path.clone() },
            SessionError::Cancelled,
            SessionError::NotFound { path },
        ] {
            column.finish(Err(error.clone()));
            assert!(column.catalog().is_some());
            assert_eq!(column.readable_catalog(), Some(Err(error)));
        }
    }
}
