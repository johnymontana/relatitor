//! Block power iteration with a final Rayleigh–Ritz step. Iterate four
//! directions together to separate the leading pair from close neighbours.
//! Neither the d×d covariance matrix nor an n×n distances matrix is built.
//! Eight fixed passes and fixed starting directions keep runs reproducible.

use super::{CancelToken, Progress, Projection, SessionError, check, next};

const WIDTH: usize = 4;
const PASSES: usize = 8;
type Block = [f64; WIDTH];

fn scores(row: &[f64], basis: &[Block]) -> Block {
    let mut out = [0.; WIDTH];
    for (&x, w) in row.iter().zip(basis) {
        for (y, v) in out.iter_mut().zip(w) {
            *y += x * v;
        }
    }
    out
}

// Modified Gram-Schmidt. Discard a direction exhausted by a lower-rank
// matrix instead of amplifying roundoff into another principal component.
fn orthonormalize(basis: &mut [Block]) {
    let mut largest: f64 = 0.;
    for i in 0..WIDTH {
        let norm = basis.iter().map(|b| b[i] * b[i]).sum::<f64>().sqrt();
        largest = largest.max(norm);
        let scale = if norm > largest * 1e-12 {
            norm.recip()
        } else {
            0.
        };
        for b in &mut *basis {
            b[i] *= scale;
        }
        for j in i + 1..WIDTH {
            let dot = basis.iter().map(|b| b[i] * b[j]).sum::<f64>();
            for b in &mut *basis {
                b[j] -= dot * b[i];
            }
        }
    }
}

// One-sided Jacobi rotations of the small projected matrix diagonalize
// its covariance. The rotated columns are the scores, already scaled.
fn rotate(projected: &mut [Block], cancel: &CancelToken) -> Result<(), SessionError> {
    for _ in 0..12 {
        check(cancel)?;
        let mut changed = false;
        for i in 0..WIDTH {
            for j in i + 1..WIDTH {
                let (mut a, mut b, mut cross) = (0., 0., 0.);
                for s in &*projected {
                    a += s[i] * s[i];
                    b += s[j] * s[j];
                    cross += s[i] * s[j];
                }
                if cross.abs() <= 1e-12 * (a * b).sqrt() {
                    continue;
                }
                let (sin, cos) = (0.5 * (2. * cross).atan2(b - a)).sin_cos();
                for s in &mut *projected {
                    (s[i], s[j]) = (cos * s[i] - sin * s[j], sin * s[i] + cos * s[j]);
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(())
}

pub(super) fn reduce(
    rows: &mut [Vec<f64>],
    plot: &mut Projection,
    cancel: &CancelToken,
    progress: &mut impl FnMut(Progress),
) -> Result<(), SessionError> {
    if rows.len() < 2 {
        return Ok(());
    }
    // Normalize the overall scale for numerical range, without changing
    // relative feature scales. Subtract an anchor before computing means
    // so a column of identical floating-point inputs has zero variance.
    let mut scale: f64 = 0.;
    for row in &*rows {
        check(cancel)?;
        for x in row {
            scale = scale.max(x.abs());
        }
    }
    let anchor: Vec<_> = rows[0].iter().map(|v| v / scale).collect();
    let dimensions = anchor.len();
    let mut mean = vec![0.; dimensions];
    for row in &mut *rows {
        check(cancel)?;
        for ((x, &origin), sum) in row.iter_mut().zip(&anchor).zip(&mut mean) {
            *x = *x / scale - origin;
            *sum += *x;
        }
    }
    for v in &mut mean {
        *v /= rows.len() as f64;
    }
    let mut total = 0.;
    for row in &mut *rows {
        check(cancel)?;
        for (x, avg) in row.iter_mut().zip(&mean) {
            *x -= avg;
            total += *x * *x;
        }
    }
    if total == 0. {
        return Ok(());
    }
    let mut seed = 27;
    let mut basis: Vec<Block> = (0..dimensions)
        .map(|_| {
            std::array::from_fn(|_| (next(&mut seed) >> 11) as f64 / ((1u64 << 53) as f64) - 0.5)
        })
        .collect();
    orthonormalize(&mut basis);
    let mut next_basis = vec![[0.; WIDTH]; dimensions];
    for pass in 1..=PASSES {
        progress(Progress::Projecting {
            pass,
            passes: PASSES,
        });
        next_basis.fill([0.; WIDTH]);
        for row in &*rows {
            check(cancel)?;
            let score = scores(row, &basis);
            for (&value, w) in row.iter().zip(&mut next_basis) {
                for (v, s) in w.iter_mut().zip(score) {
                    *v += value * s;
                }
            }
        }
        orthonormalize(&mut next_basis);
        std::mem::swap(&mut basis, &mut next_basis);
    }
    let mut projected = Vec::with_capacity(rows.len());
    for row in rows {
        check(cancel)?;
        projected.push(scores(row, &basis));
    }
    rotate(&mut projected, cancel)?;
    let mut axes: [(usize, f64); WIDTH] =
        std::array::from_fn(|i| (i, projected.iter().map(|s| s[i] * s[i]).sum::<f64>()));
    axes.sort_by(|a, b| b.1.total_cmp(&a.1));
    plot.variance = [(axes[0].1 / total).min(1.), (axes[1].1 / total).min(1.)];
    for (point, score) in plot.points.iter_mut().zip(projected) {
        point.x = score[axes[0].0] * scale;
        point.y = score[axes[1].0] * scale;
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(SessionError::Engine {
                message: "Vector coordinates exceed the plotting range.".into(),
            });
        }
    }
    Ok(())
}
