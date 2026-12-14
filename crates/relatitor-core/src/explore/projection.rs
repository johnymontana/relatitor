//! Two-dimensional PCA for the Vectors lens (#91, ADR-0027).
//! Read ordered batches on the session thread and retain a deterministic
//! reservoir. Every valid vector has a chance, including those at the end.
//! Only the sampled coordinates and summary go into the per-database cache.
//! Similarity must still use the original vectors through the index.

mod pca;
#[cfg(test)]
mod tests;

use crate::cypher::quote_name;
use crate::result::Value;
use crate::session::{CancelToken, Params, Pending, RunOptions, Session, SessionError};
use crate::vectors::VectorData;

pub const MAX_POINTS: usize = 20_000;
const BATCH: usize = 512;

/// The dimension is the one reported by the type profile. Outliers must
/// not decide the shape of the matrix by happening to come first.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Property {
    pub label: String,
    pub name: String,
    pub dimension: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub id: i64,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Projection {
    pub property: Property,
    pub points: Vec<Point>,
    /// Fractions of the sampled, centered variance, in descending order.
    pub variance: [f64; 2],
    /// Number of usable vectors before sampling.
    pub eligible: usize,
    pub skipped_zero: usize,
    pub skipped_dimension: usize,
    pub skipped_invalid: usize,
}

impl Projection {
    pub fn sampled(&self) -> bool {
        self.eligible > self.points.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Reading { examined: usize },
    Projecting { pass: usize, passes: usize },
    Complete,
}

/// The callback runs on the session thread, so it should only publish the
/// latest progress. Cancel using the returned pending job, including during PCA.
pub fn project(
    session: &Session,
    property: Property,
    options: RunOptions,
    mut progress: impl FnMut(Progress) + Send + 'static,
) -> Pending<Projection> {
    session.submit(move |engine, cancel| {
        let options = options.as_background();
        // A live writer may append faster than we read. Never follow it
        // beyond the largest id present at the start of this request.
        check(cancel)?;
        let bound = format!(
            "MATCH (n:{}) RETURN max(id(n)) AS lastId LIMIT 1",
            quote_name(&property.label)
        );
        let ids = engine.run(&bound, &Params::new(), &options, cancel)?;
        let last = match ids.rows.first().and_then(|row| row.first()) {
            Some(Value::Integer(n)) => *n,
            Some(Value::Null) | None => -1,
            _ => {
                return Err(SessionError::Engine {
                    message: "Unexpected id bound for vectors.".into(),
                });
            }
        };
        let query = format!(
            "MATCH (n:{}) WHERE id(n) > $after AND id(n) <= $last AND n[$key] IS NOT NULL \
            RETURN id(n) AS nodeId, n[$key] AS embedding ORDER BY nodeId LIMIT $limit",
            quote_name(&property.label)
        );
        let mut params = Params::from([
            ("key".into(), Value::String(property.name.clone())),
            ("last".into(), Value::Integer(last)),
            ("limit".into(), Value::Integer(BATCH as i64)),
        ]);
        let mut sample = Sample::new(property);
        let mut after = -1;
        let mut examined = 0;
        loop {
            check(cancel)?;
            params.insert("after".into(), Value::Integer(after));
            let batch = engine.run(&query, &params, &options, cancel)?;
            for row in &batch.rows {
                check(cancel)?;
                let [Value::Integer(id), value] = row.as_slice() else {
                    return Err(SessionError::Engine {
                        message: "Unexpected vector batch columns.".into(),
                    });
                };
                if *id <= after || *id > last {
                    return Err(SessionError::Engine {
                        message: "The vector batch did not advance.".into(),
                    });
                }
                after = *id;
                examined += 1;
                if let Some(data) = VectorData::from_value(value) {
                    sample.insert(*id, data.values)?;
                } else if let Value::List(items) = value
                    && items.len() != sample.output.property.dimension
                {
                    sample.output.skipped_dimension += 1;
                } else {
                    sample.output.skipped_invalid += 1;
                }
            }
            progress(Progress::Reading { examined });
            if batch.rows.len() < BATCH || after >= last {
                break;
            }
        }
        sample.finish(cancel, &mut progress)
    })
}

/// Project values already returned by a query using the same sampling and
/// PCA as the database lens. Used for the read-only browser result.
pub(crate) fn from_rows(
    property: Property,
    rows: impl IntoIterator<Item = (i64, Vec<f64>)>,
) -> Result<Projection, SessionError> {
    let mut sample = Sample::new(property);
    for (id, row) in rows {
        sample.insert(id, row)?;
    }
    sample.finish(&CancelToken::new(), &mut |_| {})
}

fn check(cancel: &CancelToken) -> Result<(), SessionError> {
    if cancel.is_cancelled() {
        Err(SessionError::Cancelled)
    } else {
        Ok(())
    }
}

// SplitMix64 with a fixed starting state, independent of platform and hash seeds.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

struct Sample {
    output: Projection,
    rows: Vec<Vec<f64>>,
    seed: u64,
}

impl Sample {
    fn new(property: Property) -> Self {
        Self {
            output: Projection {
                property,
                points: Vec::new(),
                variance: [0.; 2],
                eligible: 0,
                skipped_zero: 0,
                skipped_dimension: 0,
                skipped_invalid: 0,
            },
            rows: Vec::new(),
            seed: 91,
        }
    }

    fn insert(&mut self, id: i64, values: Vec<f64>) -> Result<(), SessionError> {
        let plot = &mut self.output;
        if values.len() != plot.property.dimension {
            plot.skipped_dimension += 1;
        } else if values.iter().any(|x| !x.is_finite()) {
            plot.skipped_invalid += 1;
        } else if values.iter().all(|&x| x == 0.) {
            plot.skipped_zero += 1;
        } else {
            plot.eligible += 1;
            let point = Point { id, x: 0., y: 0. };
            if self.rows.len() < MAX_POINTS {
                // Keep a malformed or unexpectedly wide field from exhausting
                // memory. 20,000 dense 1,536-dimensional rows need 235 MiB.
                if (self.rows.len() + 1).saturating_mul(values.len()) > 64 * 1024 * 1024 {
                    return Err(SessionError::Engine {
                        message: "The sampled vectors exceed 512 MiB. Choose a narrower property."
                            .into(),
                    });
                }
                self.rows.push(values);
                plot.points.push(point);
            } else {
                let slot =
                    ((u128::from(next(&mut self.seed)) * plot.eligible as u128) >> 64) as usize;
                if slot < MAX_POINTS {
                    self.rows[slot] = values;
                    plot.points[slot] = point;
                }
            }
        }
        Ok(())
    }

    fn finish(
        mut self,
        cancel: &CancelToken,
        progress: &mut impl FnMut(Progress),
    ) -> Result<Projection, SessionError> {
        check(cancel)?;
        pca::reduce(&mut self.rows, &mut self.output, cancel, progress)?;
        check(cancel)?;
        progress(Progress::Complete);
        Ok(self.output)
    }
}
