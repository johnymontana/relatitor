//! Input and snapshot captured together when a statement starts.
use super::ResultView;
use crate::query_runner::RunState;
use relatitor_core::explore::scatter;
use relatitor_core::query::{QueryFailure, QueryOutput, QueryRequest, QueryResult, ResultSummary};
use relatitor_core::result::table::RankedTable;
use relatitor_core::session::SessionError;
use std::time::{Instant, SystemTime};

pub(super) struct PendingRun {
    pub(super) request: QueryRequest,
    origin: Option<scatter::RankedOrigin>,
    started: Instant,
    snapshot_at: SystemTime,
}

impl PendingRun {
    pub(super) fn new(
        request: QueryRequest,
        snapshot_at: SystemTime,
        origin: Option<scatter::RankedOrigin>,
    ) -> Self {
        Self {
            request,
            origin,
            started: Instant::now(),
            snapshot_at,
        }
    }

    pub(super) fn finish(
        self,
        state: RunState,
        output: Option<QueryOutput>,
    ) -> Result<(QueryResult, Presentation), Box<QueryFailure>> {
        let Self {
            request,
            origin,
            started,
            snapshot_at,
        } = self;
        match (state, output) {
            (RunState::Finished { took }, Some(output)) => {
                let presentation = Presentation::of(&output, origin);
                Ok((
                    QueryResult {
                        request,
                        output,
                        took,
                        snapshot_at,
                    },
                    presentation,
                ))
            }
            (state, _) => Err(Box::new(QueryFailure {
                request,
                error: match state {
                    RunState::Failed(err) => err,
                    RunState::TimedOut { limit } => SessionError::TimedOut { limit },
                    RunState::Cancelled => SessionError::Cancelled,
                    _ => SessionError::Closed,
                },
                took: started.elapsed(),
            })),
        }
    }
}

/// Resolve the view and column roles from the submission that produced these
/// rows. Subsequent editor changes and failed attempts keep this presentation.
pub(super) struct Presentation {
    pub(super) view: ResultView,
    pub(super) summary: Option<ResultSummary>,
    pub(super) ranked: Option<RankedTable>,
}

impl Presentation {
    pub(super) fn of(output: &QueryOutput, origin: Option<scatter::RankedOrigin>) -> Self {
        match output {
            QueryOutput::Plan(_) => Self {
                view: ResultView::Plan,
                summary: None,
                ranked: None,
            },
            QueryOutput::Rows(rows) => {
                let summary = ResultSummary::of(rows);
                let ranked = origin.and_then(|origin| origin.table(rows));
                let view = if ranked.is_none() && summary.nodes > 0 {
                    ResultView::Graph
                } else {
                    ResultView::Table
                };
                Self {
                    view,
                    summary: Some(summary),
                    ranked,
                }
            }
        }
    }
}
