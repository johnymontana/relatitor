//! One pass over a label's sample. Every rule records distinct example ids.
//! A partial pass is discarded and reported as skipped on timeout.
use std::collections::{BTreeMap, BTreeSet};

use crate::basemap::projection::{LonLat, distance_m};
use crate::catalog::{EVIDENCE_ROWS, EntityKind, Evidence, Finding, FindingKind};
use crate::cypher::quote_name;
use crate::explore::time::parse_text_date;
use crate::result::{Node, ResultSet, Value};
use crate::search::NAME_LIKE;
use crate::session::{Params, SessionError};
use crate::vectors::{SPARSE_MAX_FRACTION, VectorData};

const MIN_DISTRIBUTION: usize = 4;
const MIN_DATE_GAP_YEARS: u64 = 5;
const CLUSTER_METRES: f64 = 250_000.;
const OUTLIER_METRES: f64 = 1_000_000.;
const MAX_NAME_BYTES: usize = 512;

#[derive(Default)]
struct Hits(BTreeMap<(FindingKind, String), BTreeSet<i64>>);

impl Hits {
    fn record(&mut self, kind: FindingKind, property: &str, id: i64) {
        self.0
            .entry((kind, property.into()))
            .or_default()
            .insert(id);
    }

    fn findings(self, label: &str) -> Vec<Finding> {
        let statement = format!(
            "MATCH (x:{}) WHERE id(x) IN $ids RETURN x LIMIT {EVIDENCE_ROWS}",
            quote_name(label)
        );
        self.0
            .into_iter()
            .map(|((kind, subject), ids)| Finding {
                kind,
                subject,
                label: label.into(),
                entity: EntityKind::Node,
                count: Some(ids.len() as u64),
                evidence: Evidence {
                    statement: statement.clone(),
                    params: Params::from([(
                        "ids".into(),
                        Value::List(ids.into_iter().map(Value::Integer).collect()),
                    )]),
                },
            })
            .collect()
    }
}

#[derive(Default)]
struct Sample<'a> {
    hits: Hits,
    ids: BTreeSet<i64>,
    present: BTreeMap<&'a str, BTreeSet<i64>>,
    names: BTreeMap<(&'a str, String), BTreeMap<&'a str, Vec<i64>>>,
    dates: BTreeMap<&'a str, Vec<(i64, i64)>>,
    points: BTreeMap<(&'a str, Group), Vec<(i64, LonLat)>>,
}

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
enum Group {
    Stem(String),
    Parent(i64),
}

fn name(key: &str, text: &str) -> bool {
    text.len() <= MAX_NAME_BYTES
        && !text.trim().is_empty()
        && (NAME_LIKE
            .iter()
            .any(|candidate| key.eq_ignore_ascii_case(candidate))
            || key.ends_with("Name")
            || key.ends_with("_name"))
}

impl<'a> Sample<'a> {
    fn node(
        &mut self,
        n: &'a Node,
        connected: bool,
        parents: &[Value],
        check: &impl Fn() -> Result<(), SessionError>,
    ) -> Result<(), SessionError> {
        self.ids.insert(n.id);
        if !connected {
            self.hits.record(FindingKind::Isolated, "", n.id);
        }
        let mut groups = BTreeSet::new();
        for parent in parents {
            if let Value::Integer(id) = parent {
                groups.insert(Group::Parent(*id));
            }
        }
        for (key, value) in &n.properties {
            if let Value::String(text) = value
                && name(key, text)
            {
                let folded = text.to_lowercase();
                let normalized: String = folded.chars().filter(|c| !c.is_whitespace()).collect();
                self.names
                    .entry((key, normalized))
                    .or_default()
                    .entry(text)
                    .or_default()
                    .push(n.id);
                if let Some(stem) = folded
                    .split(|c: char| !c.is_alphabetic())
                    .find(|s| s.chars().count() >= 3)
                {
                    groups.insert(Group::Stem(stem.to_owned()));
                }
            }
        }

        let mut vectors: Vec<(&str, Vec<f64>)> = Vec::new();
        for (key, value) in &n.properties {
            check()?;
            if matches!(value, Value::Null) {
                continue;
            }
            self.present.entry(key).or_default().insert(n.id);
            if let Some(vector) = VectorData::from_value(value) {
                let non_zero = vector.values.iter().filter(|v| **v != 0.).count();
                if non_zero == 0 && !vector.values.is_empty() {
                    self.hits.record(FindingKind::ZeroVector, key, n.id);
                } else if non_zero > 0
                    && non_zero as f64 <= SPARSE_MAX_FRACTION * vector.values.len() as f64
                {
                    self.hits.record(FindingKind::SparseVector, key, n.id);
                }
                for (other, values) in &vectors {
                    check()?;
                    if values == &vector.values {
                        let pair = format!("{} and {}", quote_name(other), quote_name(key));
                        self.hits.record(FindingKind::IdenticalVectors, &pair, n.id);
                    }
                }
                vectors.push((key, vector.values));
            }
            if let Value::Point(point) = value
                && point.is_geographic()
            {
                if point.x == 0. && point.y == 0. {
                    self.hits.record(FindingKind::OriginPoint, key, n.id);
                } else {
                    for group in &groups {
                        self.points
                            .entry((key, group.clone()))
                            .or_default()
                            .push((n.id, LonLat::new(point.x, point.y)));
                    }
                }
            }
            let day = match value {
                Value::Date(d) => Some(*d),
                Value::DateTime(t) => Some(t.date),
                Value::LocalDateTime(t) => Some(t.date),
                Value::String(text) => parse_text_date(text).inspect(|_| {
                    self.hits.record(FindingKind::TextDate, key, n.id);
                }),
                _ => None,
            };
            if let Some(date) = day {
                self.dates.entry(key).or_default().push((n.id, date.year));
            }
        }
        Ok(())
    }

    fn finish(
        mut self,
        label: &str,
        check: &impl Fn() -> Result<(), SessionError>,
    ) -> Result<Vec<Finding>, SessionError> {
        for ((key, _), spellings) in self.names {
            check()?;
            for ids in spellings.values() {
                for &id in ids {
                    if ids.len() >= 2 {
                        self.hits.record(FindingKind::DuplicateName, key, id);
                    }
                    if spellings.len() >= 2 {
                        self.hits.record(FindingKind::NameVariant, key, id);
                    }
                }
            }
        }
        for (key, present) in self.present {
            check()?;
            if self.ids.len() >= MIN_DISTRIBUTION && present.len() * 2 < self.ids.len() {
                for id in self.ids.difference(&present) {
                    self.hits.record(FindingKind::MissingProperty, key, *id);
                }
            }
        }
        // Require both a large absolute gap and a large gap relative to the
        // typical variation, so a century-spanning label stays quiet.
        for (key, mut dates) in self.dates {
            check()?;
            if dates.len() < MIN_DISTRIBUTION {
                continue;
            }
            dates.sort_unstable_by_key(|(_, year)| *year);
            let median = dates[dates.len() / 2].1;
            let mut deviations: Vec<_> = dates
                .iter()
                .map(|(_, year)| year.abs_diff(median))
                .collect();
            deviations.sort_unstable();
            let threshold = deviations[dates.len() / 2]
                .saturating_mul(8)
                .max(MIN_DATE_GAP_YEARS);
            for (id, year) in dates {
                if year.abs_diff(median) > threshold {
                    self.hits.record(FindingKind::OutlyingDate, key, id);
                }
            }
        }
        // A majority of the group must be near one another. Distances are
        // geodesic, so a cluster may straddle the antimeridian.
        for ((key, _), points) in self.points {
            if points.len() < 3 {
                continue;
            }
            for &(_, centre) in &points {
                check()?;
                let neighbours = points
                    .iter()
                    .filter(|(_, p)| distance_m(centre, *p) <= CLUSTER_METRES)
                    .count();
                if neighbours * 2 > points.len() {
                    for &(id, p) in &points {
                        if distance_m(centre, p) > OUTLIER_METRES {
                            self.hits.record(FindingKind::DistantPoint, key, id);
                        }
                    }
                    break;
                }
            }
        }
        check()?;
        Ok(self.hits.findings(label))
    }
}

pub(super) fn check(
    label: &str,
    rows: &ResultSet,
    check: impl Fn() -> Result<(), SessionError>,
) -> Result<Vec<Finding>, SessionError> {
    let mut sample = Sample::default();
    for row in &rows.rows {
        check()?;
        let [
            Value::Node(node),
            Value::Boolean(connected),
            Value::List(parents),
        ] = row.as_slice()
        else {
            return Err(SessionError::Engine {
                message: "Unexpected findings sample".into(),
            });
        };
        sample.node(node, *connected, parents, &check)?;
    }
    sample.finish(label, &check)
}
