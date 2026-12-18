//! The filter compiler (issue #41, ADR-0020, ADR-0023).
//!
//! A [`Filter`] is what the Explore lenses narrow a label's nodes by: an area
//! (a box, a centre and radius, or a polygon), a date range on a property, a
//! text match, and a property equal to a value. [`compile`] turns a filter and
//! an [`Output`] into a parameterized Cypher read, returned as data
//! ([`CompiledFilter`]) so that the app can show it and "Open in Query" can
//! load it as it is.
//!
//! # What goes where
//!
//! - The label goes into the statement through [`quote_name`]: Cypher has no
//!   parameter for a label.
//! - Every property name goes in as a parameter, read with `n[$param]`.
//! - Every value goes in as a parameter: coordinates and the radius as
//!   floats, the dates as they are given, the text, the equality value, the
//!   grain and the limit. No value is ever written into the statement text.
//!
//! The clauses come in a fixed order, one per line, so the same filter always
//! gives the same text: the start (`MATCH`, or the fulltext index call), then
//! the area, the dates, the text when it has no index, and the equality, each
//! a part of one `WHERE` joined by `AND`; then the output.
//!
//! # Area
//!
//! A box uses `point.withinBBox` and a radius `point.distance`, the two
//! spatial predicates Relate 1.6.0 has. A polygon compiles to its bounding
//! box and is marked with [`SecondStep::PointInPolygon`]: the app tests each
//! returned point against the ring before counting, grouping, or paging.
//! Matching ids are passed as parameters for the requested output.
//!
//! A box whose west edge is east of its east edge crosses the antimeridian
//! (issue #50). It is split there into two boxes joined by `OR`: one from
//! `$west` to `$eastEdge` and one from `$westEdge` to `$east`, the two edges
//! the parameters 180.0 and -180.0, so no value is written into the text.
//! Relate 1.6.0 accepts a longitude of exactly ±180 in `point.withinBBox`.
//! A polygon at the seam uses the same split.
//!
//! # Safe mode
//!
//! Every statement ends in a `LIMIT`, so it passes safe mode. Relate 1.6.0
//! refuses a grouped count (`RETURN value, count(*)`) without one, so both
//! count outputs carry a limit on the number of groups, and [`Output::Count`]
//! a `LIMIT 1` on its one row. [`Output::Page`] orders by `id(n)` before its
//! `SKIP` and `LIMIT`, so the pages of one snapshot never overlap (issue
//! #337). The counts are made
//! over every node that matches, not a sample; the statement timeout bounds
//! the work (ADR-0048).
//!
//! # Places (issue #49)
//!
//! [`Output::Places`] keeps the nodes whose point is WGS-84, its SRIDs a
//! parameter, and orders them by a weight: the degree, `COUNT { (n)--() }`,
//! or a numeric property read with `n[$weightProperty]`. Ties go by element
//! id, so the same store always gives the same places. [`Output::PointsBySrid`]
//! counts every point by SRID, so the lens can say how many it cannot draw.

mod run;
use super::polygon::Ring;
use crate::basemap::{projection::LonLat, regions::Region};
use std::fmt;

use super::dates::DateRead;
pub use super::dates::{DateBounds, DateRange, DateTarget};
use super::path::PathStep;
use crate::catalog::{Catalog, EntityKind, IndexKind};
use crate::cypher::quote_name;
use crate::result::Value;
use crate::session::Params;

/// What a lens narrows one label's nodes by. Every part but the label is
/// optional; a filter with none of them matches every node of the label.
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub label: String,
    pub area: Option<AreaFilter>,
    pub dates: Option<DateRange>,
    pub text: Option<TextMatch>,
    pub equals: Option<PropertyEquals>,
}

impl Filter {
    pub fn has_conditions(&self) -> bool {
        self.area.is_some() || self.dates.is_some() || self.text.is_some() || self.equals.is_some()
    }

    /// A filter on `label` with no conditions.
    pub fn label(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            area: None,
            dates: None,
            text: None,
            equals: None,
        }
    }
}

/// An area on a point property, in WGS-84 degrees.
#[derive(Debug, Clone, PartialEq)]
pub enum AreaFilter {
    /// The points inside a box. When `west` is east of `east` the box crosses
    /// the antimeridian: it runs east from `west` past 180° to `east`, and
    /// compiles to two boxes, one each side (issue #50).
    Box {
        property: String,
        west: f64,
        south: f64,
        east: f64,
        north: f64,
    },
    /// The points within `metres` of a centre.
    Radius {
        property: String,
        longitude: f64,
        latitude: f64,
        metres: f64,
    },
    /// Geographic membership including coastal near misses (#96).
    Region { property: String, region: Region },
    /// The points inside a ring of `(longitude, latitude)` vertices, at least
    /// three. The engine filters by the ring's bounding box; the app tests
    /// each returned point against the ring (ADR-0023).
    Polygon {
        property: String,
        ring: Vec<(f64, f64)>,
    },
}

/// A text match. With a fulltext `index` (from [`fulltext_index_for`]) the
/// statement starts from the index and `text` is the index's query;
/// otherwise it keeps the nodes whose `property`, as text, contains `text`,
/// ignoring case, and `property` is needed.
#[derive(Debug, Clone, PartialEq)]
pub struct TextMatch {
    pub text: String,
    pub property: Option<String>,
    pub index: Option<String>,
}

/// A property equal to a value. The value is not null: nothing equals null.
#[derive(Debug, Clone, PartialEq)]
pub struct PropertyEquals {
    pub property: String,
    pub value: Value,
}

/// What a compiled statement returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// The nodes, at most `limit` of them, in column `n`.
    Nodes { limit: usize },
    /// How many nodes match, in column `count`: one row.
    Count,
    /// One page of the nodes, in column `n`: at most `limit` of them after
    /// the first `skip`, in engine id order, so pages do not overlap.
    Page { skip: usize, limit: usize },
    /// One page of distinct matching ids for a bulk edit, in id order.
    IdPage { skip: usize, limit: usize },
    /// Only the sampled ids that match the shared filter and their group.
    Scatter {
        ids: Vec<i64>,
        colour: Option<String>,
    },
    /// How many nodes fall in each `grain` of a date property, in columns
    /// `bucket` (the first day of each grain, a date) and `count`, oldest
    /// first, at most `limit` buckets. Nodes without the property are left
    /// out.
    CountsByGrain {
        property: String,
        grain: Grain,
        limit: usize,
    },
    /// How many nodes have each value of a property, in columns `value` and
    /// `count`, most first, at most `limit` values. Nodes without the
    /// property count under a null value.
    CountsByProperty { property: String, limit: usize },
    /// The picker summary groups the dated nodes. Other property counts
    /// (notably Equals) still group the filter label's nodes.
    DateSummary { property: String, limit: usize },
    /// The places of the Map lens (issue #49): the nodes whose point
    /// `property` is a WGS-84 point (SRID 4326 or 4979, passed as the
    /// parameter `$srids`), in columns `n`, `place` and `weight`, the
    /// heaviest first, ties by element id, at most `limit` of them. The
    /// weight is the node's degree or a numeric property, 0 when the node
    /// has none.
    Places {
        property: String,
        weight: PlaceWeight,
        limit: usize,
    },
    /// How many nodes have a point in `property`, by SRID, in columns `srid`
    /// and `count`, by SRID, at most [`SRID_GROUPS`] groups: the total the
    /// Map lens can draw and the points it cannot (issue #49).
    PointsBySrid { property: String },
    /// Page of coordinates for the region tally, independent of the displayed dots.
    RegionPoints { property: String, limit: usize },
}

/// What sizes a place on the map (issue #49).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PlaceWeight {
    /// How many relationships the node has, in either direction.
    Degree,
    /// A numeric property of the node.
    Property(String),
}

/// The SRIDs the Map lens draws: WGS-84, in two and three dimensions.
pub const MAP_SRIDS: [i32; 2] = [
    crate::result::Point::SRID_WGS84,
    crate::result::Point::SRID_WGS84_3D,
];

/// The most SRID groups [`Output::PointsBySrid`] returns. Relate 1.6.0 knows
/// four, so this bounds the statement for safe mode and cuts nothing.
pub const SRID_GROUPS: usize = 16;

/// A unit of time that dates are grouped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Grain {
    Day,
    /// An ISO week, starting on Monday.
    Week,
    Month,
    Year,
}

impl Grain {
    /// The unit as `date.truncate` names it, passed as `$grain` for a count
    /// or `$dateGrain` for a range of days.
    pub fn unit(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

/// A compiled filter: one statement and its parameters, ready to run or to
/// load into the Query tab, and what the app must do with the rows after.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledFilter {
    pub statement: String,
    pub params: Params,
    pub second_step: Option<SecondStep>,
    /// The exclusive upper bound of the compiled date predicate, when present.
    pub exclusive_date_end: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Boundary {
    Drawn(Ring),
    Natural(Region),
}
impl Boundary {
    fn contains(&self, point: LonLat) -> bool {
        match self {
            Self::Drawn(ring) => ring.contains(point),
            Self::Natural(region) => region.contains(point),
        }
    }
}

/// Work the app does on the returned rows, because the engine cannot.
#[derive(Debug, Clone, PartialEq)]
pub enum SecondStep {
    /// Keep only the points inside this ring of `(longitude, latitude)`
    /// vertices: the engine returned those inside its bounding box
    /// (ADR-0023).
    PointInPolygon {
        ring: Boundary,
        output: String,
        params: Params,
    },
}

/// Why a filter does not compile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterError {
    /// The label is empty.
    NoLabel,
    /// A property name is empty.
    NoProperty,
    /// A polygon has fewer than three vertices.
    EmptyPolygon,
    /// A coordinate or the radius is not a finite number.
    NotFinite,
    /// A latitude is outside -90 to 90, a longitude outside -180 to 180, a
    /// box's south edge is north of its north edge, or the radius is
    /// negative.
    OutOfRange,
    /// The text to match is empty.
    NoText,
    /// A text match with no fulltext index names no property to search.
    NoTextProperty,
    /// The value a property must equal is null.
    NullValue,
    SelfIntersection,
    WrappedPolygon,
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoLabel => "the filter names no label",
            Self::NoProperty => "a property name is empty",
            Self::EmptyPolygon => "the polygon has fewer than three points",
            Self::NotFinite => "a coordinate or the radius is not a number",
            Self::OutOfRange => "a coordinate or the radius is out of range",
            Self::NoText => "the text to match is empty",
            Self::NoTextProperty => "the text match names no property and has no index",
            Self::NullValue => "a property cannot be matched against null",
            Self::SelfIntersection => {
                "the polygon crosses or touches itself. Draw a simple outline"
            }
            Self::WrappedPolygon => "the polygon wraps around the world. Draw a smaller outline",
        })
    }
}

impl std::error::Error for FilterError {}

/// The name of a fulltext index on `label`'s nodes, covering `property` when
/// one is named, from the catalog. The first by name when there are several.
pub fn fulltext_index_for(
    catalog: &Catalog,
    label: &str,
    property: Option<&str>,
) -> Option<String> {
    catalog
        .indexes
        .iter()
        .find(|index| {
            index.kind == IndexKind::Fulltext
                && index.entity == EntityKind::Node
                && index.labels_or_types.iter().any(|l| l == label)
                && property.is_none_or(|p| index.properties.iter().any(|q| q == p))
        })
        .map(|index| index.name.clone())
}

/// Compiles `filter` into one statement returning `output`. See the module
/// documentation for the statement's shape.
pub fn compile(filter: &Filter, output: &Output) -> Result<CompiledFilter, FilterError> {
    let dates = match (output, filter.dates.as_ref()) {
        (Output::CountsByGrain { .. } | Output::DateSummary { .. }, Some(range)) => {
            DateQuery::Counts(DateSource::from(range), Some(&range.bounds))
        }
        (_, range) => DateQuery::Filter(range),
    };
    assemble(filter, output, dates)
}

/// A count follows one date property, optionally starting at a mapped place.
pub(super) struct DateSource<'a> {
    property: &'a str,
    step: Option<&'a PathStep>,
    point: Option<&'a str>,
}

impl<'a> DateSource<'a> {
    pub(super) fn direct(property: &'a str) -> Self {
        Self {
            property,
            step: None,
            point: None,
        }
    }
}

impl<'a> From<&'a DateRead> for DateSource<'a> {
    fn from(read: &'a DateRead) -> Self {
        Self {
            property: &read.path.date.property,
            step: read.path.step.as_ref(),
            point: read.point.as_deref(),
        }
    }
}

impl<'a> From<&'a DateRange> for DateSource<'a> {
    fn from(range: &'a DateRange) -> Self {
        Self {
            property: range.property(),
            step: range.step(),
            point: None,
        }
    }
}

/// Time counts over a different range from the active chip. The same
/// source controls the join, the bounds and the date bucket.
pub(super) fn compile_date_counts(
    filter: &Filter,
    source: DateSource<'_>,
    grain: Grain,
    limit: usize,
    bounds: Option<&DateBounds>,
) -> Result<CompiledFilter, FilterError> {
    let output = Output::CountsByGrain {
        property: source.property.to_owned(),
        grain,
        limit,
    };
    assemble(filter, &output, DateQuery::Counts(source, bounds))
}

fn assemble(
    filter: &Filter,
    output: &Output,
    dates: DateQuery<'_>,
) -> Result<CompiledFilter, FilterError> {
    if filter.label.is_empty() {
        return Err(FilterError::NoLabel);
    }
    let mut params = Params::new();
    let mut lines = Vec::new();
    let mut conditions = Vec::new();
    let label = quote_name(&filter.label);

    // The start: the fulltext index when there is one, else the label.
    let text_index = match &filter.text {
        Some(text) => {
            if text.text.is_empty() {
                return Err(FilterError::NoText);
            }
            match &text.index {
                Some(index) => {
                    params.insert("textIndex".into(), Value::String(index.clone()));
                    params.insert("text".into(), Value::String(text.text.clone()));
                    true
                }
                None => false,
            }
        }
        None => false,
    };
    if text_index {
        lines.push("CALL db.index.fulltext.queryNodes($textIndex, $text) YIELD node AS n".into());
        conditions.push(format!("n:{label}"));
    } else {
        lines.push(format!("MATCH (n:{label})"));
    }

    let exclusive_date_end = dates.exclusive_end();
    let dates = dates.clauses(&mut params)?;
    lines.extend(dates.join);
    conditions.extend(dates.places);

    let ring = area_predicates(filter.area.as_ref(), &mut params, &mut conditions)?;
    conditions.extend(dates.predicates);

    // The text, when no index serves it.
    if let Some(text) = &filter.text
        && !text_index
    {
        let property = text
            .property
            .as_deref()
            .ok_or(FilterError::NoTextProperty)?;
        params.insert("textProperty".into(), property_value(property)?);
        params.insert("text".into(), Value::String(text.text.clone()));
        conditions.push("toLower(toString(n[$textProperty])) CONTAINS toLower($text)".into());
    }

    // The equality.
    if let Some(equals) = &filter.equals {
        if equals.value == Value::Null {
            return Err(FilterError::NullValue);
        }
        params.insert("equalsProperty".into(), property_value(&equals.property)?);
        params.insert("equalsValue".into(), equals.value.clone());
        conditions.push("n[$equalsProperty] = $equalsValue".into());
    }

    if let Output::Scatter { ids, .. } = output {
        params.insert(
            "scatterIds".into(),
            Value::List(ids.iter().map(|id| Value::Integer(*id)).collect()),
        );
        conditions.push("id(n) IN $scatterIds".into());
    }
    if !conditions.is_empty() {
        lines.push(format!("WHERE {}", conditions.join("\n  AND ")));
    }

    if let Some(ring) = ring {
        let mut output_lines = lines.clone();
        output_lines.push("  AND id(n) IN $polygonIds".into());
        output_lines.extend(dates.projection);
        let mut output_params = params.clone();
        append_output(output, dates.node, &mut output_params, &mut output_lines)?;
        lines.push("RETURN DISTINCT id(n) AS candidate, n[$areaProperty] AS coordinate ORDER BY candidate SKIP $polygonSkip LIMIT $polygonLimit".into());
        params.insert("polygonSkip".into(), Value::Integer(0));
        params.insert("polygonLimit".into(), limit_value(run::PAGE));
        return Ok(CompiledFilter {
            statement: lines.join("\n"),
            params,
            exclusive_date_end,
            second_step: Some(SecondStep::PointInPolygon {
                ring,
                output: output_lines.join("\n"),
                params: output_params,
            }),
        });
    }
    lines.extend(dates.projection);
    append_output(output, dates.node, &mut params, &mut lines)?;
    Ok(CompiledFilter {
        statement: lines.join("\n"),
        params,
        exclusive_date_end,
        second_step: None,
    })
}

fn area_predicates(
    area: Option<&AreaFilter>,
    params: &mut Params,
    conditions: &mut Vec<String>,
) -> Result<Option<Boundary>, FilterError> {
    let Some(area) = area else { return Ok(None) };
    match area {
        AreaFilter::Box {
            property,
            west,
            south,
            east,
            north,
        } => {
            check_box(*west, *south, *east, *north)?;
            push_box(params, conditions, property, *west, *south, *east, *north)?;
        }
        AreaFilter::Radius {
            property,
            longitude,
            latitude,
            metres,
        } => {
            check_radius(*longitude, *latitude, *metres)?;
            params.insert("areaProperty".into(), property_value(property)?);
            params.insert("longitude".into(), Value::Float(*longitude));
            params.insert("latitude".into(), Value::Float(*latitude));
            params.insert("metres".into(), Value::Float(*metres));
            conditions.push(
                "point.distance(n[$areaProperty], \
                     point({longitude: $longitude, latitude: $latitude})) <= $metres"
                    .into(),
            );
        }
        AreaFilter::Polygon { property, ring } => {
            let ring = Ring::new(ring)?;
            let bounds = ring.bounds;
            push_box(
                params,
                conditions,
                property,
                bounds.west,
                bounds.south,
                bounds.east,
                bounds.north,
            )?;
            return Ok(Some(Boundary::Drawn(ring)));
        }
        AreaFilter::Region { property, region } => {
            params.insert("areaProperty".into(), property_value(property)?);
            params.insert(
                "areaSrids".into(),
                Value::List(
                    MAP_SRIDS
                        .iter()
                        .map(|s| Value::Integer(i64::from(*s)))
                        .collect(),
                ),
            );
            conditions.push(
                "n[$areaProperty] IS NOT NULL AND n[$areaProperty].srid IN $areaSrids".into(),
            );
            return Ok(Some(Boundary::Natural(region.clone())));
        }
    }
    Ok(None)
}

/// The clauses supplied by the date path, in statement order. Only a
/// related-node aggregation changes the binding used by the output.
struct DateClauses {
    join: Option<String>,
    places: Option<String>,
    predicates: Vec<String>,
    projection: Option<String>,
    node: &'static str,
}

/// A place qualifies on any matching related date, while date charts
/// count each dated node once across all qualifying places.
enum DateQuery<'a> {
    Filter(Option<&'a DateRange>),
    Counts(DateSource<'a>, Option<&'a DateBounds>),
}

impl DateQuery<'_> {
    fn exclusive_end(&self) -> Option<Value> {
        let bounds = match self {
            Self::Filter(range) => &range.as_ref()?.bounds,
            Self::Counts(_, bounds) => (*bounds)?,
        };
        Some(bounds.values().1)
    }

    fn clauses(self, params: &mut Params) -> Result<DateClauses, FilterError> {
        let mut clauses = DateClauses {
            join: None,
            places: None,
            predicates: Vec::new(),
            projection: None,
            node: "n",
        };
        let (source, bounds) = match self {
            Self::Filter(None) => return Ok(clauses),
            Self::Filter(Some(range)) => {
                if let Some(step) = range.step() {
                    let end = step.pattern_end("d").ok_or(FilterError::NoLabel)?;
                    let [from, to] =
                        range_predicates(range.property(), &range.bounds, "d", params)?;
                    clauses
                        .predicates
                        .push(format!("EXISTS {{ MATCH (n){end} WHERE {from} AND {to} }}"));
                    return Ok(clauses);
                }
                (DateSource::from(range), Some(&range.bounds))
            }
            Self::Counts(source, bounds) => {
                if let Some(step) = source.step {
                    let end = step.pattern_end("d").ok_or(FilterError::NoLabel)?;
                    clauses.join = Some(format!("MATCH (n){end}"));
                    clauses.projection = Some("WITH DISTINCT d".into());
                    clauses.node = "d";
                }
                (source, bounds)
            }
        };
        if let Some(point) = source.point {
            place_params(params, point)?;
            clauses.places =
                Some("n[$placeProperty] IS NOT NULL AND n[$placeProperty].srid IN $srids".into());
        }
        if let Some(bounds) = bounds {
            clauses.predicates.extend(range_predicates(
                source.property,
                bounds,
                clauses.node,
                params,
            )?);
        }
        Ok(clauses)
    }
}

fn range_predicates(
    property: &str,
    bounds: &DateBounds,
    node: &str,
    params: &mut Params,
) -> Result<[String; 2], FilterError> {
    let raw = format!("{node}[$dateProperty]");
    let expr = if matches!(bounds, DateBounds::ZonedDays(..)) {
        params.insert("dateGrain".into(), Value::String(Grain::Day.unit().into()));
        format!("date.truncate($dateGrain, {raw})")
    } else {
        raw
    };
    let (from, to) = bounds.values();
    params.insert("dateProperty".into(), property_value(property)?);
    params.insert("from".into(), from);
    params.insert("to".into(), to);
    Ok([format!("{expr} >= $from"), format!("{expr} < $to")])
}

fn append_output(
    output: &Output,
    node: &str,
    params: &mut Params,
    lines: &mut Vec<String>,
) -> Result<(), FilterError> {
    match output {
        Output::Nodes { limit } => {
            params.insert("limit".into(), limit_value(*limit));
            lines.push("RETURN n LIMIT $limit".into());
        }
        Output::Count => {
            lines.push("RETURN count(*) AS count LIMIT 1".into());
        }
        Output::Scatter { ids, colour } => {
            params.insert("limit".into(), limit_value(ids.len().max(1)));
            let group = if let Some(name) = colour {
                params.insert("colour".into(), property_value(name)?);
                "n[$colour]"
            } else {
                "null"
            };
            lines.push(format!(
                "RETURN DISTINCT id(n) AS id, {group} AS category LIMIT $limit"
            ));
        }
        Output::IdPage { skip, limit } => {
            params.insert("skip".into(), limit_value(*skip));
            params.insert("limit".into(), limit_value(*limit));
            lines.push("RETURN DISTINCT id(n) AS id ORDER BY id SKIP $skip LIMIT $limit".into());
        }
        Output::Page { skip, limit } => {
            params.insert("skip".into(), limit_value(*skip));
            params.insert("limit".into(), limit_value(*limit));
            lines.push("RETURN n ORDER BY id(n) SKIP $skip LIMIT $limit".into());
        }
        Output::CountsByGrain {
            property,
            grain,
            limit,
        } => {
            params.insert("grain".into(), Value::String(grain.unit().into()));
            params.insert("grainProperty".into(), property_value(property)?);
            params.insert("limit".into(), limit_value(*limit));
            lines.push(format!(
                "WITH date.truncate($grain, {node}[$grainProperty]) AS bucket"
            ));
            lines.push("WHERE bucket IS NOT NULL".into());
            lines.push("RETURN bucket, count(*) AS count".into());
            lines.push("ORDER BY bucket LIMIT $limit".into());
        }
        Output::CountsByProperty { property, limit } | Output::DateSummary { property, limit } => {
            params.insert("groupProperty".into(), property_value(property)?);
            params.insert("limit".into(), limit_value(*limit));
            lines.push(format!("WITH {node}[$groupProperty] AS value"));
            lines.push("RETURN value, count(*) AS count".into());
            lines.push("ORDER BY count DESC, value LIMIT $limit".into());
        }
        Output::Places {
            property,
            weight,
            limit,
        } => {
            place_params(params, property)?;
            params.insert("limit".into(), limit_value(*limit));
            lines.push("WITH n, n[$placeProperty] AS place".into());
            lines.push("WHERE place IS NOT NULL AND place.srid IN $srids".into());
            match weight {
                PlaceWeight::Degree => {
                    lines.push("WITH n, place, COUNT { (n)--() } AS weight".into());
                }
                PlaceWeight::Property(name) => {
                    params.insert("weightProperty".into(), property_value(name)?);
                    lines.push("WITH n, place, coalesce(n[$weightProperty], 0) AS weight".into());
                }
            }
            lines.push("RETURN n, place, weight".into());
            lines.push("ORDER BY weight DESC, elementId(n) LIMIT $limit".into());
        }
        Output::RegionPoints { property, limit } => {
            place_params(params, property)?;
            params.insert("limit".into(), limit_value(*limit));
            params.insert("skip".into(), Value::Integer(0));
            lines.push("WITH n, n[$placeProperty] AS place".into());
            lines.push("WHERE place IS NOT NULL AND place.srid IN $srids".into());
            lines.push("RETURN id(n), place ORDER BY id(n) SKIP $skip LIMIT $limit".into());
        }
        Output::PointsBySrid { property } => {
            params.insert("placeProperty".into(), property_value(property)?);
            params.insert("limit".into(), limit_value(SRID_GROUPS));
            lines.push("WITH n[$placeProperty] AS place".into());
            lines.push("WHERE place IS NOT NULL".into());
            lines.push("RETURN place.srid AS srid, count(*) AS count".into());
            lines.push("ORDER BY srid LIMIT $limit".into());
        }
    }

    Ok(())
}

pub(super) fn date_summary(
    filter: &Filter,
    source: DateSource<'_>,
    bounds: &DateBounds,
    by: &str,
    limit: usize,
) -> Result<CompiledFilter, FilterError> {
    assemble(
        filter,
        &Output::DateSummary {
            property: by.to_owned(),
            limit,
        },
        DateQuery::Counts(source, Some(bounds)),
    )
}

/// The longitudes a box across the antimeridian is split at, passed as the
/// parameters `$eastEdge` and `$westEdge`.
pub const ANTIMERIDIAN_EAST: f64 = 180.0;
pub const ANTIMERIDIAN_WEST: f64 = -180.0;

/// Adds a box condition on `property`. The box has been checked. A box whose
/// west edge is east of its east edge is split at the antimeridian into two
/// boxes joined by `OR`.
fn push_box(
    params: &mut Params,
    conditions: &mut Vec<String>,
    property: &str,
    west: f64,
    south: f64,
    east: f64,
    north: f64,
) -> Result<(), FilterError> {
    params.insert("areaProperty".into(), property_value(property)?);
    params.insert("west".into(), Value::Float(west));
    params.insert("south".into(), Value::Float(south));
    params.insert("east".into(), Value::Float(east));
    params.insert("north".into(), Value::Float(north));
    if west > east {
        params.insert("eastEdge".into(), Value::Float(ANTIMERIDIAN_EAST));
        params.insert("westEdge".into(), Value::Float(ANTIMERIDIAN_WEST));
        conditions.push(
            "(point.withinBBox(n[$areaProperty], \
             point({longitude: $west, latitude: $south}), \
             point({longitude: $eastEdge, latitude: $north})) \
             OR point.withinBBox(n[$areaProperty], \
             point({longitude: $westEdge, latitude: $south}), \
             point({longitude: $east, latitude: $north})))"
                .into(),
        );
        return Ok(());
    }
    conditions.push(
        "point.withinBBox(n[$areaProperty], \
         point({longitude: $west, latitude: $south}), \
         point({longitude: $east, latitude: $north}))"
            .into(),
    );
    Ok(())
}

pub(super) fn check_point(longitude: f64, latitude: f64) -> Result<(), FilterError> {
    if !longitude.is_finite() || !latitude.is_finite() {
        return Err(FilterError::NotFinite);
    }
    if !(-180.0..=180.0).contains(&longitude) || !(-90.0..=90.0).contains(&latitude) {
        return Err(FilterError::OutOfRange);
    }
    Ok(())
}

pub(super) fn check_radius(longitude: f64, latitude: f64, metres: f64) -> Result<(), FilterError> {
    check_point(longitude, latitude)?;
    if !metres.is_finite() {
        return Err(FilterError::NotFinite);
    }
    if metres < 0.0 {
        return Err(FilterError::OutOfRange);
    }
    Ok(())
}

pub(super) fn check_box(west: f64, south: f64, east: f64, north: f64) -> Result<(), FilterError> {
    check_point(west, south)?;
    check_point(east, north)?;
    if south > north {
        return Err(FilterError::OutOfRange);
    }
    Ok(())
}

fn place_params(params: &mut Params, property: &str) -> Result<(), FilterError> {
    params.insert("placeProperty".into(), property_value(property)?);
    params.insert(
        "srids".into(),
        Value::List(
            MAP_SRIDS
                .iter()
                .map(|s| Value::Integer(i64::from(*s)))
                .collect(),
        ),
    );
    Ok(())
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

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
