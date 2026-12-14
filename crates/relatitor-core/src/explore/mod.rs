//! Explore: what the Explore tab's lenses (Graph, Table, Time, Map, Vectors,
//! Reader) need from a database, with no UI (ADR-0020).
//!
//! - [`profile`]: the type profiler (issue #40). It says which properties of
//!   which labels and relationship types hold points, dates, vectors, links,
//!   image links, long text, text that reads as a date and integers that read
//!   as years, with how many of the sampled nodes have each, so the app offers
//!   only the lenses the data supports.
//! - [`document`]: the document shape, a label whose nodes chain through one
//!   relationship type with other labels pointing at the chain, for the
//!   Reader lens.
//! - [`state`]: the profile cached per open database, keyed by the snapshot
//!   and the store's checkpoint.
//! - [`dates`]: shared date properties, traversal steps and typed ranges.
//! - [`filter`]: the filter compiler (issue #41). It turns a filter and an
//!   output into one read-only statement and its parameters.
//! - [`frame`]: the Explore tab's frame (issue #42): which lenses the data
//!   supports, the shared filter and its chips, and the statement "Show
//!   Cypher" shows.
//! - [`graph`]: what the Graph and Table lenses read (issue #337): a bounded
//!   sample of nodes with the relationships among them, pages of nodes, and
//!   the count for the cap words.
//! - [`time`]: the Time lens (issue #43): the per-year and per-day counts,
//!   regrouped by week and month, the year heatmap and its bands, and the
//!   date range a selected day sets.
//! - [`map`]: the Map lens (issue #49): the places of a label's WGS-84
//!   points, their dot sizes, the size legend, the cap and the hit test.
//! - [`calendar`]: the date picker (issue #44): the month grid shaded by the
//!   Time lens's day counts, the Day, Week, Month and Range modes and their
//!   keys, the half-open range it sets, and the summary under the grid.
//! - [`area`]: the Map lens's search areas (issue #50): a drawn box or circle,
//!   its handles and drags, and the shared filter's area it becomes.
//! - [`lines`]: lines between places on the Map lens (issue #51): candidate
//!   paths from the schema, the bounded statement of the pairs they join,
//!   the bend that shows direction, widths and the hit test.
//!
//! The other lenses' state comes later.

pub mod area;
pub mod calendar;
pub mod conditions;
pub mod dates;
pub mod document;
pub mod filter;
pub mod frame;
pub mod graph;
pub mod lines;
pub mod map;
pub mod meaning;
mod path;
pub mod polygon;
pub mod profile;
pub mod projection;
pub mod reader;
pub mod scatter;
pub mod state;
pub mod time;

#[cfg(test)]
mod document_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod state_tests;

pub use document::{DocumentShape, candidates as document_candidates};
pub use profile::{
    PropertyKind, PropertyType, SRID_CAP, Statement, TypeProfile, profile_types,
    profile_types_logged,
};
pub use state::{ExploreState, ProfileKey, ProfileState};

use crate::engine::EngineSession;
use crate::result::ResultSet;
use crate::session::{CancelToken, Params, RunOptions, SessionError};

/// Runs the statements of one profile job on the session's thread, one at a
/// time: it stops before the next one once the job is cancelled, and keeps
/// every statement it sends, with its parameters, so a check can confirm that
/// profiling only reads.
pub(crate) struct Runner<'a> {
    engine: &'a mut dyn EngineSession,
    options: &'a RunOptions,
    cancel: &'a CancelToken,
    log: Vec<Statement>,
}

impl<'a> Runner<'a> {
    pub(crate) fn new(
        engine: &'a mut dyn EngineSession,
        options: &'a RunOptions,
        cancel: &'a CancelToken,
    ) -> Self {
        Self {
            engine,
            options,
            cancel,
            log: Vec::new(),
        }
    }

    pub(crate) fn run(
        &mut self,
        statement: &str,
        params: Params,
    ) -> Result<ResultSet, SessionError> {
        self.check()?;
        let result = self
            .engine
            .run(statement, &params, self.options, self.cancel);
        self.log.push(Statement {
            text: statement.to_owned(),
            params,
        });
        result
    }

    /// [`SessionError::Cancelled`] once the job is cancelled.
    pub(crate) fn check(&self) -> Result<(), SessionError> {
        if self.cancel.is_cancelled() {
            Err(SessionError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(crate) fn into_log(self) -> Vec<Statement> {
        self.log
    }
}
