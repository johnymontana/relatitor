//! Lines between places on the Map lens (issue #51, ADR-0024), with no UI.
//!
//! - [`candidate_paths`] finds, from the schema's patterns, the paths from the
//!   map's label to a label with points: direct relationships, and paths
//!   through up to two intermediate labels, in either direction. It never
//!   offers a path the schema lacks.
//! - [`lines_statement`] compiles one bounded, read-only statement for a
//!   path: the pairs of places it joins, each with how many paths join them,
//!   the most first. Labels and types go in only through
//!   [`quote_name`]; ids, property names and the limit are parameters.
//!   [`load_pairs`] runs it on the session's thread; [`pairs_of`] reads its
//!   rows.
//! - The cap on pairs ([`LINE_PAIR_LIMIT`]) is a display limit, stated in
//!   words when it applies ([`capped_words`], ADR-0048); never protection.
//! - Every line is a quadratic curve that bends to the right of its travel
//!   direction ([`bend_control`], [`arc_points`]), so direction reads without
//!   arrowheads. Its width follows its count on a square-root scale
//!   ([`line_width`]). [`line_hit`] finds the line under the pointer.
//! - [`paths_statement`] reads the paths behind one pair, for the click list;
//!   [`path_words`] writes each as text.

use std::collections::{BTreeMap, BTreeSet};

use super::Runner;
use super::filter::{CompiledFilter, FilterError, MAP_SRIDS};
use crate::basemap::projection::LonLat;
use crate::basemap::viewport::{ScreenPoint, Viewport};
use crate::catalog::SchemaPattern;
use crate::cypher::quote_name;
use crate::graph::result_view::caption_keys;
use crate::result::{Graph, Node, ResultSet, Value, group_thousands};
use crate::session::{Params, Pending, RunOptions, Session};

/// The most steps of a candidate path: a direct relationship, or a path
/// through up to two intermediate labels.
pub const MAX_STEPS: usize = 3;
/// The most candidate paths the picker lists, the shortest first.
pub const MAX_CANDIDATES: usize = 20;
/// The most pairs drawn. Provisional; a display limit, stated in words when
/// it applies, never protection (ADR-0048).
pub const LINE_PAIR_LIMIT: usize = 500;
/// How many paths behind one pair the click list shows.
pub const PATHS_SHOWN: usize = 25;
/// The thinnest and thickest line, in logical pixels.
pub const MIN_LINE: f32 = 1.0;
pub const MAX_LINE: f32 = 6.0;
/// How far a line bends: its control point is this share of the chord's
/// length away from the chord's middle.
pub const BEND: f64 = 0.2;
/// How far beside a line the pointer still hits it, in logical pixels.
pub const LINE_HIT_SLOP: f32 = 3.0;
/// How many straight pieces a line is drawn with.
pub const ARC_SEGMENTS: usize = 24;
/// The most partial paths the walk keeps at each step, so a large schema
/// stays quick. Far more than [`MAX_CANDIDATES`] needs.
const FRONTIER_CAP: usize = 10_000;

/// One relationship of a candidate path: its type, whether it is followed
/// from its start to its end (`forward`) or the other way, and the label it
/// leads to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathStep {
    pub rel_type: String,
    pub forward: bool,
    pub to: String,
}

impl PathStep {
    /// The directions in which a schema pattern can be followed from a label.
    pub(super) fn from_pattern(pattern: &SchemaPattern, from: &str) -> impl Iterator<Item = Self> {
        [
            (pattern.from == from).then(|| Self {
                rel_type: pattern.rel_type.clone(),
                forward: true,
                to: pattern.to.clone(),
            }),
            (pattern.to == from).then(|| Self {
                rel_type: pattern.rel_type.clone(),
                forward: false,
                to: pattern.from.clone(),
            }),
        ]
        .into_iter()
        .flatten()
    }

    /// A quoted relationship and its destination. The caller supplies a
    /// variable name from the statement, never a value from the store.
    pub(super) fn pattern_end(&self, name: &str) -> Result<String, FilterError> {
        if self.to.is_empty() || self.rel_type.is_empty() {
            return Err(FilterError::NoLabel);
        }
        let rel = quote_name(&self.rel_type);
        let label = quote_name(&self.to);
        Ok(if self.forward {
            format!("-[:{rel}]->({name}:{label})")
        } else {
            format!("<-[:{rel}]-({name}:{label})")
        })
    }
}

/// A path between two point-bearing labels, as the schema has it: from a
/// label, through 1 to [`MAX_STEPS`] relationships.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CandidatePath {
    pub from: String,
    pub steps: Vec<PathStep>,
}

impl CandidatePath {
    /// The label the path ends on.
    pub fn to(&self) -> &str {
        self.steps
            .last()
            .map_or(self.from.as_str(), |s| s.to.as_str())
    }

    /// The path as the picker writes it: "City -ROAD-> City", or
    /// "City <-ABOUT- Record -ABOUT-> City".
    pub fn words(&self) -> String {
        let mut words = self.from.clone();
        for step in &self.steps {
            if step.forward {
                words.push_str(&format!(" -{}-> {}", step.rel_type, step.to));
            } else {
                words.push_str(&format!(" <-{}- {}", step.rel_type, step.to));
            }
        }
        words
    }

    /// The labels between the two ends.
    fn intermediates(&self) -> impl Iterator<Item = &str> {
        let n = self.steps.len().saturating_sub(1);
        self.steps[..n].iter().map(|s| s.to.as_str())
    }
}

/// The paths from `from` to a label in `point_labels`, found by a walk over
/// the schema's `patterns` in both directions: at most `max_steps` steps
/// (clamped to [`MAX_STEPS`]), each intermediate label used once, ending on
/// a point-bearing label. Every step is a pattern of the schema, so no path
/// the schema lacks is offered. The shortest first, then by their words; at
/// most [`MAX_CANDIDATES`]. Empty when `from` has no points itself.
pub fn candidate_paths(
    patterns: &[SchemaPattern],
    point_labels: &[String],
    from: &str,
    max_steps: usize,
) -> Vec<CandidatePath> {
    let max_steps = max_steps.min(MAX_STEPS);
    if !point_labels.iter().any(|l| l == from) || max_steps == 0 {
        return Vec::new();
    }
    let patterns: BTreeSet<&SchemaPattern> = patterns.iter().collect();
    let mut found: BTreeSet<(usize, String, CandidatePath)> = BTreeSet::new();
    let mut frontier = vec![CandidatePath {
        from: from.to_owned(),
        steps: Vec::new(),
    }];
    for depth in 1..=max_steps {
        let mut next = Vec::new();
        for path in &frontier {
            let at = path.to().to_owned();
            let used: BTreeSet<&str> = path.intermediates().collect();
            // A path that goes on passes through its current end, so that
            // label becomes an intermediate and must not have been one.
            if !path.steps.is_empty() && used.contains(at.as_str()) {
                continue;
            }
            for pattern in &patterns {
                for step in PathStep::from_pattern(pattern, &at) {
                    let mut longer = path.clone();
                    longer.steps.push(step);
                    if point_labels.iter().any(|l| l == longer.to()) {
                        found.insert((depth, longer.words(), longer.clone()));
                    }
                    if depth < max_steps && next.len() < FRONTIER_CAP {
                        next.push(longer);
                    }
                }
            }
        }
        if found.len() >= MAX_CANDIDATES {
            break;
        }
        frontier = next;
    }
    found
        .into_iter()
        .map(|(_, _, path)| path)
        .take(MAX_CANDIDATES)
        .collect()
}

/// The labels of `points` (label and property, as the Map lens lists them),
/// each once, in order.
pub fn point_labels(points: &[(String, String)]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for (label, _) in points {
        if !labels.contains(label) {
            labels.push(label.clone());
        }
    }
    labels
}

/// The pattern of `path` in Cypher, with the start as `a`, the end as `b`
/// and the labels between as `x1`, `x2`. Names are quoted.
fn pattern_text(path: &CandidatePath) -> Result<String, FilterError> {
    if path.from.is_empty() || path.steps.is_empty() {
        return Err(FilterError::NoLabel);
    }
    let mut text = format!("(a:{})", quote_name(&path.from));
    let last = path.steps.len() - 1;
    for (i, step) in path.steps.iter().enumerate() {
        let name = if i == last {
            "b".to_owned()
        } else {
            format!("x{}", i + 1)
        };
        text.push_str(&step.pattern_end(&name)?);
    }
    Ok(text)
}

fn property_value(property: &str) -> Result<Value, FilterError> {
    if property.is_empty() {
        return Err(FilterError::NoProperty);
    }
    Ok(Value::String(property.to_owned()))
}

fn limit_value(limit: usize) -> Value {
    Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX))
}

/// The statement that reads the pairs of places `path` joins, starting from
/// the places `from_ids` (the places the Map lens drew that pass the shared
/// filter), each with how many paths join them, the most first. Both ends
/// must have a WGS-84 point (`from_property` on the start, `to_property` on
/// the end), and a place is never paired with itself. It reads one row more
/// than `limit`, so [`capped_words`] can tell whether the cap applied.
///
/// Labels and types go in through [`quote_name`]; the ids, the property
/// names, the SRIDs and the limit are parameters. A path with no steps, or
/// an empty name, is [`FilterError::NoLabel`].
pub fn lines_statement(
    path: &CandidatePath,
    from_property: &str,
    to_property: &str,
    from_ids: &[i64],
    limit: usize,
) -> Result<CompiledFilter, FilterError> {
    let pattern = pattern_text(path)?;
    let mut params = Params::new();
    params.insert("fromProperty".into(), property_value(from_property)?);
    params.insert("toProperty".into(), property_value(to_property)?);
    params.insert(
        "ids".into(),
        Value::List(from_ids.iter().map(|id| Value::Integer(*id)).collect()),
    );
    params.insert(
        "srids".into(),
        Value::List(
            MAP_SRIDS
                .iter()
                .map(|s| Value::Integer(i64::from(*s)))
                .collect(),
        ),
    );
    params.insert("limit".into(), limit_value(limit.saturating_add(1)));
    let statement = [
        format!("MATCH {pattern}"),
        "WHERE id(a) IN $ids AND a <> b".to_owned(),
        "WITH a, b, a[$fromProperty] AS fromPlace, b[$toProperty] AS toPlace".to_owned(),
        "WHERE fromPlace.srid IN $srids AND toPlace.srid IN $srids".to_owned(),
        "WITH a, b, fromPlace, toPlace, count(*) AS paths".to_owned(),
        "ORDER BY paths DESC, id(a), id(b) LIMIT $limit".to_owned(),
        "RETURN id(a) AS fromId, fromPlace, id(b) AS toId, toPlace, paths".to_owned(),
    ]
    .join("\n");
    Ok(CompiledFilter {
        statement,
        params,
        second_step: None,
    })
}

/// The statement that reads the paths of `path` from the place `from_id` to
/// the place `to_id`, at most `limit`, for the list a click on a line shows.
pub fn paths_statement(
    path: &CandidatePath,
    from_id: i64,
    to_id: i64,
    limit: usize,
) -> Result<CompiledFilter, FilterError> {
    let pattern = pattern_text(path)?;
    let mut params = Params::new();
    params.insert("fromId".into(), Value::Integer(from_id));
    params.insert("toId".into(), Value::Integer(to_id));
    params.insert("limit".into(), limit_value(limit));
    let statement = [
        format!("MATCH p = {pattern}"),
        "WHERE id(a) = $fromId AND id(b) = $toId".to_owned(),
        "RETURN p LIMIT $limit".to_owned(),
    ]
    .join("\n");
    Ok(CompiledFilter {
        statement,
        params,
        second_step: None,
    })
}

/// One line: two places a path joins, from start to end, and how many paths
/// join them.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    /// The start's node id, as the selection names it.
    pub from_id: String,
    pub from: LonLat,
    pub to_id: String,
    pub to: LonLat,
    pub paths: u64,
}

/// The pairs in the rows of [`lines_statement`], in order. A row whose ends
/// are not both WGS-84 points is skipped, though the statement already
/// leaves those out.
pub fn pairs_of(result: &ResultSet) -> Vec<Pair> {
    let at = |name: &str| result.column_index(name);
    let (Some(from_id), Some(from), Some(to_id), Some(to), Some(paths)) = (
        at("fromId"),
        at("fromPlace"),
        at("toId"),
        at("toPlace"),
        at("paths"),
    ) else {
        return Vec::new();
    };
    let lonlat = |value: Option<&Value>| match value {
        Some(Value::Point(p)) if p.is_geographic() && p.x.is_finite() && p.y.is_finite() => {
            Some(LonLat::new(p.x, p.y))
        }
        _ => None,
    };
    let id = |value: Option<&Value>| match value {
        Some(Value::Integer(n)) => Some(n.to_string()),
        _ => None,
    };
    result
        .rows
        .iter()
        .filter_map(|row| {
            Some(Pair {
                from_id: id(row.get(from_id))?,
                from: lonlat(row.get(from))?,
                to_id: id(row.get(to_id))?,
                to: lonlat(row.get(to))?,
                paths: match row.get(paths) {
                    Some(Value::Integer(n)) => u64::try_from(*n).unwrap_or(0),
                    _ => 0,
                },
            })
        })
        .collect()
}

/// What [`load_pairs`] read.
#[derive(Debug, Clone, PartialEq)]
pub struct LinePairs {
    /// The most paths first, at most the limit.
    pub pairs: Vec<Pair>,
    /// How many rows came back: one more than the limit when the cap applied.
    pub found: usize,
    /// The statement that ran.
    pub statement: CompiledFilter,
}

/// Runs `statement` (from [`lines_statement`] with `limit`) on the session's
/// thread and keeps at most `limit` pairs. `options` are made a background
/// read (ADR-0048): the timeout stays on, and the statement bounds its rows.
pub fn load_pairs(
    session: &Session,
    statement: CompiledFilter,
    limit: usize,
    options: RunOptions,
) -> Pending<LinePairs> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let mut runner = Runner::new(engine, &options, cancel);
        let read = runner.run(&statement.statement, statement.params.clone())?;
        runner.check()?;
        let mut pairs = pairs_of(&read);
        let found = pairs.len();
        pairs.truncate(limit);
        Ok(LinePairs {
            pairs,
            found,
            statement,
        })
    })
}

/// Runs `statement` (from [`paths_statement`]) on the session's thread and
/// writes each path it returns as text ([`path_words`]).
pub fn load_paths(
    session: &Session,
    statement: CompiledFilter,
    options: RunOptions,
) -> Pending<Vec<String>> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let mut runner = Runner::new(engine, &options, cancel);
        let read = runner.run(&statement.statement, statement.params.clone())?;
        runner.check()?;
        Ok(path_words(&read))
    })
}

/// Each path in the first column of `result` as text, its nodes by their
/// captions and its relationships by type, in the direction they point:
/// "Lisbon <-ABOUT- Record 2 -ABOUT-> Porto".
pub fn path_words(result: &ResultSet) -> Vec<String> {
    let paths: Vec<&crate::result::Path> = result
        .rows
        .iter()
        .filter_map(|row| match row.first() {
            Some(Value::Path(path)) => Some(path),
            _ => None,
        })
        .collect();
    let graph = Graph {
        nodes: paths.iter().flat_map(|p| p.nodes.iter().cloned()).collect(),
        relationships: Vec::new(),
    };
    let keys = caption_keys(&graph);
    paths
        .into_iter()
        .map(|path| {
            let mut words = String::new();
            for (i, node) in path.nodes.iter().enumerate() {
                if i > 0
                    && let Some(rel) = path.relationships.get(i - 1)
                {
                    let previous = path.nodes[i - 1].id;
                    if rel.start == previous {
                        words.push_str(&format!(" -{}-> ", rel.rel_type));
                    } else {
                        words.push_str(&format!(" <-{}- ", rel.rel_type));
                    }
                }
                words.push_str(&caption(node, &keys));
            }
            words
        })
        .collect()
}

fn caption(node: &Node, keys: &BTreeMap<String, String>) -> String {
    node.labels
        .first()
        .and_then(|label| keys.get(label))
        .and_then(|key| match node.properties.get(key) {
            Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_else(|| format!("#{}", node.id))
}

/// "500 of more than 500 pairs, the most paths first" when the statement
/// found more pairs than `limit` (it reads one more); `None` when every pair
/// is drawn. A display limit, never protection (ADR-0048).
pub fn capped_words(found: usize, limit: usize) -> Option<String> {
    (found > limit).then(|| {
        format!(
            "{} of more than {} pairs, the most paths first",
            group_thousands(limit),
            group_thousands(limit)
        )
    })
}

/// "13 pairs", "1 pair", or the cap words.
pub fn pairs_words(found: usize, limit: usize) -> String {
    capped_words(found, limit).unwrap_or_else(|| match found {
        1 => "1 pair".to_owned(),
        n => format!("{} pairs", group_thousands(n)),
    })
}

/// "1 path", "3 paths".
pub fn paths_words(n: u64) -> String {
    match n {
        1 => "1 path".to_owned(),
        n => format!(
            "{} paths",
            group_thousands(usize::try_from(n).unwrap_or(usize::MAX))
        ),
    }
}

/// The width of a line of `paths` when the most any line has is `most`: a
/// square-root scale from [`MIN_LINE`] to [`MAX_LINE`], so a line's weight
/// follows its count without the largest swallowing the rest.
pub fn line_width(paths: u64, most: u64) -> f32 {
    if most == 0 {
        return MIN_LINE;
    }
    let share = (paths as f64 / most as f64).clamp(0., 1.).sqrt() as f32;
    MIN_LINE + (MAX_LINE - MIN_LINE) * share
}

/// The control point of the quadratic curve from `from` to `to`, in screen
/// coordinates (x to the right, y down): [`BEND`] of the chord's length away
/// from its middle, on the right of the direction of travel. Every line
/// bends the same way, so a line from A to B and one from B to A bow to
/// opposite sides, and direction reads without arrowheads.
pub fn bend_control(from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let middle = ((from.0 + to.0) / 2., (from.1 + to.1) / 2.);
    // With y down, (-dy, dx) is the direction to the right of (dx, dy).
    (middle.0 - BEND * dy, middle.1 + BEND * dx)
}

/// The curve from `from` to `to` as `segments` straight pieces: the
/// quadratic Bézier through [`bend_control`], `segments + 1` points from
/// `from` to `to`.
pub fn arc_points(from: (f64, f64), to: (f64, f64), segments: usize) -> Vec<(f64, f64)> {
    let segments = segments.max(1);
    let c = bend_control(from, to);
    (0..=segments)
        .map(|i| {
            let t = i as f64 / segments as f64;
            let u = 1. - t;
            (
                u * u * from.0 + 2. * u * t * c.0 + t * t * to.0,
                u * u * from.1 + 2. * u * t * c.1 + t * t * to.1,
            )
        })
        .collect()
}

/// Project the two places as a continuous path before bending the chord.
/// Across the date line the end may be just outside the current world.
/// Paint and hit-test the same curve at each [`Viewport::copy_offsets`] shift.
pub fn arc_on_screen(viewport: &Viewport, from: LonLat, to: LonLat) -> Vec<ScreenPoint> {
    let ends = viewport.path_to_screen(&[from, to]);
    let [from, to] = ends.as_slice() else {
        return Vec::new();
    };
    arc_points((from.x, from.y), (to.x, to.y), ARC_SEGMENTS)
        .into_iter()
        .map(|(x, y)| ScreenPoint::new(x, y))
        .collect()
}

/// The line under the pointer at `at`, in screen space. `arcs` are the lines
/// as their points and widths, in the order they are painted; of those whose
/// curve passes within half their width and [`LINE_HIT_SLOP`] of the
/// pointer, the one painted last is on top and is the hit.
pub fn line_hit(arcs: &[(Vec<(f64, f64)>, f32)], at: (f64, f64)) -> Option<usize> {
    arcs.iter().rposition(|(points, width)| {
        let reach = f64::from(width / 2. + LINE_HIT_SLOP);
        points
            .windows(2)
            .any(|w| segment_distance(w[0], w[1], at) <= reach)
    })
}

/// The distance from `p` to the segment from `a` to `b`.
fn segment_distance(a: (f64, f64), b: (f64, f64), p: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    let t = if length == 0. {
        0.
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0., 1.)
    };
    let (x, y) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt()
}

#[cfg(test)]
#[path = "lines_tests.rs"]
mod tests;
