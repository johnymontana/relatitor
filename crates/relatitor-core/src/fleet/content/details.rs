//! Pairwise overlap counts, value frequencies, and named vector comparisons.

use super::{Column, Facts, Mode, Named, Report};
use crate::{session::CancelToken, vectors};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Score {
    pub shared: usize,
    /// Number of distinct keys in the union. Vector comparisons use only
    /// comparable shared names and report their mean rebounded cosine.
    pub union: usize,
    pub percent: f64,
}

/// Evidence behind one oriented cell of a content comparison.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Coverage {
    Unavailable,
    BothEmpty,
    LeftEmpty,
    RightEmpty,
    OnlyNullShared,
    NoEligibleVectors,
    NoComparablePairs,
    Measured(Score),
}

impl Coverage {
    pub fn label(self) -> String {
        match self {
            Self::Unavailable => "Unavailable".into(),
            Self::BothEmpty => "Both empty".into(),
            Self::LeftEmpty => "Left empty".into(),
            Self::RightEmpty => "Right empty".into(),
            Self::OnlyNullShared => "Only NULL in common".into(),
            Self::NoEligibleVectors => "No eligible vectors".into(),
            Self::NoComparablePairs => "No comparable pairs".into(),
            Self::Measured(score) => format!("{} · {:.1}%", score.shared, score.percent),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Shared,
    LeftOnly,
    RightOnly,
}
impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Shared => "Shared",
            Self::LeftOnly => "Left only",
            Self::RightOnly => "Right only",
        }
    }
}

pub struct Detail {
    pub key: String,
    pub left: String,
    pub right: String,
    pub group: Group,
    pub similarity: Option<f64>,
    pub note: String,
}

fn overlap<K: Ord, V>(a: &BTreeMap<K, V>, b: &BTreeMap<K, V>) -> Score {
    let shared = a.keys().filter(|k| b.contains_key(k)).count();
    let union = a.len() + b.len() - shared;
    let percent = if union == 0 {
        100.
    } else {
        100. * shared as f64 / union as f64
    };
    Score {
        shared,
        union,
        percent,
    }
}

fn similarity(a: &Named, b: &Named) -> Result<f64, &'static str> {
    if a.count > 1 || b.count > 1 {
        return Err("Duplicate name");
    }
    let (Some(a), Some(b)) = (&a.vector, &b.vector) else {
        return Err("No vector");
    };
    vectors::compare(a, b)
        .ok_or("Different dimensions")?
        .similarity
        .ok_or("No direction")
}

fn score(a: &Facts, b: &Facts, mode: Mode) -> Option<Score> {
    match mode {
        Mode::Names => Some(overlap(&a.names, &b.names)),
        Mode::Relationships => Some(overlap(&a.edges, &b.edges)),
        Mode::Values => Some(overlap(&a.values, &b.values)),
        Mode::Vectors => {
            let mut shared = 0;
            let mut sum = 0.;
            for (name, left) in &a.names {
                if let Some(right) = b.names.get(name)
                    && let Ok(value) = similarity(left, right)
                {
                    shared += 1;
                    sum += value;
                }
            }
            (shared > 0).then(|| Score {
                shared,
                union: overlap(&a.names, &b.names).union,
                percent: 100. * sum / shared as f64,
            })
        }
    }
}

pub(super) fn matrix(
    columns: &[Column],
    mode: Mode,
    cancel: &CancelToken,
) -> Result<Vec<Vec<Option<Score>>>, String> {
    let mut matrix = vec![vec![None; columns.len()]; columns.len()];
    for (i, left) in columns.iter().enumerate() {
        for (j, right) in columns.iter().enumerate().skip(i) {
            if cancel.is_cancelled() {
                return Err("Stopped.".into());
            }
            if let (Ok(a), Ok(b)) = (&left.facts, &right.facts) {
                let mut value = score(a, b, mode);
                // A store equals itself even if there are no eligible vectors.
                // Preserve the zero pair count, and never impute an off-diagonal score.
                if i == j {
                    value
                        .get_or_insert(Score {
                            shared: 0,
                            union: a.names.len(),
                            percent: 100.,
                        })
                        .percent = 100.;
                }
                matrix[i][j] = value;
                matrix[j][i] = value;
            }
        }
    }
    Ok(matrix)
}

fn pair<K: Ord, V>(
    a: &BTreeMap<K, V>,
    b: &BTreeMap<K, V>,
    key: impl Fn(&K) -> String,
    display: impl Fn(&V, bool) -> String,
) -> Vec<Detail> {
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    keys.into_iter()
        .map(|k| {
            let (x, y) = (a.get(k), b.get(k));
            let group = match (x, y) {
                (None, _) => Group::RightOnly,
                (_, None) => Group::LeftOnly,
                _ => Group::Shared,
            };
            Detail {
                key: key(k),
                left: x.map_or_else(|| "—".into(), |v| display(v, true)),
                right: y.map_or_else(|| "—".into(), |v| display(v, false)),
                group,
                similarity: None,
                note: group.label().into(),
            }
        })
        .collect()
}

impl Report {
    fn pair_facts(&self, left: usize, right: usize) -> Option<(&Facts, &Facts)> {
        let read = |i: usize| self.columns.get(i)?.facts.as_ref().ok();
        Some((read(left)?, read(right)?))
    }

    /// Classify a cell without rebuilding its detail rows or rescanning vectors.
    pub fn coverage(&self, left: usize, right: usize) -> Coverage {
        let Some((a, b)) = self.pair_facts(left, right) else {
            return Coverage::Unavailable;
        };
        let Some(score) = self.matrix[left][right] else {
            return Coverage::NoComparablePairs;
        };
        let (left_empty, right_empty) = match self.mode {
            Mode::Names => (a.names.is_empty(), b.names.is_empty()),
            Mode::Relationships => (a.edges.is_empty(), b.edges.is_empty()),
            Mode::Values
                if score.shared == 1
                    && a.profile.non_null < a.profile.nodes
                    && b.profile.non_null < b.profile.nodes =>
            {
                return Coverage::OnlyNullShared;
            }
            Mode::Values => (a.values.is_empty(), b.values.is_empty()),
            Mode::Vectors if score.shared == 0 => return Coverage::NoEligibleVectors,
            Mode::Vectors => return Coverage::Measured(score),
        };
        match (left_empty, right_empty) {
            (true, true) => Coverage::BothEmpty,
            (true, false) => Coverage::LeftEmpty,
            (false, true) => Coverage::RightEmpty,
            (false, false) => Coverage::Measured(score),
        }
    }

    /// Shared and unique lists for either direction of a matrix cell.
    /// Make the list off the UI thread, then draw only visible rows.
    pub fn details(&self, left: usize, right: usize) -> Vec<Detail> {
        let Some((a, b)) = self.pair_facts(left, right) else {
            return vec![];
        };
        match self.mode {
            Mode::Names => pair(&a.names, &b.names, Clone::clone, |v, _| {
                if v.count > 1 {
                    format!("{} · duplicate", v.count)
                } else {
                    "1".into()
                }
            }),
            Mode::Relationships => pair(
                &a.edges,
                &b.edges,
                |(start, kind, end)| format!("{start} —[{kind}]→ {end}"),
                |count, _| count.to_string(),
            ),
            Mode::Values => pair(
                &a.values,
                &b.values,
                |key| {
                    a.values
                        .get(key)
                        .or_else(|| b.values.get(key))
                        .map(|v| v.0.clone())
                        .unwrap_or_default()
                },
                |(_, n), left| {
                    let total = if left {
                        a.profile.nodes
                    } else {
                        b.profile.nodes
                    };
                    format!("{n} · {:.1}%", 100. * *n as f64 / total as f64)
                },
            ),
            Mode::Vectors => {
                let mut rows = pair(&a.names, &b.names, Clone::clone, |entry, _| {
                    if entry.count > 1 {
                        return format!("{} · duplicate", entry.count);
                    }
                    match &entry.vector {
                        None => "No vector".into(),
                        Some(v) if v.iter().all(|&x| x == 0.) => "Zero vector".into(),
                        Some(v) => format!("{} dimensions", v.len()),
                    }
                });
                for row in &mut rows {
                    if let (Some(x), Some(y)) = (a.names.get(&row.key), b.names.get(&row.key)) {
                        match similarity(x, y) {
                            Ok(value) => {
                                row.similarity = Some(value);
                                row.note = format!("Similarity · {value:.4}");
                            }
                            Err(note) => row.note = note.into(),
                        }
                    }
                }
                rows
            }
        }
    }
}

#[test]
fn comparison_coverage_uses_the_mapped_set_on_each_side() {
    use crate::result::Value;

    let columns = ["Ada", "Ben", "Ada", ""]
        .into_iter()
        .map(|name| {
            let mut facts = Facts::default();
            facts
                .add(Mode::Names, false, &[Value::String(name.into())])
                .unwrap();
            Column {
                name: name.into(),
                path: Default::default(),
                queries: vec![],
                schema: None,
                facts: Ok(facts),
            }
        })
        .collect::<Vec<_>>();
    let mode = Mode::Names;
    let mut report = Report {
        mode,
        matrix: matrix(&columns, mode, &CancelToken::new()).unwrap(),
        columns,
    };
    assert_eq!(report.coverage(0, 3), Coverage::RightEmpty);
    assert_eq!(report.coverage(3, 0), Coverage::LeftEmpty);
    assert_eq!(report.coverage(3, 3), Coverage::BothEmpty);
    assert_eq!(report.coverage(0, 1).label(), "0 · 0.0%");
    assert_eq!(report.coverage(0, 2).label(), "1 · 100.0%");

    // Populated names do not imply a populated relationship set.
    report.mode = Mode::Relationships;
    report.matrix = matrix(&report.columns, report.mode, &CancelToken::new()).unwrap();
    assert_eq!(report.matrix[0][1].unwrap().percent, 100.);
    assert_eq!(report.coverage(0, 1), Coverage::BothEmpty);
    assert_eq!(report.coverage(0, 1).label(), "Both empty");
    assert!(report.details(0, 1).is_empty());
}

#[test]
fn comparison_fields_keep_null_counts_and_distinguish_null_only_from_empty() {
    use crate::result::Value;
    let mode = Mode::Values;
    let columns: Vec<_> = [
        vec![],
        vec![Value::Null],
        vec![Value::Null, Value::Integer(1)],
        vec![Value::String("NULL".into())],
    ]
    .into_iter()
    .map(|values| {
        let mut facts = Facts::default();
        for value in values {
            facts.add(mode, false, &[Value::Null, value]).unwrap();
        }
        Column {
            name: String::new(),
            path: Default::default(),
            schema: None,
            queries: vec![],
            facts: Ok(facts),
        }
    })
    .collect();
    let report = Report {
        mode,
        matrix: matrix(&columns, mode, &CancelToken::new()).unwrap(),
        columns,
    };
    assert_eq!(report.coverage(0, 0), Coverage::BothEmpty);
    assert_eq!(report.coverage(0, 1), Coverage::LeftEmpty);
    assert_eq!(report.coverage(1, 1), Coverage::OnlyNullShared);
    assert_eq!(report.coverage(1, 2).label(), "Only NULL in common");
    assert_eq!(report.coverage(1, 3).label(), "0 · 0.0%");
    assert_eq!(report.coverage(2, 2).label(), "2 · 100.0%");
    assert_eq!(
        report.columns[1].facts.as_ref().unwrap().profile.non_null,
        0
    );
    let sparse = &report.columns[2].facts.as_ref().unwrap().profile;
    assert_eq!((sparse.non_null, sparse.nodes), (1, 2));
    let details = report.details(1, 2);
    let row = details.iter().find(|r| r.key == "NULL").unwrap();
    assert_eq!(
        (row.left.as_str(), row.right.as_str()),
        ("1 · 100.0%", "1 · 50.0%")
    );
}
