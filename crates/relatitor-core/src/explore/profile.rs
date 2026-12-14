//! The type profiler (issue #40, ADR-0020): what kind of value each property
//! of each label and relationship type holds, so the Explore tab offers the
//! lenses the data supports.
//!
//! [`profile_types`] runs in one job on the session's thread. It reads the
//! declared types first, from the catalog (`db.schema.nodeTypeProperties()`
//! and `db.schema.relTypeProperties()`, through [`property_rows`]), and then
//! reads a bounded sample only where the type alone does not settle it:
//!
//! - `POINT`: a point. The sample gives the coordinate systems (SRIDs) in
//!   use, at most [`SRID_CAP`] of them; a property can mix WGS-84 (4326) with
//!   Cartesian points (7203).
//! - `DATE`, `ZONED DATETIME`, `LOCAL DATETIME`: a date or a date-time, with
//!   the earliest and latest value in the sample.
//! - `VECTOR<type>(n)`: a vector, its coordinate type and dimension read from
//!   the type. When the type does not say, a sample of
//!   [`PROFILE_VECTOR_SAMPLE`] values does.
//! - `LIST<FLOAT>`: a vector when every sampled list has at least
//!   [`MIN_LIST_VECTOR_LEN`](crate::vectors::MIN_LIST_VECTOR_LEN) items, all floats (ADR-0019, as
//!   [`VectorData::from_value`] reads one).
//! - `STRING`: a sample of [`TEXT_SAMPLE`] strings, read by
//!   [`classify_strings`].
//! - `INTEGER`: the smallest and largest in the sample, read by
//!   [`classify_integers`].
//! - A property seen with more than one type (`INTEGER` and `STRING`), and
//!   any other type, is plain.
//!
//! Every property also gets its counts: how many of the sampled nodes (or
//! relationships) there are and how many have it. All counts, ranges and
//! unparsed totals are over the sample, never the whole label: each
//! statement starts from at most [`PROFILE_SAMPLE`] nodes or relationships
//! (`WITH n LIMIT $sample`), the start the Schema tab's profile uses, and
//! either aggregates over that sample or returns at most a capped number of
//! rows. So every statement passes safe mode.
//!
//! Label and type names go into a statement through
//! [`quote_name`](crate::cypher::quote_name); the property name is always the
//! parameter `$property` (`n[$property]`), and the bounds are parameters too.
//!
//! The rules for strings and integers are provisional (issue #40), named
//! constants here:
//!
//! - A link: at least [`URL_SHARE`] of the non-empty strings start with
//!   `http://` or `https://`. An image link: at least that share of those
//!   links has a path ending in an image extension ([`IMAGE_EXTENSIONS`]).
//! - Text that reads as a date: at least half of the non-empty strings read
//!   as ISO dates or date-times ([`reads_as_date`]). The profile says how
//!   many sampled strings did not, the empty string included.
//! - Long text: the median length is at least [`LONG_TEXT_MEDIAN`]
//!   characters, or the longest at least [`LONG_TEXT_MAX`].
//! - An integer that reads as a year: every sampled integer is in
//!   [`YEAR_RANGE`].
//!
//! The rules are tried in that order: links, dates, long text.

use std::collections::{BTreeSet, HashMap};

use super::Runner;
use super::document::{self, DocumentShape};
use crate::catalog::{
    Catalog, Owner, PROFILE_SAMPLE, PROFILE_VECTOR_SAMPLE, TEXT_SAMPLE, base_types, property_rows,
    reads_as_date, sample_head, vector_profile,
};
use crate::result::{ResultSet, Value, VectorCoordinateType};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};
use crate::vectors::{VectorData, VectorStorage};

/// The most coordinate systems a point property's sample lists.
pub const SRID_CAP: u64 = 16;

/// The share of non-empty strings that must be links for a property to be
/// read as links, and the share of those links that must be images for it to
/// be read as image links.
pub const URL_SHARE: f64 = 0.9;

/// Path endings, lower case, that make a link an image link.
pub const IMAGE_EXTENSIONS: [&str; 6] = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"];

/// Strings whose median length, in characters, is at least this are long
/// text.
pub const LONG_TEXT_MEDIAN: usize = 200;

/// Strings of which the longest, in characters, is at least this are long
/// text.
pub const LONG_TEXT_MAX: usize = 500;

/// The integers that read as years.
pub const YEAR_RANGE: std::ops::RangeInclusive<i64> = 1000..=2100;

/// What kind of value a property holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PropertyKind {
    /// A `POINT`, with the coordinate systems seen in the sample, sorted.
    Point { srids: Vec<u32> },
    /// A `DATE`.
    Date,
    /// A `ZONED DATETIME` (`zoned`) or a `LOCAL DATETIME`.
    DateTime { zoned: bool },
    /// A vector: a `VECTOR<type>(n)` or a `LIST<FLOAT>` that reads as one.
    /// The dimension is the type's, or the most common in the sample; `None`
    /// when neither says.
    Vector {
        storage: VectorStorage,
        dimension: Option<usize>,
    },
    /// Links.
    Url,
    /// Links to images.
    ImageUrl,
    /// Long text, for folding and for the Reader.
    LongText,
    /// Text that reads as a date; `unparsed` sampled strings did not.
    TextDate { unparsed: u64 },
    /// Integers that read as years.
    YearInteger,
    /// Anything else.
    Plain,
}

/// One property of one label or relationship type, and what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct PropertyType {
    pub owner: Owner,
    pub property: String,
    pub kind: PropertyKind,
    /// How many nodes (or relationships) were sampled: all of them, or
    /// [`PROFILE_SAMPLE`].
    pub sampled: u64,
    /// How many of those have the property.
    pub present: u64,
    /// `present / sampled`, 0 to 1; 0 when nothing was sampled.
    pub share: f64,
    /// Share of the text sample covered by recurring, compact categories
    /// in the available colour slots. Zero for non-categorical properties.
    pub category_coverage: f64,
    /// For a date or a date-time, the earliest and latest value in the
    /// sample.
    pub date_range: Option<(Value, Value)>,
}

/// Everything the profiler found in a database.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TypeProfile {
    /// Every property of every label, then of every relationship type, in
    /// the catalog's order.
    pub properties: Vec<PropertyType>,
    /// The document shape, when there is a candidate.
    pub document: Option<DocumentShape>,
}

impl TypeProfile {
    /// The properties that hold points.
    pub fn points(&self) -> impl Iterator<Item = &PropertyType> {
        self.properties
            .iter()
            .filter(|p| matches!(p.kind, PropertyKind::Point { .. }))
    }

    /// The properties that hold real dates or date-times: those the Time lens
    /// can filter on in the engine (ADR-0026). Text dates and years are not
    /// among them.
    pub fn dates(&self) -> impl Iterator<Item = &PropertyType> {
        self.properties
            .iter()
            .filter(|p| matches!(p.kind, PropertyKind::Date | PropertyKind::DateTime { .. }))
    }

    /// The properties that hold vectors.
    pub fn vectors(&self) -> impl Iterator<Item = &PropertyType> {
        self.properties
            .iter()
            .filter(|p| matches!(p.kind, PropertyKind::Vector { .. }))
    }

    /// The property `property` of `owner`, if the profile has it.
    pub fn of(&self, owner: &Owner, property: &str) -> Option<&PropertyType> {
        self.properties
            .iter()
            .find(|p| &p.owner == owner && p.property == property)
    }
}

/// One statement a profile ran, with its parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub text: String,
    pub params: Params,
}

/// What the declared types leave to read from a sample.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Probe {
    Point,
    Date,
    DateTime {
        zoned: bool,
    },
    /// A `VECTOR` whose type names its coordinate type; the dimension when
    /// it names one too.
    DeclaredVector(VectorCoordinateType, Option<usize>),
    /// A `VECTOR` or `LIST<FLOAT>`, read from a sample.
    SampledVector,
    Text,
    Integer,
    Plain,
}

/// What a property's declared types (as the catalog lists them) leave to
/// read. More than one base type is plain.
pub(crate) fn probe(types: &[String]) -> Probe {
    let bases = base_types(types);
    let [base] = bases.as_slice() else {
        return Probe::Plain;
    };
    match *base {
        "POINT" => Probe::Point,
        "DATE" => Probe::Date,
        "ZONED DATETIME" => Probe::DateTime { zoned: true },
        "LOCAL DATETIME" => Probe::DateTime { zoned: false },
        "STRING" => Probe::Text,
        "INTEGER" => Probe::Integer,
        t if t.starts_with("VECTOR") => match parse_vector_type(t) {
            Some((coordinate, dimension)) => Probe::DeclaredVector(coordinate, dimension),
            None => Probe::SampledVector,
        },
        t if t.starts_with("LIST<FLOAT") => Probe::SampledVector,
        _ => Probe::Plain,
    }
}

/// The coordinate type and dimension of a declared vector type:
/// `VECTOR<FLOAT32 NOT NULL>(8)` is `FLOAT32` and 8. `None` when the
/// coordinate type is missing or not one this build names; the dimension is
/// `None` when the type has none.
pub fn parse_vector_type(engine_type: &str) -> Option<(VectorCoordinateType, Option<usize>)> {
    let rest = engine_type.trim().strip_prefix("VECTOR")?.trim_start();
    let inner = rest.strip_prefix('<')?;
    let close = inner.find('>')?;
    let coordinate = inner[..close].trim();
    let coordinate = coordinate
        .strip_suffix("NOT NULL")
        .unwrap_or(coordinate)
        .trim();
    let coordinate = COORDINATE_TYPES
        .into_iter()
        .find(|t| t.name() == coordinate)?;
    let after = inner[close + 1..].trim_start();
    let dimension = after
        .strip_prefix('(')
        .and_then(|d| d.split(')').next())
        .and_then(|d| d.trim().parse().ok());
    Some((coordinate, dimension))
}

const COORDINATE_TYPES: [VectorCoordinateType; 8] = [
    VectorCoordinateType::Integer8,
    VectorCoordinateType::Integer16,
    VectorCoordinateType::Integer32,
    VectorCoordinateType::Integer64,
    VectorCoordinateType::Float16,
    VectorCoordinateType::BFloat16,
    VectorCoordinateType::Float32,
    VectorCoordinateType::Float64,
];

/// The kind of a string property, from a sample of its strings. See the
/// module documentation for the rules.
pub fn classify_strings<S: AsRef<str>>(texts: &[S]) -> PropertyKind {
    let non_empty: Vec<&str> = texts
        .iter()
        .map(AsRef::as_ref)
        .filter(|t| !t.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return PropertyKind::Plain;
    }
    let links: Vec<&str> = non_empty.iter().copied().filter(|t| is_link(t)).collect();
    if at_least(links.len(), non_empty.len(), URL_SHARE) {
        let images = links.iter().filter(|t| is_image_link(t)).count();
        return if at_least(images, links.len(), URL_SHARE) {
            PropertyKind::ImageUrl
        } else {
            PropertyKind::Url
        };
    }
    let dates = texts.iter().filter(|t| reads_as_date(t.as_ref())).count();
    if dates > 0 && dates * 2 >= non_empty.len() {
        return PropertyKind::TextDate {
            unparsed: (texts.len() - dates) as u64,
        };
    }
    let mut lengths: Vec<usize> = non_empty.iter().map(|t| t.chars().count()).collect();
    lengths.sort_unstable();
    let median = lengths[lengths.len() / 2];
    let longest = lengths[lengths.len() - 1];
    if median >= LONG_TEXT_MEDIAN || longest >= LONG_TEXT_MAX {
        return PropertyKind::LongText;
    }
    PropertyKind::Plain
}

/// `part` is at least `share` of `whole`, and `whole` is not zero.
fn at_least(part: usize, whole: usize, share: f64) -> bool {
    whole > 0 && part as f64 >= share * whole as f64
}

fn scheme_len(text: &str) -> Option<usize> {
    let lower = text.get(..8).unwrap_or(text).to_ascii_lowercase();
    if lower.starts_with("https://") {
        Some(8)
    } else if lower.starts_with("http://") {
        Some(7)
    } else {
        None
    }
}

fn is_link(text: &str) -> bool {
    scheme_len(text.trim()).is_some()
}

/// A link whose path, without its query and fragment, ends in an image
/// extension.
fn is_image_link(text: &str) -> bool {
    let text = text.trim();
    let Some(start) = scheme_len(text) else {
        return false;
    };
    let rest = &text[start..];
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let rest = &rest[..end];
    // The path starts after the host.
    let Some(slash) = rest.find('/') else {
        return false;
    };
    let path = rest[slash..].to_ascii_lowercase();
    IMAGE_EXTENSIONS.iter().any(|ext| path.ends_with(ext))
}

/// The kind of an integer property, from the smallest and largest sampled
/// integer: years when both are in [`YEAR_RANGE`].
pub fn classify_integers(lo: Option<i64>, hi: Option<i64>) -> PropertyKind {
    match (lo, hi) {
        (Some(lo), Some(hi)) if YEAR_RANGE.contains(&lo) && YEAR_RANGE.contains(&hi) => {
            PropertyKind::YearInteger
        }
        _ => PropertyKind::Plain,
    }
}

/// The kind of a property whose sampled values may be vectors: a vector when
/// there is at least one and every one reads as a vector ([`VectorData`]: a
/// `VECTOR`, or a list of at least [`MIN_LIST_VECTOR_LEN`](crate::vectors::MIN_LIST_VECTOR_LEN) floats).
pub fn classify_vectors(values: &[Value]) -> PropertyKind {
    let vectors: Option<Vec<VectorData>> = values.iter().map(VectorData::from_value).collect();
    let Some(vectors) = vectors.filter(|v| !v.is_empty()) else {
        return PropertyKind::Plain;
    };
    // A list and a VECTOR mixed: the storage of the first.
    let storage = vectors[0].storage;
    PropertyKind::Vector {
        storage,
        dimension: vector_profile(&vectors).map(|p| p.dimension),
    }
}

/// What one sampled statement reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// `sampled`, `present`.
    Counts,
    /// `srid`, one row each.
    Srids,
    /// `lo`, `hi` of dates.
    DateRange,
    /// `lo`, `hi` of integers.
    IntegerRange,
    /// `v`, a sample of strings.
    Texts,
    /// `v`, a sample of vectors.
    Vectors,
}

fn param(name: &str, n: u64) -> (String, Value) {
    (name.to_owned(), Value::Integer(n as i64))
}

/// The statements one property needs, each with its parameters and what it
/// reads.
fn property_steps(owner: &Owner, property: &str, probe: &Probe) -> Vec<(Step, String, Params)> {
    let head = sample_head(owner);
    let with = |extra: Option<(String, Value)>| {
        let mut params = Params::from([
            ("property".to_owned(), Value::String(property.to_owned())),
            param("sample", PROFILE_SAMPLE),
        ]);
        if let Some((name, value)) = extra {
            params.insert(name, value);
        }
        params
    };
    let mut steps = vec![(
        Step::Counts,
        format!("{head} RETURN count(n) AS sampled, count(n[$property]) AS present"),
        with(None),
    )];
    let range = |test: &str| {
        format!("{head} WITH n[$property] AS v WHERE {test} RETURN min(v) AS lo, max(v) AS hi")
    };
    match probe {
        Probe::Point => steps.push((
            Step::Srids,
            format!(
                "{head} WITH n[$property] AS v WHERE v IS :: POINT \
                 RETURN DISTINCT v.srid AS srid LIMIT $srids"
            ),
            with(Some(param("srids", SRID_CAP))),
        )),
        Probe::Date => steps.push((Step::DateRange, range("v IS :: DATE"), with(None))),
        Probe::DateTime { zoned: true } => {
            steps.push((Step::DateRange, range("v IS :: ZONED DATETIME"), with(None)));
        }
        Probe::DateTime { zoned: false } => {
            steps.push((Step::DateRange, range("v IS :: LOCAL DATETIME"), with(None)));
        }
        Probe::Integer => steps.push((Step::IntegerRange, range("v IS :: INTEGER"), with(None))),
        Probe::Text => steps.push((
            Step::Texts,
            format!("{head} WITH n[$property] AS v WHERE v IS :: STRING RETURN v LIMIT $texts"),
            with(Some(param("texts", TEXT_SAMPLE))),
        )),
        Probe::SampledVector => steps.push((
            Step::Vectors,
            format!(
                "{head} WITH n[$property] AS v WHERE v IS :: VECTOR OR v IS :: LIST<FLOAT> \
                 RETURN v LIMIT $vectors"
            ),
            with(Some(param("vectors", PROFILE_VECTOR_SAMPLE))),
        )),
        Probe::DeclaredVector(..) | Probe::Plain => {}
    }
    steps
}

/// Every property's statements, in the catalog's order: the owner, the
/// property, its probe and its steps.
type Planned = Vec<(Owner, String, Probe, Vec<(Step, String, Params)>)>;

fn plan(catalog: &Catalog) -> Planned {
    property_rows(catalog)
        .into_iter()
        .map(|row| {
            let probe = probe(&row.types);
            let steps = property_steps(&row.owner, &row.property, &probe);
            (row.owner, row.property, probe, steps)
        })
        .collect()
}

/// Profiles every property in `catalog`, and looks for the document shape,
/// in one job on the session's thread. Returns at once.
///
/// Each statement runs under [`RunOptions::as_background`]: the caller's safe
/// mode, no row limit (each statement bounds its own rows), a timeout always
/// (30 s when `options` has none, ADR-0048), the data namespace. The job
/// checks the cancel token before each statement; cancelling the [`Pending`]
/// also stops the running one where the engine next checks. A failed,
/// timed-out or cancelled job gives no profile, never part of one.
///
/// Pass a catalog loaded through the session ([`Catalog::load`]): a cold
/// catalog names no labels, so it gives an empty profile.
pub fn profile_types(
    session: &Session,
    catalog: &Catalog,
    options: RunOptions,
) -> Pending<TypeProfile> {
    let options = options.as_background();
    let planned = plan(catalog);
    let catalog = catalog.clone();
    session.submit(move |engine, cancel| {
        let mut runner = Runner::new(engine, &options, cancel);
        run(&mut runner, &catalog, &planned)
    })
}

/// [`profile_types`], and every statement the job ran, in order, with its
/// parameters. For checks that profiling only reads: each statement can be
/// planned with `EXPLAIN` and its kind read.
pub fn profile_types_logged(
    session: &Session,
    catalog: &Catalog,
    options: RunOptions,
) -> Pending<(TypeProfile, Vec<Statement>)> {
    let options = options.as_background();
    let planned = plan(catalog);
    let catalog = catalog.clone();
    session.submit(move |engine, cancel| {
        let mut runner = Runner::new(engine, &options, cancel);
        let profile = run(&mut runner, &catalog, &planned)?;
        Ok((profile, runner.into_log()))
    })
}

fn run(
    runner: &mut Runner<'_>,
    catalog: &Catalog,
    planned: &Planned,
) -> Result<TypeProfile, SessionError> {
    let mut properties = Vec::with_capacity(planned.len());
    for (owner, property, probe, steps) in planned {
        let mut read = Read::default();
        for (step, statement, params) in steps {
            let result = runner.run(statement, params.clone())?;
            read.step(*step, &result, statement)?;
        }
        properties.push(read.into_type(owner, property, probe));
    }
    let document = document::detect(runner, catalog)?;
    runner.check()?;
    Ok(TypeProfile {
        properties,
        document,
    })
}

/// What a property's statements read, as they come in.
#[derive(Default)]
struct Read {
    sampled: u64,
    present: u64,
    srids: BTreeSet<u32>,
    range: Option<(Value, Value)>,
    texts: Vec<String>,
    vectors: Vec<Value>,
}

impl Read {
    fn step(
        &mut self,
        step: Step,
        result: &ResultSet,
        statement: &str,
    ) -> Result<(), SessionError> {
        match step {
            Step::Counts => {
                self.sampled = count(first(result, statement, "sampled")?);
                self.present = count(first(result, statement, "present")?);
            }
            Step::Srids => {
                for value in values(result, statement, "srid")? {
                    if let Value::Integer(srid) = value
                        && let Ok(srid) = u32::try_from(*srid)
                    {
                        self.srids.insert(srid);
                    }
                }
            }
            Step::DateRange | Step::IntegerRange => {
                let lo = first(result, statement, "lo")?;
                let hi = first(result, statement, "hi")?;
                if *lo != Value::Null && *hi != Value::Null {
                    self.range = Some((lo.clone(), hi.clone()));
                }
            }
            Step::Texts => {
                self.texts = values(result, statement, "v")?
                    .filter_map(|v| match v {
                        Value::String(text) => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
            }
            Step::Vectors => {
                self.vectors = values(result, statement, "v")?.cloned().collect();
            }
        }
        Ok(())
    }

    fn into_type(self, owner: &Owner, property: &str, probe: &Probe) -> PropertyType {
        let mut date_range = None;
        let kind = match probe {
            Probe::Point => PropertyKind::Point {
                srids: self.srids.into_iter().collect(),
            },
            Probe::Date => {
                date_range = self.range;
                PropertyKind::Date
            }
            Probe::DateTime { zoned } => {
                date_range = self.range;
                PropertyKind::DateTime { zoned: *zoned }
            }
            Probe::DeclaredVector(coordinate, dimension) => PropertyKind::Vector {
                storage: VectorStorage::Vector(*coordinate),
                dimension: *dimension,
            },
            Probe::SampledVector => classify_vectors(&self.vectors),
            Probe::Text => classify_strings(&self.texts),
            Probe::Integer => {
                let int = |v: &Value| match v {
                    Value::Integer(n) => Some(*n),
                    _ => None,
                };
                let (lo, hi) = self
                    .range
                    .as_ref()
                    .map_or((None, None), |(lo, hi)| (int(lo), int(hi)));
                classify_integers(lo, hi)
            }
            Probe::Plain => PropertyKind::Plain,
        };
        PropertyType {
            owner: owner.clone(),
            property: property.to_owned(),
            kind,
            sampled: self.sampled,
            present: self.present,
            share: if self.sampled == 0 {
                0.
            } else {
                self.present as f64 / self.sampled as f64
            },
            category_coverage: if matches!(probe, Probe::Text) {
                category_coverage(&self.texts)
            } else {
                0.
            },
            date_range,
        }
    }
}

/// Use the profiler's existing bounded sample without retaining any text.
/// A constant property, unique identifiers and prose make poor legends.
pub(super) fn category_coverage(texts: &[String]) -> f64 {
    let mut groups = HashMap::new();
    for value in texts {
        if !value.trim().is_empty() && value.chars().take(33).count() <= 32 {
            *groups.entry(value).or_insert(0usize) += 1;
        }
    }
    let mut counts: Vec<_> = groups.into_values().filter(|count| *count > 1).collect();
    if counts.len() < 2 {
        return 0.;
    }
    counts.sort_unstable_by(|a, b| b.cmp(a));
    // A nearly constant value can cover the whole sample while hiding
    // almost all variation. Keep it in the picker but prefer another field.
    if counts[0] * 10 > texts.len() * 9 {
        return 0.;
    }
    let covered: usize = counts
        .iter()
        .take(crate::graph::style::MAX_COLOUR_GROUPS)
        .sum();
    covered as f64 / texts.len() as f64
}

pub(crate) fn column(
    result: &ResultSet,
    statement: &str,
    name: &str,
) -> Result<usize, SessionError> {
    result
        .column_index(name)
        .ok_or_else(|| SessionError::Engine {
            message: format!("`{statement}` returned no `{name}` column"),
        })
}

/// The value in column `name` of the first row; null when there is none.
pub(crate) fn first<'a>(
    result: &'a ResultSet,
    statement: &str,
    name: &str,
) -> Result<&'a Value, SessionError> {
    let at = column(result, statement, name)?;
    Ok(result
        .rows
        .first()
        .and_then(|row| row.get(at))
        .unwrap_or(&Value::Null))
}

/// Every value in column `name`.
fn values<'a>(
    result: &'a ResultSet,
    statement: &str,
    name: &str,
) -> Result<impl Iterator<Item = &'a Value>, SessionError> {
    let at = column(result, statement, name)?;
    Ok(result.rows.iter().filter_map(move |row| row.get(at)))
}

/// A count; 0 for anything that is not a count.
fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(n) => u64::try_from(*n).unwrap_or(0),
        _ => 0,
    }
}

#[cfg(test)]
pub(crate) fn planned_statements(catalog: &Catalog) -> Vec<(String, Params)> {
    plan(catalog)
        .into_iter()
        .flat_map(|(_, _, _, steps)| steps.into_iter().map(|(_, s, p)| (s, p)))
        .collect()
}
