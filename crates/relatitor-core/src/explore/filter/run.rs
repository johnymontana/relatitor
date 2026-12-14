//! Run polygon containment before any limit, grouping or pagination. On a
//! joined date read the engine can return several dates per place. DISTINCT
//! makes each candidate count once before we feed its id to the final read.

use super::{CompiledFilter, SecondStep, Value};
use crate::basemap::projection::LonLat;
use crate::explore::Runner;
use crate::result::ResultSet;
use crate::session::{Pending, RunOptions, Session, SessionError};

pub(super) const PAGE: usize = 1_024;

pub(crate) struct Matches {
    pub examined: usize,
    pub ids: Vec<i64>,
}

impl CompiledFilter {
    /// Read the complete filter in one session job. The public statement
    /// alone is only the first page of candidates for a polygon.
    pub fn read(&self, session: &Session, options: RunOptions) -> Pending<ResultSet> {
        let query = self.clone();
        session.submit(move |engine, cancel| {
            Runner::new(engine, &options.as_background(), cancel).filtered(&query)
        })
    }
}

impl Runner<'_> {
    pub(crate) fn filtered(&mut self, query: &CompiledFilter) -> Result<ResultSet, SessionError> {
        let (output, params) = self.resolve_boundary(query)?;
        self.run(output, params)
    }
    pub(crate) fn resolve_boundary<'q>(
        &mut self,
        query: &'q CompiledFilter,
    ) -> Result<(&'q str, super::Params), SessionError> {
        let Some(SecondStep::PointInPolygon { output, params, .. }) = &query.second_step else {
            return Ok((&query.statement, query.params.clone()));
        };
        let selected = self.polygon_ids(query)?;
        let mut params = params.clone();
        params.insert(
            "polygonIds".into(),
            Value::List(selected.ids.into_iter().map(Value::Integer).collect()),
        );
        Ok((output, params))
    }

    pub(crate) fn polygon_ids(&mut self, query: &CompiledFilter) -> Result<Matches, SessionError> {
        let Some(SecondStep::PointInPolygon { ring, .. }) = &query.second_step else {
            return Err(SessionError::Unsupported {
                message: "Expected a polygon.".into(),
            });
        };
        let mut matches = Matches {
            examined: 0,
            ids: Vec::new(),
        };
        loop {
            let mut params = query.params.clone();
            params.insert(
                "polygonSkip".into(),
                Value::Integer(matches.examined as i64),
            );
            let page = self.run(&query.statement, params)?;
            for row in &page.rows {
                self.check()?;
                let [Value::Integer(id), Value::Point(point)] = row.as_slice() else {
                    return Err(SessionError::Engine {
                        message: "Expected an id and a point from the area search.".into(),
                    });
                };
                matches.examined += 1;
                if point.is_geographic() && ring.contains(LonLat::new(point.x, point.y)) {
                    matches.ids.push(*id);
                }
            }
            if page.rows.len() < PAGE {
                return Ok(matches);
            }
        }
    }
}
