//! The Map lens (issue #49, ADR-0020, ADR-0024): which places to draw, how
//! big, and the words around them, with no UI.
//!
//! - [`load_points`] reads one label's places in one job on the session's
//!   thread: first how many points the property holds by SRID
//!   ([`Output::PointsBySrid`]), then the places themselves, heaviest first,
//!   at most [`MAP_POINT_LIMIT`] ([`Output::Places`]). With a filter that has
//!   conditions it reads the label's places and, second, the places that pass
//!   the filter, so the lens can draw the first at full strength and fade the
//!   rest.
//! - Only WGS-84 points are places ([`MAP_SRIDS`]). A Cartesian point, or any
//!   other SRID, is never drawn: it is counted, and [`not_mappable_words`]
//!   says how many.
//! - Dots are sized on a square-root scale ([`dot_radius`]), so a dot's area
//!   follows its weight; [`legend_steps`] gives three round values for the
//!   size legend.
//! - The cap is a display limit, stated in words whenever it applies
//!   ([`cap_words`], ADR-0048); it is never protection.
//! - [`hit`] finds the dot under the pointer, in screen space, for hover and
//!   click.

use std::collections::{BTreeSet, HashSet};

use super::Runner;
pub use super::dates::DatePath;
use super::dates::TimeProperty;
use super::filter::{CompiledFilter, Filter, FilterError, MAP_SRIDS, Output, PlaceWeight, compile};
use super::path::PathStep;
use super::profile::TypeProfile;
use crate::basemap::projection::{GeoBox, LonLat};
use crate::basemap::regions::{Index, Level, Shading, Tally};
use crate::catalog::{Catalog, Owner, SchemaPattern, base_types};
use crate::graph::result_view::caption_keys;
use crate::result::{Graph, Node, ResultSet, Value, group_thousands};
use crate::session::{Pending, RunOptions, Session};
use std::sync::Arc;

/// The most places the lens draws. Provisional: the 5,000 points of the
/// issue's acceptance, which must pan and zoom smoothly.
pub const MAP_POINT_LIMIT: usize = 5_000;
/// The smallest and largest dot radius, in logical pixels.
pub const MIN_DOT: f32 = 3.0;
pub const MAX_DOT: f32 = 14.0;
/// How far outside a dot the pointer still hits it, in logical pixels, so
/// that the smallest dots can be pointed at.
pub const HIT_SLOP: f32 = 2.0;
/// How many places the side panel lists.
pub const TOP_PLACES: usize = 10;

/// What the Map lens draws, as the person chose it: the point property of the
/// filter's label and what sizes the dots. `None` property means the first
/// point property of the label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapLensState {
    pub label: Option<String>,
    pub property: Option<String>,
    pub weight: PlaceWeight,
}

impl Default for MapLensState {
    fn default() -> Self {
        Self {
            label: None,
            property: None,
            weight: PlaceWeight::Degree,
        }
    }
}

/// The Map lens's resolved point property and dot size for the shared label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapChoice {
    pub shade: Option<Level>,
    pub property: String,
    pub weight: PlaceWeight,
}

/// One place on the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// The node's id, as the selection names it.
    pub id: String,
    pub caption: String,
    pub at: LonLat,
    pub weight: f64,
    /// Whether the node passes the shared filter. Always true when the
    /// filter has no conditions.
    pub in_filter: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolygonCounts {
    pub candidates: usize,
    pub inside: usize,
}

/// What [`load_points`] read.
#[derive(Debug, Clone, PartialEq)]
pub struct MapPoints {
    /// Matches include currently disabled places, so a switch needs no reload.
    pub matches: crate::basemap::names::AreaMatches,
    /// Heaviest first, at most the limit.
    pub places: Vec<Place>,
    /// How many nodes of the label have a WGS-84 point: the total the cap is
    /// stated against.
    pub mappable_total: u64,
    /// How many nodes of the label have a point the map cannot place.
    pub not_mappable: u64,
    pub polygon: Option<PolygonCounts>,
    pub shading: Option<Arc<Shading>>,
    /// The statement the side panel shows: the places that pass the filter.
    pub statement: CompiledFilter,
}

/// The statement that reads `filter`'s places on `property`, weighed by
/// `weight`, at most `limit`.
pub fn places_statement(
    filter: &Filter,
    property: &str,
    weight: &PlaceWeight,
    limit: usize,
) -> Result<CompiledFilter, FilterError> {
    compile(
        filter,
        &Output::Places {
            property: property.to_owned(),
            weight: weight.clone(),
            limit,
        },
    )
}

/// The statements one load runs, compiled before anything is sent, so the
/// app can keep them to decide when to run again.
#[derive(Debug, Clone, PartialEq)]
pub struct MapStatements {
    /// How many points the label has, by SRID.
    pub srids: CompiledFilter,
    /// The label's places.
    pub places: CompiledFilter,
    /// The places that pass the filter, when it has conditions.
    pub filtered: Option<CompiledFilter>,
    pub regions: Option<(Level, CompiledFilter)>,
}

impl MapStatements {
    /// The statements for `filter`'s places on `property`. The label's places
    /// are read with the filter's label alone; when the filter has
    /// conditions, the places that pass it are read too.
    pub fn new(
        filter: &Filter,
        property: &str,
        weight: &PlaceWeight,
        limit: usize,
    ) -> Result<Self, FilterError> {
        let base = Filter::label(filter.label.clone());
        let srids = compile(
            &base,
            &Output::PointsBySrid {
                property: property.to_owned(),
            },
        )?;
        let places = places_statement(&base, property, weight, limit)?;
        let filtered = if filter.has_conditions() {
            Some(places_statement(filter, property, weight, limit)?)
        } else {
            None
        };
        Ok(Self {
            srids,
            places,
            filtered,
            regions: None,
        })
    }

    /// The same request drives the map and Show Cypher.
    pub fn for_lens(
        filter: &Filter,
        property: &str,
        weight: &PlaceWeight,
        shade: Option<Level>,
    ) -> Result<Self, FilterError> {
        let mut statements = Self::new(filter, property, weight, MAP_POINT_LIMIT)?;
        if let Some(level) = shade {
            statements.shade(filter, property, level)?;
        }
        Ok(statements)
    }

    pub fn shade(
        &mut self,
        filter: &Filter,
        property: &str,
        level: Level,
    ) -> Result<(), FilterError> {
        let query = compile(
            filter,
            &Output::RegionPoints {
                property: property.into(),
                limit: REGION_PAGE,
            },
        )?;
        self.regions = Some((level, query));
        Ok(())
    }

    /// The statement the side panel shows.
    pub fn shown(&self) -> &CompiledFilter {
        self.regions
            .as_ref()
            .map(|(_, q)| q)
            .or(self.filtered.as_ref())
            .unwrap_or(&self.places)
    }
}

/// Reads the places `statements` name, in one job on the session's thread.
/// `options` are made a background read (ADR-0048): the timeout stays on, and
/// each statement bounds its own rows.
pub fn load_points(
    session: &Session,
    statements: MapStatements,
    options: RunOptions,
) -> Pending<MapPoints> {
    load_with_regions(session, statements, options, |_| None)
}

const REGION_PAGE: usize = 2048;

/// The app supplies its shared tier C index. Reading and preparing the
/// shading both run off the UI thread. No cap on candidate points.
pub fn load_with_regions(
    session: &Session,
    statements: MapStatements,
    options: RunOptions,
    index: fn(Level) -> Option<Arc<Index>>,
) -> Pending<MapPoints> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let mut runner = Runner::new(engine, &options, cancel);
        let counted = runner.run(&statements.srids.statement, statements.srids.params.clone())?;
        let (mappable_total, not_mappable) = srid_totals(&counted);
        let read = runner.run(
            &statements.places.statement,
            statements.places.params.clone(),
        )?;
        let mut places = places_of(&read);
        let mut polygon = None;
        if let Some(filtered) = &statements.filtered {
            let ids: HashSet<String> = if filtered.second_step.is_some() {
                let matches = runner.polygon_ids(filtered)?;
                polygon = Some(PolygonCounts {
                    candidates: matches.examined,
                    inside: matches.ids.len(),
                });
                matches.ids.into_iter().map(|id| id.to_string()).collect()
            } else {
                let passing = runner.filtered(filtered)?;
                places_of(&passing).into_iter().map(|p| p.id).collect()
            };
            for place in &mut places {
                place.in_filter = ids.contains(&place.id);
            }
        }
        runner.check()?;
        let shading = if let Some((level, query)) = &statements.regions {
            let outlines =
                index(*level).ok_or_else(|| crate::session::SessionError::Unsupported {
                    message: "No outlines are available at this level.".into(),
                })?;
            let mut tally = Tally::new(outlines);
            let (statement, mut params) = runner.resolve_boundary(query)?;
            loop {
                params.insert("skip".into(), Value::Integer(tally.total as i64));
                let page = runner.run(statement, params.clone())?;
                for row in &page.rows {
                    runner.check()?;
                    let [Value::Integer(_), Value::Point(point)] = row.as_slice() else {
                        return Err(crate::session::SessionError::Engine {
                            message: "Expected geographic coordinates for shading.".into(),
                        });
                    };
                    tally.add(LonLat::new(point.x, point.y));
                }
                if page.rows.len() < REGION_PAGE {
                    break;
                }
            }
            Some(Arc::new(tally.finish()))
        } else {
            None
        };
        let matches = crate::basemap::names::match_places(
            places
                .iter()
                .map(|p| (p.id.as_str(), p.caption.as_str(), p.at)),
            index,
        );
        Ok(MapPoints {
            matches,
            shading,
            places,
            mappable_total,
            not_mappable,
            polygon,
            statement: statements.shown().clone(),
        })
    })
}

/// The points that can be mapped and those that cannot, from the rows of
/// [`Output::PointsBySrid`].
pub fn srid_totals(result: &ResultSet) -> (u64, u64) {
    let mut mappable = 0;
    let mut other = 0;
    for row in &result.rows {
        let count = match row.get(1) {
            Some(Value::Integer(n)) => u64::try_from(*n).unwrap_or(0),
            _ => 0,
        };
        match row.first() {
            Some(Value::Integer(srid)) if MAP_SRIDS.iter().any(|s| i64::from(*s) == *srid) => {
                mappable += count
            }
            _ => other += count,
        }
    }
    (mappable, other)
}

/// The places in the rows of [`Output::Places`], in order, each with its
/// caption by the graph's caption rule. A row whose point is not WGS-84 is
/// skipped, though the statement already leaves those out.
pub fn places_of(result: &ResultSet) -> Vec<Place> {
    let rows: Vec<(&Node, LonLat, f64)> = result
        .rows
        .iter()
        .filter_map(|row| {
            let Some(Value::Node(node)) = row.first() else {
                return None;
            };
            let Some(Value::Point(point)) = row.get(1) else {
                return None;
            };
            if !point.is_geographic() || !point.x.is_finite() || !point.y.is_finite() {
                return None;
            }
            let weight = match row.get(2) {
                Some(Value::Integer(n)) => *n as f64,
                Some(Value::Float(f)) if f.is_finite() => *f,
                _ => 0.,
            };
            Some((node, LonLat::new(point.x, point.y), weight))
        })
        .collect();
    let graph = Graph {
        nodes: rows.iter().map(|(node, _, _)| (*node).clone()).collect(),
        relationships: Vec::new(),
    };
    let keys = caption_keys(&graph);
    rows.into_iter()
        .map(|(node, at, weight)| Place {
            id: node.id.to_string(),
            caption: caption(node, &keys),
            at,
            weight,
            in_filter: true,
        })
        .collect()
}

fn caption(node: &Node, keys: &std::collections::BTreeMap<String, String>) -> String {
    node.labels
        .first()
        .and_then(|label| keys.get(label))
        .and_then(|key| match node.properties.get(key) {
            Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_else(|| format!("#{}", node.id))
}

/// Every point property of a label in `profile`, as label and property, in
/// the profile's order. Relationship properties are left out: a place is a
/// node.
pub fn point_properties(profile: &TypeProfile) -> Vec<(String, String)> {
    profile
        .points()
        .filter_map(|p| match &p.owner {
            Owner::Label(label) => Some((label.clone(), p.property.clone())),
            Owner::RelationshipType(_) => None,
        })
        .collect()
}

/// The label and point property the lens shows: the one chosen, while it is
/// a point property of the filter's label; else the first point property of
/// the filter's label; else, with no label chosen, the first point property
/// of any label. `None` when the filter's label has no point property.
pub fn resolve_property(
    points: &[(String, String)],
    filter_label: Option<&str>,
    state: &MapLensState,
) -> Option<(String, String)> {
    let chosen = state
        .label
        .as_deref()
        .zip(state.property.as_deref())
        .filter(|(label, _)| filter_label.is_none_or(|f| f == *label))
        .and_then(|(label, property)| {
            points
                .iter()
                .find(|(l, p)| l == label && p == property)
                .cloned()
        });
    chosen.or_else(|| match filter_label {
        Some(label) => points.iter().find(|(l, _)| l == label).cloned(),
        None => points.first().cloned(),
    })
}

/// The maximum number of paths shown at once in the Map picker.
pub const MAX_DATE_PATHS: usize = 100;

/// Real date properties only, direct first and then in schema-step order.
/// Only the distinct steps are materialized. Consumers can stop after
/// the picker limit and one extra row to detect truncation.
pub fn date_paths<'a>(
    profile: &'a TypeProfile,
    patterns: &[SchemaPattern],
    label: &'a str,
) -> impl Iterator<Item = DatePath> + 'a {
    let steps: BTreeSet<_> = patterns
        .iter()
        .flat_map(|p| PathStep::from_pattern(p, label))
        .collect();
    std::iter::once(None)
        .chain(steps.into_iter().map(Some))
        .flat_map(move |step| {
            profile.dates().filter_map(move |p| {
                let Owner::Label(owner) = &p.owner else {
                    return None;
                };
                let to = step.as_ref().map_or(label, |s| s.to.as_str());
                (owner == to).then(|| DatePath {
                    step: step.clone(),
                    date: TimeProperty {
                        label: owner.clone(),
                        property: p.property.clone(),
                        kind: p.kind.clone(),
                    },
                })
            })
        })
}

/// The numeric properties of `label` in the catalog: those whose every value
/// is an integer or a float. They can size the dots besides the degree.
pub fn weight_properties(catalog: &Catalog, label: &str) -> Vec<String> {
    catalog
        .label(label)
        .map(|entry| {
            entry
                .properties
                .iter()
                .filter(|p| {
                    let types = base_types(&p.types);
                    !types.is_empty() && types.iter().all(|t| matches!(*t, "INTEGER" | "FLOAT"))
                })
                .map(|p| p.name.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The words of a weight in the picker and the legend.
pub fn weight_title(weight: &PlaceWeight) -> String {
    match weight {
        PlaceWeight::Degree => "Relationships".to_owned(),
        PlaceWeight::Property(name) => name.clone(),
    }
}

/// The radius of a dot of `weight` when the heaviest is `max_weight`: a
/// square-root scale from [`MIN_DOT`] at nothing to [`MAX_DOT`] at the
/// heaviest, so a dot's area follows its weight. Negative weights count as
/// nothing; with no positive weight every dot is the smallest.
pub fn dot_radius(weight: f64, max_weight: f64) -> f32 {
    if max_weight.is_nan() || max_weight <= 0. || !max_weight.is_finite() || !weight.is_finite() {
        return MIN_DOT;
    }
    let share = (weight / max_weight).clamp(0., 1.).sqrt() as f32;
    MIN_DOT + (MAX_DOT - MIN_DOT) * share
}

/// The heaviest weight among `places`, 0 for none.
pub fn max_weight(places: &[Place]) -> f64 {
    places
        .iter()
        .map(|p| p.weight)
        .filter(|w| w.is_finite())
        .fold(0., f64::max)
}

/// The size legend: up to three round values, smallest first, and the
/// radius of each. Round means 1, 2 or 5 times a power of ten, at most the
/// heaviest weight. Values under 1 are left out when the heaviest is 1 or
/// more, so a legend of counts shows whole numbers. Empty with no positive
/// weight.
pub fn legend_steps(max_weight: f64) -> Vec<(f64, f32)> {
    if max_weight.is_nan() || max_weight <= 0. || !max_weight.is_finite() {
        return Vec::new();
    }
    let mut values: Vec<f64> = [1., 4., 16.]
        .iter()
        .map(|d| round_down(max_weight / d))
        .filter(|v| *v > 0. && (max_weight < 1. || *v >= 1.))
        .collect();
    values.sort_by(f64::total_cmp);
    values.dedup();
    values
        .into_iter()
        .map(|v| (v, dot_radius(v, max_weight)))
        .collect()
}

/// The largest of 1, 2 and 5 times a power of ten that is at most `x`.
fn round_down(x: f64) -> f64 {
    if x.is_nan() || x <= 0. {
        return 0.;
    }
    let power = 10f64.powf(x.log10().floor());
    let lead = x / power;
    let step = if lead >= 5. {
        5.
    } else if lead >= 2. {
        2.
    } else {
        1.
    };
    step * power
}

/// A weight as the legend and the tooltip write it: whole numbers with
/// thousands separators, others with up to two decimals.
pub fn weight_words(weight: f64) -> String {
    if weight.fract() == 0. && weight.abs() < 1e15 {
        let whole = weight.abs() as usize;
        let sign = if weight < 0. { "-" } else { "" };
        format!("{sign}{}", group_thousands(whole))
    } else {
        let text = format!("{weight:.2}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// "1,000 of 3,965" when the cap left places out; `None` when every place is
/// shown. The cap is a display limit (ADR-0048).
pub fn cap_words(shown: usize, total: u64) -> Option<String> {
    let total_usize = usize::try_from(total).unwrap_or(usize::MAX);
    (total_usize > shown).then(|| {
        format!(
            "{} of {}",
            group_thousands(shown),
            group_thousands(total_usize)
        )
    })
}

/// What the lens bar says about points the map cannot place; `None` when
/// there are none.
pub fn not_mappable_words(n: u64) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 point is not on the map: it is not a WGS-84 point".to_owned()),
        n => Some(format!(
            "{} points are not on the map: they are not WGS-84 points",
            group_thousands(usize::try_from(n).unwrap_or(usize::MAX))
        )),
    }
}

/// The `n` heaviest places that pass the filter, heaviest first; ties keep
/// the order they came in.
pub fn top_places(places: &[Place], n: usize) -> Vec<&Place> {
    let mut passing: Vec<&Place> = places.iter().filter(|p| p.in_filter).collect();
    passing.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    passing.truncate(n);
    passing
}

/// How many of the places that pass the filter are inside `view`.
pub fn count_in(places: &[Place], view: &GeoBox) -> usize {
    places
        .iter()
        .filter(|p| p.in_filter && view.contains(p.at))
        .count()
}

/// The box to fit the view to: around every place, faded ones too, so a
/// filter that keeps one place still shows it among the others rather than
/// at the largest zoom.
pub fn fit_box(places: &[Place]) -> Option<GeoBox> {
    GeoBox::around(places.iter().map(|p| p.at))
}

/// The order dots are painted in: the largest first, so smaller dots sit on
/// top; equal sizes keep their order. `radii` are the dots' radii by index.
pub fn paint_order(radii: &[f32]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..radii.len()).collect();
    order.sort_by(|a, b| radii[*b].total_cmp(&radii[*a]));
    order
}

/// The dot under the pointer at `at`, in screen space. `points` are the dots
/// `(x, y, radius)` in the order they are painted ([`paint_order`]); of those
/// within their radius and [`HIT_SLOP`] of the pointer, the one painted last
/// is on top and is the hit. `None` when the pointer is over no dot.
pub fn hit(points: &[(f64, f64, f32)], at: (f64, f64)) -> Option<usize> {
    points.iter().rposition(|&(x, y, r)| {
        let reach = f64::from(r + HIT_SLOP);
        let (dx, dy) = (at.0 - x, at.1 - y);
        dx * dx + dy * dy <= reach * reach
    })
}

#[cfg(test)]
#[path = "map_tests.rs"]
mod tests;
