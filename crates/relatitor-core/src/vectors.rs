//! Vector values as numbers a picture can be drawn from (issue #32, ADR-0019).
//!
//! The app draws a vector as a stripe, a quilt and a profile, with a type line
//! and health badges. Everything those pictures need that is not drawing lives
//! here, so it is tested on every platform: which values count as a vector,
//! the summary (dimension, non-zero count, norm), the colour scaling, the
//! badges, the quilt's grid, the profile's buckets, the comparison of two
//! vectors, and the text that Copy and the hover readout give.
//!
//! Both storage types are vectors: `VECTOR<type>(n)`, and a `LIST<FLOAT>` of at
//! least [`MIN_LIST_VECTOR_LEN`] items that are all floats. A shorter list, or
//! one with any item that is not a float, stays a list.
//!
//! Values that are not finite (NaN, infinity) are read as 0 everywhere a number
//! is computed: in the summary, the scaling, the profile and the comparison. No
//! badge is given for them. Copy writes them as `null`.
//!
//! The thresholds are constants: [`SPARSE_MAX_FRACTION`], [`NORM_TOLERANCE`]
//! and [`CLIP_PERCENTILE`]. They were chosen in M1 where the design gives no
//! number, and are listed in `docs/design/screens.md`, "Vector pictures".

use crate::result::{Value, Vector, VectorCoordinateType, group_thousands};

/// The fewest items a `LIST<FLOAT>` needs to be drawn as a vector. A shorter
/// list of floats, such as a point's coordinates or a pair of scores, stays a
/// list.
pub const MIN_LIST_VECTOR_LEN: usize = 8;

/// A vector is sparse when at most this share of its values is non-zero.
pub const SPARSE_MAX_FRACTION: f64 = 0.25;

/// A vector is normalized when its length is within this of 1.
pub const NORM_TOLERANCE: f64 = 0.01;

/// The colour scale ends at this percentile of the non-zero magnitudes, so one
/// outlier does not wash out every other value.
pub const CLIP_PERCENTILE: f64 = 0.99;

/// The fewest non-zero values for which [`CLIP_PERCENTILE`] is used. With fewer,
/// the scale ends at the largest magnitude.
pub const CLIP_MIN_VALUES: usize = 100;

/// The number of bars in a profile.
pub const PROFILE_BUCKETS: usize = 96;

/// How a vector is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VectorStorage {
    /// A `VECTOR<type>(n)`.
    Vector(VectorCoordinateType),
    /// A `LIST<FLOAT>`.
    List,
}

/// A value read as a vector: how it is stored, and its values as `f64`.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorData {
    pub storage: VectorStorage,
    pub values: Vec<f64>,
}

impl VectorData {
    /// A `VECTOR`, or a `LIST` of at least [`MIN_LIST_VECTOR_LEN`] floats.
    /// Anything else is `None`.
    pub fn from_value(value: &Value) -> Option<VectorData> {
        match value {
            Value::Vector(vector) => Some(Self::from_vector(vector)),
            Value::List(items) if items.len() >= MIN_LIST_VECTOR_LEN => items
                .iter()
                .map(|item| match item {
                    Value::Float(x) => Some(*x),
                    _ => None,
                })
                .collect::<Option<Vec<f64>>>()
                .map(|values| VectorData {
                    storage: VectorStorage::List,
                    values,
                }),
            _ => None,
        }
    }

    /// A `VECTOR`'s values.
    pub fn from_vector(vector: &Vector) -> VectorData {
        VectorData {
            storage: VectorStorage::Vector(vector.coordinate_type),
            values: vector.to_f64(),
        }
    }

    /// The number of values.
    pub fn dimension(&self) -> usize {
        self.values.len()
    }

    /// The type as Cypher names it: `VECTOR<FLOAT32>(1536)` or `LIST<FLOAT>(8)`.
    pub fn type_name(&self) -> String {
        match self.storage {
            VectorStorage::Vector(kind) => format!("VECTOR<{}>({})", kind.name(), self.dimension()),
            VectorStorage::List => format!("LIST<FLOAT>({})", self.dimension()),
        }
    }
}

/// A value, or 0 when it is not finite.
fn finite(value: f64) -> f64 {
    if value.is_finite() { value } else { 0. }
}

/// What a vector's pictures and badges are drawn from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VectorSummary {
    /// The number of values.
    pub dimension: usize,
    /// The number of finite values that are not zero.
    pub non_zero: usize,
    /// The Euclidean length.
    pub norm: f64,
    /// The magnitude at which the colour scale ends: [`CLIP_PERCENTILE`] of
    /// the non-zero magnitudes, or the largest when there are fewer than
    /// [`CLIP_MIN_VALUES`]. 1 when every value is zero.
    pub clip: f64,
}

/// The summary of `values`. See [`VectorSummary`].
pub fn summary(values: &[f64]) -> VectorSummary {
    let mut magnitudes: Vec<f64> = values
        .iter()
        .map(|&v| finite(v).abs())
        .filter(|&m| m > 0.)
        .collect();
    let norm = values
        .iter()
        .map(|&v| finite(v) * finite(v))
        .sum::<f64>()
        .sqrt();
    let non_zero = magnitudes.len();
    let clip = if magnitudes.is_empty() {
        1.
    } else if magnitudes.len() < CLIP_MIN_VALUES {
        magnitudes.iter().copied().fold(0., f64::max)
    } else {
        magnitudes.sort_by(f64::total_cmp);
        // The nearest-rank percentile.
        let rank = (CLIP_PERCENTILE * magnitudes.len() as f64).ceil() as usize;
        magnitudes[rank.clamp(1, magnitudes.len()) - 1]
    };
    VectorSummary {
        dimension: values.len(),
        non_zero,
        norm: if norm.is_finite() { norm } else { 0. },
        clip: if clip.is_finite() && clip > 0. {
            clip
        } else {
            1.
        },
    }
}

/// `value` on the colour scale: -1 is the strong end of the negative arm, 0
/// the middle, 1 the strong end of the positive arm. Symmetric around zero;
/// a magnitude beyond `clip` is clamped.
pub fn scaled(value: f64, clip: f64) -> f32 {
    let clip = if clip.is_finite() && clip > 0. {
        clip
    } else {
        1.
    };
    (finite(value) / clip).clamp(-1., 1.) as f32
}

/// A health badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VectorBadge {
    /// At most [`SPARSE_MAX_FRACTION`] of the values are non-zero.
    Sparse,
    /// Every value is zero: the vector has no direction.
    AllZero,
    /// The length is further than [`NORM_TOLERANCE`] from 1.
    NotNormalized,
    /// The dimension is not the one the vector index expects.
    WrongDimension { expected: usize, found: usize },
}

impl VectorBadge {
    /// The badge's words.
    pub fn label(&self) -> String {
        match self {
            VectorBadge::Sparse => "Sparse".into(),
            VectorBadge::AllZero => "All zero".into(),
            VectorBadge::NotNormalized => "Not normalized".into(),
            VectorBadge::WrongDimension { expected, found } => {
                format!("Wrong dimension · {found}, index expects {expected}")
            }
        }
    }

    /// Whether the badge is a warning rather than a fact.
    pub fn is_warning(&self) -> bool {
        matches!(
            self,
            VectorBadge::AllZero | VectorBadge::WrongDimension { .. }
        )
    }
}

/// The badges for a vector. `expected_dimension` is the dimension of the vector
/// index on the property, when there is one. An all-zero vector is neither
/// sparse nor "not normalized": it is only all zero. A vector with no values
/// gets no badge but a wrong dimension.
pub fn badges(summary: &VectorSummary, expected_dimension: Option<usize>) -> Vec<VectorBadge> {
    let mut out = Vec::new();
    if summary.dimension > 0 {
        if summary.non_zero == 0 {
            out.push(VectorBadge::AllZero);
        } else {
            if summary.non_zero as f64 <= SPARSE_MAX_FRACTION * summary.dimension as f64 {
                out.push(VectorBadge::Sparse);
            }
            if (summary.norm - 1.).abs() > NORM_TOLERANCE {
                out.push(VectorBadge::NotNormalized);
            }
        }
    }
    if let Some(expected) = expected_dimension
        && expected != summary.dimension
    {
        out.push(VectorBadge::WrongDimension {
            expected,
            found: summary.dimension,
        });
    }
    out
}

/// The quilt's grid for `dimension` values, as (columns, rows): three columns
/// for every two rows, so 384 values make 24 by 16 and 1,536 make 48 by 32.
/// Other dimensions take the nearest 3:2 grid that holds them all, with the
/// last row part filled.
pub fn quilt_grid(dimension: usize) -> (usize, usize) {
    if dimension == 0 {
        return (0, 0);
    }
    let columns = ((dimension as f64 * 1.5).sqrt().ceil() as usize).clamp(1, dimension);
    (columns, dimension.div_ceil(columns))
}

/// The profile's bars: the mean of each of [`PROFILE_BUCKETS`] runs of values,
/// in order. A vector with fewer values has one bar per value.
pub fn profile(values: &[f64]) -> Vec<f64> {
    let n = values.len();
    if n <= PROFILE_BUCKETS {
        return values.iter().map(|&v| finite(v)).collect();
    }
    (0..PROFILE_BUCKETS)
        .map(|bucket| {
            let start = bucket * n / PROFILE_BUCKETS;
            let end = (bucket + 1) * n / PROFILE_BUCKETS;
            let run = &values[start..end];
            run.iter().map(|&v| finite(v)).sum::<f64>() / run.len() as f64
        })
        .collect()
}

/// Two vectors side by side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Comparison {
    /// The dimensions where both are non-zero.
    pub shared_non_zero: usize,
    /// Cosine similarity on Relate's rebounded scale, `(cos + 1) / 2`: 1.0 is
    /// identical, 0.5 orthogonal, 0.0 opposite. `None` when either vector is
    /// all zero, which has no direction.
    pub similarity: Option<f64>,
}

/// Compares two vectors of the same dimension; `None` when they differ.
pub fn compare(a: &[f64], b: &[f64]) -> Option<Comparison> {
    if a.len() != b.len() {
        return None;
    }
    let mut dot = 0.;
    let mut norm_a = 0.;
    let mut norm_b = 0.;
    let mut shared_non_zero = 0;
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (finite(x), finite(y));
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
        if x != 0. && y != 0. {
            shared_non_zero += 1;
        }
    }
    let length = norm_a.sqrt() * norm_b.sqrt();
    let similarity =
        (length > 0. && length.is_finite()).then(|| ((dot / length).clamp(-1., 1.) + 1.) / 2.);
    Some(Comparison {
        shared_non_zero,
        similarity,
    })
}

/// Fleet accepts numeric lists of any length as well as VECTOR values.
/// Do not use the picture renderer's non-finite-to-zero convention for scores.
pub(crate) fn comparable(value: &Value) -> Option<Vec<f64>> {
    value
        .vector_coordinates()
        .filter(|v| !v.is_empty() && v.iter().all(|x| x.is_finite()))
}

/// The same eligibility failures and rebounded cosine on desktop and Wasm.
pub(crate) fn similarity(a: &[f64], b: &[f64]) -> Result<f64, &'static str> {
    compare(a, b)
        .ok_or("Different dimensions")?
        .similarity
        .ok_or("No direction")
}

/// The pairs of vector properties that hold the same values, by name, in the
/// order given. The storage type does not matter: a `VECTOR` and a
/// `LIST<FLOAT>` with the same values are identical.
pub fn identical_pairs<'a>(properties: &[(&'a str, &Value)]) -> Vec<(&'a str, &'a str)> {
    let vectors: Vec<(&'a str, Vec<f64>)> = properties
        .iter()
        .filter_map(|(name, value)| VectorData::from_value(value).map(|data| (*name, data.values)))
        .collect();
    let mut pairs = Vec::new();
    for (i, (a, left)) in vectors.iter().enumerate() {
        for (b, right) in &vectors[i + 1..] {
            let same = left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(x, y)| x == y || (x.is_nan() && y.is_nan()));
            if same {
                pairs.push((*a, *b));
            }
        }
    }
    pairs
}

/// The type line: `VECTOR<FLOAT32>(1536) · 16 non-zero · norm 1.00`.
pub fn type_line(data: &VectorData, summary: &VectorSummary) -> String {
    format!(
        "{} · {} non-zero · norm {:.2}",
        data.type_name(),
        group_thousands(summary.non_zero),
        summary.norm
    )
}

/// The hover readout for one value: `dim 412 · 0.0731`. Dimensions count from
/// 0, as Cypher list indexes do.
pub fn readout(index: usize, value: f64) -> String {
    let shown = if value.is_nan() {
        "NaN".to_owned()
    } else if value.is_infinite() {
        if value > 0. { "Infinity" } else { "-Infinity" }.to_owned()
    } else if value != 0. && (value.abs() < 1e-4 || value.abs() >= 1e6) {
        format!("{value:.3e}")
    } else {
        format!("{value:.4}")
    };
    format!("dim {index} · {shown}")
}

/// The raw array, as Copy gives it: JSON numbers in order. Values stored as
/// 32-bit or smaller floats are written at that precision, so `0.12` stays
/// `0.12`; integers are written as integers. Values that are not finite are
/// written as `null`, which JSON has for them.
pub fn raw_array(data: &VectorData) -> String {
    let narrow = matches!(
        data.storage,
        VectorStorage::Vector(
            VectorCoordinateType::Float32
                | VectorCoordinateType::Float16
                | VectorCoordinateType::BFloat16
        )
    );
    let integer = matches!(data.storage, VectorStorage::Vector(kind) if kind.is_integer());
    // Rust's `Debug` form of a float is the shortest text that reads back to
    // the same value, with an exponent for very large and very small ones:
    // valid JSON in every case.
    let items: Vec<String> = data
        .values
        .iter()
        .map(|&v| {
            if !v.is_finite() {
                "null".to_owned()
            } else if integer {
                format!("{}", v as i64)
            } else if narrow {
                format!("{:?}", v as f32)
            } else {
                format!("{v:?}")
            }
        })
        .collect();
    format!("[{}]", items.join(", "))
}

#[cfg(test)]
mod tests;
