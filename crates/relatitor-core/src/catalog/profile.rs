//! Property rows and property profiles for the Schema tab (issue #20).
//!
//! [`property_rows`] lists every property of every label and relationship
//! type in a catalog, with the types `db.schema.nodeTypeProperties()` and
//! `db.schema.relTypeProperties()` saw, whether it is mandatory, and its
//! marks: indexed, constrained and mixed types, from the catalog alone. Pure,
//! so the table is built without touching the store.
//!
//! [`profile`] reads what one property holds, on demand, in one job on the
//! session's thread: the share of the label's nodes (or the type's
//! relationships) that have it, how many distinct values it has (capped), the
//! minimum and maximum of numbers and dates, the length range of strings,
//! whether its strings read as dates, and the dimension and sparsity of
//! vectors. The engine has no row limit and Stop is cooperative, so every
//! statement bounds its own work: each starts from at most
//! [`PROFILE_SAMPLE`] nodes or relationships (`WITH n LIMIT $sample`), the
//! distinct count stops at [`DISTINCT_CAP`], and the samples of strings and
//! vectors are [`TEXT_SAMPLE`] and [`PROFILE_VECTOR_SAMPLE`] values. Every
//! statement has a `LIMIT` before it returns rows, so it passes safe mode
//! (`tests/profile.rs` runs each one under it).
//!
//! The label or type name goes into the statement through
//! [`quote_name`]; it cannot be a parameter. The property name always goes in
//! as the parameter `$property` (`n[$property]`), and so do the bounds. The
//! type tests (`v IS :: DATE`) are constants of this module, chosen from the
//! types the catalog saw; no text from the engine is written into a
//! statement.
//!
//! The numbers are named constants that the owner confirmed on 2026-12-12
//! (issue #156).

use std::collections::BTreeMap;

use super::load::catalog_options;
use super::{Catalog, Count, EntityKind};
use crate::cypher::quote_name;
use crate::result::{
    ResultSet, Tz, Value, format_float, format_integer, group_thousands, readable_date,
    readable_datetime_in, readable_local_datetime, readable_local_time, readable_time,
};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};
use crate::vectors::{SPARSE_MAX_FRACTION, VectorData, summary};

/// How many nodes (or relationships) a profile looks at, at most. A label
/// with more is profiled from a sample of this many.
pub const PROFILE_SAMPLE: u64 = 10_000;

/// The distinct count stops here; a property with more says "over 1,000".
pub const DISTINCT_CAP: u64 = 1_000;

/// How many strings a profile reads to tell whether they are dates.
pub const TEXT_SAMPLE: u64 = 200;

/// How many vectors a profile reads for their dimension and sparsity.
pub const PROFILE_VECTOR_SAMPLE: u64 = 100;

/// What a property belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Owner {
    Label(String),
    RelationshipType(String),
}

impl Owner {
    /// The label or relationship type name.
    pub fn name(&self) -> &str {
        match self {
            Self::Label(name) | Self::RelationshipType(name) => name,
        }
    }

    /// Whether it is a node label or a relationship type.
    pub fn entity(&self) -> EntityKind {
        match self {
            Self::Label(_) => EntityKind::Node,
            Self::RelationshipType(_) => EntityKind::Relationship,
        }
    }

    /// As the table shows it: `:Event`, `[:HELD_IN]`.
    pub fn display(&self) -> String {
        match self {
            Self::Label(name) => format!(":{name}"),
            Self::RelationshipType(name) => format!("[:{name}]"),
        }
    }
}

/// Something worth knowing about a property, shown with an icon and a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Mark {
    /// An index covers the property on its label or type.
    Indexed,
    /// A constraint covers the property on its label or type.
    Constrained,
    /// The values are of more than one type, `NOT NULL` aside.
    MixedTypes,
    /// The sampled strings all read as ISO dates or date-times. Known only
    /// once the property is profiled.
    DateAsText,
}

impl Mark {
    /// The words the table shows beside the mark's icon.
    pub fn words(self) -> &'static str {
        match self {
            Self::Indexed => "indexed",
            Self::Constrained => "constrained",
            Self::MixedTypes => "mixed types",
            Self::DateAsText => "date stored as text",
        }
    }
}

/// One property of one label or relationship type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PropertyRow {
    pub owner: Owner,
    pub property: String,
    /// The types seen, as the engine names them (`STRING NOT NULL`), sorted.
    pub types: Vec<String>,
    /// Whether every node with the label (or relationship of the type) has
    /// it. `None` when the engine did not say.
    pub mandatory: Option<bool>,
    /// From the catalog: indexed, constrained, mixed types. Sorted.
    pub marks: Vec<Mark>,
}

/// A type without its `NOT NULL`: `STRING NOT NULL` is `STRING`, and
/// `LIST<FLOAT NOT NULL> NOT NULL` is `LIST<FLOAT NOT NULL>`.
pub fn base_type(engine_type: &str) -> &str {
    let t = engine_type.trim();
    t.strip_suffix(" NOT NULL").unwrap_or(t).trim_end()
}

/// The different base types among `types`, sorted.
pub fn base_types(types: &[String]) -> Vec<&str> {
    let mut out: Vec<&str> = types.iter().map(|t| base_type(t)).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Every property of every label, then every property of every relationship
/// type, in the catalog's order (by name). A cold catalog names no labels,
/// so it gives no rows.
pub fn property_rows(catalog: &Catalog) -> Vec<PropertyRow> {
    let labels = catalog.labels.iter().flat_map(|label| {
        label
            .properties
            .iter()
            .map(|p| (Owner::Label(label.name.clone()), p))
    });
    let types = catalog.relationship_types.iter().flat_map(|t| {
        t.properties
            .iter()
            .map(|p| (Owner::RelationshipType(t.name.clone()), p))
    });
    labels
        .chain(types)
        .map(|(owner, entry)| {
            let marks = catalog_marks(catalog, &owner, &entry.name, &entry.types);
            PropertyRow {
                owner,
                property: entry.name.clone(),
                types: entry.types.clone(),
                mandatory: entry.mandatory,
                marks,
            }
        })
        .collect()
}

fn catalog_marks(catalog: &Catalog, owner: &Owner, property: &str, types: &[String]) -> Vec<Mark> {
    let (entity, name) = (owner.entity(), owner.name());
    let mut marks = Vec::new();
    let indexed = catalog.indexes.iter().any(|index| {
        index.entity == entity
            && index.labels_or_types.iter().any(|l| l == name)
            && index.properties.iter().any(|p| p == property)
    });
    if indexed {
        marks.push(Mark::Indexed);
    }
    let constrained = catalog.constraints.iter().any(|c| {
        c.entity == entity && c.label_or_type == name && c.properties.iter().any(|p| p == property)
    });
    if constrained {
        marks.push(Mark::Constrained);
    }
    if base_types(types).len() > 1 {
        marks.push(Mark::MixedTypes);
    }
    marks
}

/// The rows to show: those of `owner` (a label or type name), or all when it
/// is `None`, whose property name holds `search`, ignoring case. An empty or
/// blank search matches every row. Returns indexes into `rows`, in order.
pub fn filter_rows(rows: &[PropertyRow], owner: Option<&str>, search: &str) -> Vec<usize> {
    let needle = search.trim().to_lowercase();
    rows.iter()
        .enumerate()
        .filter(|(_, row)| owner.is_none_or(|o| row.owner.name() == o))
        .filter(|(_, row)| needle.is_empty() || row.property.to_lowercase().contains(&needle))
        .map(|(at, _)| at)
        .collect()
}

/// The owners in `rows`, once each, in order: the choices of the owner
/// filter.
pub fn owners(rows: &[PropertyRow]) -> Vec<Owner> {
    let mut out: Vec<Owner> = Vec::new();
    for row in rows {
        if !out.contains(&row.owner) {
            out.push(row.owner.clone());
        }
    }
    out
}

/// What one property holds, from a bounded sample.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Profile {
    /// How many nodes (or relationships) were looked at: all of them, or
    /// [`PROFILE_SAMPLE`].
    pub sampled: u64,
    /// How many of those have the property.
    pub present: u64,
    /// Distinct values among them, at most [`DISTINCT_CAP`].
    pub distinct: u64,
    /// There are more than [`DISTINCT_CAP`] distinct values.
    pub distinct_capped: bool,
    /// The smallest number, or the earliest date or time, when the property
    /// holds numbers or temporal values. Numbers win when it holds both.
    pub min: Option<Value>,
    pub max: Option<Value>,
    /// The shortest and longest string, in characters.
    pub length: Option<(u64, u64)>,
    pub vector: Option<VectorProfile>,
    /// Every sampled string reads as an ISO date or date-time.
    pub date_as_text: bool,
}

/// The vectors in a sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VectorProfile {
    /// The most common dimension.
    pub dimension: usize,
    /// The share, 0 to 1, of sampled vectors that are sparse (at most
    /// [`SPARSE_MAX_FRACTION`] of their values non-zero).
    pub sparse_share: f64,
}

/// A row's marks with what its profile adds: date stored as text.
pub fn marks_with(row: &PropertyRow, profile: Option<&Profile>) -> Vec<Mark> {
    let mut marks = row.marks.clone();
    if profile.is_some_and(|p| p.date_as_text) && !marks.contains(&Mark::DateAsText) {
        marks.push(Mark::DateAsText);
        marks.sort_unstable();
    }
    marks
}

/// Whether `text` is an ISO 8601 date (`2024-01-08`) or date-time
/// (`2024-01-08T09:30`, with optional seconds, fraction, `Z` or an offset,
/// and a `[Zone/Name]`; a space may stand for the `T`). The date must exist:
/// `2023-02-29` does not.
pub fn reads_as_date(text: &str) -> bool {
    let b = text.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let (Some(year), Some(month), Some(day)) =
        (digits(&b[0..4]), digits(&b[5..7]), digits(&b[8..10]))
    else {
        return false;
    };
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return false;
    }
    let rest = &b[10..];
    if rest.is_empty() {
        return true;
    }
    if rest[0] != b'T' && rest[0] != b' ' {
        return false;
    }
    reads_as_time(&rest[1..])
}

/// `HH:MM[:SS[.fraction]][zone][[Name]]`.
fn reads_as_time(b: &[u8]) -> bool {
    if b.len() < 5 || b[2] != b':' {
        return false;
    }
    let (Some(hour), Some(minute)) = (digits(&b[0..2]), digits(&b[3..5])) else {
        return false;
    };
    if hour > 23 || minute > 59 {
        return false;
    }
    let mut rest = &b[5..];
    if rest.first() == Some(&b':') {
        let Some(second) = rest.get(1..3).and_then(digits) else {
            return false;
        };
        if second > 59 {
            return false;
        }
        rest = &rest[3..];
        if rest.first() == Some(&b'.') {
            let fraction = rest[1..].iter().take_while(|c| c.is_ascii_digit()).count();
            if !(1..=9).contains(&fraction) {
                return false;
            }
            rest = &rest[1 + fraction..];
        }
    }
    match rest.first() {
        Some(b'Z') => rest = &rest[1..],
        Some(b'+' | b'-') => {
            let Some(after) = offset(&rest[1..]) else {
                return false;
            };
            rest = after;
        }
        _ => {}
    }
    match rest {
        [] => true,
        [b'[', name @ .., b']'] => {
            !name.is_empty() && name.iter().all(|c| c.is_ascii_graphic() && *c != b'[')
        }
        _ => false,
    }
}

/// An offset after its sign: `HH`, `HHMM` or `HH:MM`. Returns what follows.
fn offset(b: &[u8]) -> Option<&[u8]> {
    let hours = digits(b.get(0..2)?)?;
    if hours > 18 {
        return None;
    }
    let rest = &b[2..];
    let minutes = match rest {
        [b':', m1, m2, ..] => Some((digits(&[*m1, *m2])?, &rest[3..])),
        [m1, m2, ..] if m1.is_ascii_digit() => Some((digits(&[*m1, *m2])?, &rest[2..])),
        _ => None,
    };
    match minutes {
        Some((m, after)) if m <= 59 => Some(after),
        Some(_) => None,
        None => Some(rest),
    }
}

fn digits(b: &[u8]) -> Option<u32> {
    if b.is_empty() || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    b.iter().try_fold(0u32, |n, c| {
        n.checked_mul(10)?.checked_add(u32::from(c - b'0'))
    })
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        2 if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// What one profile statement reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// `sampled`, `present`.
    Counts,
    /// `distinct`, bounded by `$cap`.
    Distinct,
    /// `lo`, `hi` of numbers or of one temporal type.
    Range,
    /// `shortest`, `longest` of strings.
    Lengths,
    /// A sample of strings, `v`.
    Texts,
    /// A sample of vectors, `v`.
    Vectors,
}

/// The type tests a range can be read for: numbers first, then the temporal
/// types, each with the predicate written into the statement. Constants, so
/// no engine text goes into a statement.
const NUMBER_TEST: &str = "v IS :: INTEGER OR v IS :: FLOAT";
const TEMPORAL_TESTS: [(&str, &str); 5] = [
    ("DATE", "v IS :: DATE"),
    ("LOCAL DATETIME", "v IS :: LOCAL DATETIME"),
    ("LOCAL TIME", "v IS :: LOCAL TIME"),
    ("ZONED DATETIME", "v IS :: ZONED DATETIME"),
    ("ZONED TIME", "v IS :: ZONED TIME"),
];

/// The start of every profile statement: at most `$sample` of the owner's
/// nodes or relationships, bound to `n`.
fn head(owner: &Owner) -> String {
    let name = quote_name(owner.name());
    match owner {
        Owner::Label(_) => format!("MATCH (n:{name}) WITH n LIMIT $sample"),
        Owner::RelationshipType(_) => format!("MATCH ()-[n:{name}]->() WITH n LIMIT $sample"),
    }
}

fn param(name: &str, n: u64) -> (String, Value) {
    (name.to_owned(), Value::Integer(n as i64))
}

/// The statements of a profile, with what each reads.
fn steps(row: &PropertyRow) -> Vec<(Step, String, Params)> {
    let head = head(&row.owner);
    let base = || {
        Params::from([
            ("property".to_owned(), Value::String(row.property.clone())),
            param("sample", PROFILE_SAMPLE),
        ])
    };
    let with = |extra: (String, Value)| {
        let mut params = base();
        params.insert(extra.0, extra.1);
        params
    };
    let types = base_types(&row.types);
    let mut out = vec![
        (
            Step::Counts,
            format!("{head} RETURN count(n) AS sampled, count(n[$property]) AS present"),
            base(),
        ),
        (
            Step::Distinct,
            format!(
                "{head} WITH DISTINCT n[$property] AS v WHERE v IS NOT NULL \
                 WITH v LIMIT $cap RETURN count(v) AS distinct"
            ),
            // One more than the cap, to tell "exactly the cap" from "over".
            with(param("cap", DISTINCT_CAP + 1)),
        ),
    ];
    let number = types.iter().any(|t| matches!(*t, "INTEGER" | "FLOAT"));
    let temporal = TEMPORAL_TESTS
        .iter()
        .find(|(name, _)| types.contains(name))
        .map(|(_, test)| *test);
    if let Some(test) = if number { Some(NUMBER_TEST) } else { temporal } {
        out.push((
            Step::Range,
            format!("{head} WITH n[$property] AS v WHERE {test} RETURN min(v) AS lo, max(v) AS hi"),
            base(),
        ));
    }
    if types.contains(&"STRING") {
        out.push((
            Step::Lengths,
            format!(
                "{head} WITH n[$property] AS v WHERE v IS :: STRING \
                 RETURN min(size(v)) AS shortest, max(size(v)) AS longest"
            ),
            base(),
        ));
        out.push((
            Step::Texts,
            format!("{head} WITH n[$property] AS v WHERE v IS :: STRING RETURN v LIMIT $texts"),
            with(param("texts", TEXT_SAMPLE)),
        ));
    }
    if types
        .iter()
        .any(|t| t.starts_with("VECTOR") || t.starts_with("LIST<FLOAT"))
    {
        out.push((
            Step::Vectors,
            format!(
                "{head} WITH n[$property] AS v WHERE v IS :: VECTOR OR v IS :: LIST<FLOAT> \
                 RETURN v LIMIT $vectors"
            ),
            with(param("vectors", PROFILE_VECTOR_SAMPLE)),
        ));
    }
    out
}

/// The statements a profile of `row` runs, in order, each with its
/// parameters: `$property`, `$sample`, and `$cap`, `$texts` or `$vectors`
/// where it needs one. Which statements run depends on the types the catalog
/// saw: a range for numbers or dates, lengths and a sample for strings, a
/// sample for vectors.
pub fn profile_statements(row: &PropertyRow) -> Vec<(String, Params)> {
    steps(row)
        .into_iter()
        .map(|(_, statement, params)| (statement, params))
        .collect()
}

/// The options a profile's statements run with: the caller's safe mode, no
/// row limit (each statement bounds its own rows), a timeout always (the
/// catalog's 30 s when `options` has none, ADR-0048), the data namespace.
pub fn profile_options(options: RunOptions) -> RunOptions {
    catalog_options(options)
}

/// Profiles `row` in one job on the session's thread. Returns at once.
///
/// Each statement runs under [`profile_options`], so it carries a timeout.
/// The job checks the cancel token before each statement; cancelling the
/// [`Pending`] also stops the running one where the engine next checks. A
/// failed, timed-out or cancelled profile gives no profile.
pub fn profile(session: &Session, row: &PropertyRow, options: RunOptions) -> Pending<Profile> {
    let options = profile_options(options);
    let steps = steps(row);
    session.submit(move |engine, cancel| {
        let mut profile = Profile::default();
        for (step, statement, params) in &steps {
            if cancel.is_cancelled() {
                return Err(SessionError::Cancelled);
            }
            let result = engine.run(statement, params, &options, cancel)?;
            read_step(&mut profile, *step, &result, statement)?;
        }
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        Ok(profile)
    })
}

fn column(result: &ResultSet, statement: &str, name: &str) -> Result<usize, SessionError> {
    result
        .column_index(name)
        .ok_or_else(|| SessionError::Engine {
            message: format!("`{statement}` returned no `{name}` column"),
        })
}

/// The value in column `name` of the first row; null when there is none.
fn first<'a>(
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

fn count(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(n) => u64::try_from(*n).ok(),
        _ => None,
    }
}

fn not_null(value: &Value) -> Option<Value> {
    (*value != Value::Null).then(|| value.clone())
}

/// Every value in column `v`.
fn values<'a>(
    result: &'a ResultSet,
    statement: &str,
) -> Result<impl Iterator<Item = &'a Value>, SessionError> {
    let at = column(result, statement, "v")?;
    Ok(result.rows.iter().filter_map(move |row| row.get(at)))
}

/// Reads one statement's result into `profile`.
fn read_step(
    profile: &mut Profile,
    step: Step,
    result: &ResultSet,
    statement: &str,
) -> Result<(), SessionError> {
    match step {
        Step::Counts => {
            profile.sampled = count(first(result, statement, "sampled")?).unwrap_or(0);
            profile.present = count(first(result, statement, "present")?).unwrap_or(0);
        }
        Step::Distinct => {
            let n = count(first(result, statement, "distinct")?).unwrap_or(0);
            profile.distinct = n.min(DISTINCT_CAP);
            profile.distinct_capped = n > DISTINCT_CAP;
        }
        Step::Range => {
            profile.min = not_null(first(result, statement, "lo")?);
            profile.max = not_null(first(result, statement, "hi")?);
        }
        Step::Lengths => {
            let shortest = count(first(result, statement, "shortest")?);
            let longest = count(first(result, statement, "longest")?);
            profile.length = shortest.zip(longest);
        }
        Step::Texts => {
            let mut any = false;
            let mut all = true;
            for value in values(result, statement)? {
                if let Value::String(text) = value {
                    any = true;
                    all &= reads_as_date(text);
                }
            }
            profile.date_as_text = any && all;
        }
        Step::Vectors => {
            let vectors: Vec<VectorData> = values(result, statement)?
                .filter_map(VectorData::from_value)
                .collect();
            profile.vector = vector_profile(&vectors);
        }
    }
    Ok(())
}

/// The most common dimension of `vectors`, and the share that are sparse.
/// `None` for no vectors.
pub fn vector_profile(vectors: &[VectorData]) -> Option<VectorProfile> {
    if vectors.is_empty() {
        return None;
    }
    let mut by_dimension: BTreeMap<usize, usize> = BTreeMap::new();
    let mut sparse = 0usize;
    for vector in vectors {
        let s = summary(&vector.values);
        *by_dimension.entry(s.dimension).or_default() += 1;
        if s.dimension > 0 && s.non_zero as f64 <= SPARSE_MAX_FRACTION * s.dimension as f64 {
            sparse += 1;
        }
    }
    // The most common; the smaller dimension on a tie.
    let dimension = by_dimension
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map_or(0, |(d, _)| *d);
    Some(VectorProfile {
        dimension,
        sparse_share: sparse as f64 / vectors.len() as f64,
    })
}

/// A minimum or maximum as the profile shows it: numbers as the table shows them, dates and
/// times readable. A zoned date-time is shown on `zone`'s clock with its offset, as the table
/// shows it (issue #294); `None` keeps the clock it was stored with. The caller passes the
/// device's zone: the core never reads it. `None` for a value of another kind.
pub fn range_text(value: &Value, zone: Option<Tz>) -> Option<String> {
    Some(match value {
        Value::Integer(n) => format_integer(*n),
        Value::Float(f) => format_float(*f),
        Value::Date(d) => readable_date(d),
        Value::DateTime(dt) => readable_datetime_in(dt, zone),
        Value::LocalDateTime(dt) => readable_local_datetime(dt),
        Value::LocalTime(t) => readable_local_time(t),
        Value::Time(t) => readable_time(t),
        _ => return None,
    })
}

/// A whole number as a percentage of another, rounded: `85%`. Below 1% but
/// not zero reads `<1%`.
fn percent(part: u64, whole: u64) -> String {
    if whole == 0 {
        return "0%".to_owned();
    }
    let pct = (part as f64 * 100. / whole as f64).round();
    if pct == 0. && part > 0 {
        "<1%".to_owned()
    } else {
        format!("{pct}%")
    }
}

/// The share of the owner's nodes or relationships that have the property:
/// `85% of 20 nodes`, or `85% of a sample of 10,000` when the owner has more
/// than were sampled.
pub fn share_text(profile: &Profile, owner: &Owner, owner_count: Count) -> String {
    let what = match owner.entity() {
        EntityKind::Node => "nodes",
        EntityKind::Relationship => "relationships",
    };
    if profile.sampled == 0 {
        return format!("No {what}");
    }
    let share = percent(profile.present, profile.sampled);
    let sampled = group_thousands(profile.sampled as usize);
    match owner_count.known() {
        Some(total) if total > profile.sampled => {
            format!("{share} of a sample of {sampled}")
        }
        _ => format!("{share} of {sampled} {what}"),
    }
}

/// One line of what a profile found, without the share:
/// `20 distinct · 8 Jan 2024 to 7 Jan 2026 · length 10`. Zoned date-times
/// read on `zone`'s clock ([`range_text`]).
pub fn profile_details(profile: &Profile, zone: Option<Tz>) -> String {
    let mut parts = Vec::new();
    if profile.present > 0 {
        parts.push(if profile.distinct_capped {
            format!("over {} distinct", group_thousands(DISTINCT_CAP as usize))
        } else {
            format!("{} distinct", group_thousands(profile.distinct as usize))
        });
    }
    if let (Some(lo), Some(hi)) = (
        profile.min.as_ref().and_then(|v| range_text(v, zone)),
        profile.max.as_ref().and_then(|v| range_text(v, zone)),
    ) {
        parts.push(if lo == hi {
            lo
        } else {
            format!("{lo} to {hi}")
        });
    }
    if let Some((short, long)) = profile.length {
        parts.push(if short == long {
            format!("length {short}")
        } else {
            format!("length {short} to {long}")
        });
    }
    if let Some(vector) = profile.vector {
        parts.push(format!(
            "{} dimensions, {}% sparse",
            vector.dimension,
            (vector.sparse_share * 100.).round()
        ));
    }
    parts.join(" · ")
}
