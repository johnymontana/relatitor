//! The Time lens (issue #43, ADR-0026, ADR-0018): nodes with a date, counted
//! per day and drawn as a year heatmap, or as bars per week, month or year.
//!
//! # Counts
//!
//! Counts are grouped in Cypher by the filter compiler
//! ([`Output::CountsByGrain`]): [`years_statement`] counts per year over the
//! lens's filter, and [`year_statement`] counts per day within one year. Both
//! take the shared filter of the Explore frame with its own date range left
//! out: the shared range is what the lens draws as the selection, so it does
//! not narrow the lens's own counts (provisional, stated in the pull request).
//! Every value is a parameter; each statement ends in a `LIMIT` on the number
//! of buckets ([`YEAR_LIMIT`], [`DAY_LIMIT`]), which keeps it within safe mode.
//! The counts are over every node that matches, and the statement timeout
//! bounds the work (ADR-0048).
//!
//! The day of a zoned date-time is its day on its own clock, as
//! `date.truncate('day', …)` gives it. A year's day query on a zoned property
//! asks for a range one day wider at each end, in UTC, so that a value whose
//! own day is in the year but whose instant falls on either side of the UTC
//! year is counted; [`day_counts`] drops the days outside the year.
//!
//! Weeks are never grouped by the engine: `date.truncate('week', …)` gives
//! ISO weeks, which start on Monday. [`weeks`] groups the year's days by the
//! week start the system says (ADR-0026), passed in as a [`Weekday`].
//!
//! # State
//!
//! [`TimeLensState`] holds the property, the year and the grain, and caches
//! the year list per property and the day counts per property and year.
//! The [`Basis`] includes the snapshot time, the non-date conditions and any
//! brush traversal with the resolved point property. Any change clears the
//! counts and failures. A new selection of days leaves them intact.
//!
//! # Months, gaps and weekdays (issue #45)
//!
//! [`months_statement`] counts per month over the whole range, grouped in
//! Cypher like the years, with the filter's date range left out, at most
//! [`MONTH_LIMIT`] months; [`all_months`] fills the empty months between the
//! first and the last. [`gaps`] finds the periods that are thin compared with
//! their neighbours by a stated rule (provisional): the typical month is the
//! median of the months with data; a month is thin when it holds less than a
//! [`GAP_SHARE`]th of that; a run of thin months that touches neither end of
//! the range is a gap when the median of up to [`GAP_CONTEXT`] months on each
//! side holds at least one node and at least [`GAP_SHARE`] times the run's
//! busiest month. [`weekday_counts`] counts by weekday over the year in view,
//! from the day counts already read, so they need no statement of their own
//! and agree with the heatmap (provisional).
//!
//! # Inferred dates (issue #336)
//!
//! Text that reads as a date ([`PropertyKind::TextDate`]) and integer years
//! ([`PropertyKind::YearInteger`]) are read for viewing and marked inferred
//! (ADR-0026). The engine cannot group or filter them as dates, so
//! [`inferred_statement`] counts the nodes per value, grouped in the engine,
//! at most [`INFERRED_LIMIT`] values, the commonest first; the core reads the
//! values ([`inferred_counts`]) and the charts take the same day counts as for
//! real dates ([`day_counts_from`]). The formats read are provisional and are
//! exactly what the profiler counts as a text date
//! ([`crate::catalog::reads_as_date`]): `YYYY-MM-DD`, or an ISO date-time
//! with `T` or a space, optional seconds and fraction, `Z` or an offset, and
//! an optional `[Zone]`. The day is the date part, its day on its own clock.
//! The date must exist. A year is an integer from 1000 to 2100
//! ([`parse_year`]); it has no day, so a year property shows the Year grain
//! only. Everything else is listed as not read ([`Unparsed`]).
//!
//! # Sparkline (issue #336)
//!
//! For the selected node, a relationship property over time:
//! [`spark_series`] pairs real dates and numbers on each relationship type.
//! [`spark_statement`] reads the node's relationships for the chosen series,
//! at most [`SPARK_LIMIT`], oldest first.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

use chrono::{Datelike, NaiveDate};

pub use super::dates::TimeProperty;
use super::dates::{DateBounds, DateRead};
use super::filter::{
    CompiledFilter, DateRange, Filter, FilterError, Grain, Output, compile, compile_read,
};
use super::frame::ExploreFrame;
use super::profile::{PropertyKind, TypeProfile, YEAR_RANGE};
use crate::catalog::{Catalog, Owner, base_types, reads_as_date};
use crate::query::param_row;
use crate::result::{Date, DateTime, LocalDateTime, LocalTime, Value, group_thousands};
use crate::session::Params;

/// Midnight, the time of every bound the lens writes.
const MIDNIGHT: LocalTime = LocalTime {
    hour: 0,
    minute: 0,
    second: 0,
    nanosecond: 0,
};

/// At most this many year buckets are asked for.
pub const YEAR_LIMIT: usize = 500;

/// At most this many day buckets are asked for in one year: a leap year and
/// the day at each end of a widened range fit.
pub const DAY_LIMIT: usize = 370;

/// What the lens groups by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TimeGrain {
    /// The year heatmap.
    #[default]
    Day,
    Week,
    Month,
    Year,
}

impl TimeGrain {
    pub const ALL: [TimeGrain; 4] = [Self::Day, Self::Week, Self::Month, Self::Year];

    /// The grain's name on its segment.
    pub fn title(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Year => "Year",
        }
    }

    /// The grain in lower case, as start words write it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }

    /// The grain named `word`, in any case.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|g| g.word().eq_ignore_ascii_case(word.trim()))
    }

    /// Its position in [`TimeGrain::ALL`].
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|g| *g == self)
            .expect("every grain is in ALL")
    }
}

/// A day of the week, for the week start the system says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl Weekday {
    /// Monday first.
    pub const ALL: [Weekday; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    /// Days after Monday, 0 to 6.
    pub fn from_monday(self) -> u8 {
        self as u8
    }

    /// The day numbered as Apple's calendars number it: 1 is Sunday, 2
    /// Monday, up to 7, Saturday. `None` for any other number.
    pub fn from_sunday_one(n: i64) -> Option<Self> {
        match n {
            1 => Some(Self::Sunday),
            2..=7 => Some(Self::ALL[(n - 2) as usize]),
            _ => None,
        }
    }

    /// The day's short name: Mon, Tue and so on.
    pub fn short(self) -> &'static str {
        match self {
            Self::Monday => "Mon",
            Self::Tuesday => "Tue",
            Self::Wednesday => "Wed",
            Self::Thursday => "Thu",
            Self::Friday => "Fri",
            Self::Saturday => "Sat",
            Self::Sunday => "Sun",
        }
    }

    fn of(date: NaiveDate) -> Self {
        Self::ALL[date.weekday().num_days_from_monday() as usize]
    }
}

/// The seven days in the order the heatmap's rows show them, starting on
/// `first`.
pub fn weekday_order(first: Weekday) -> [Weekday; 7] {
    std::array::from_fn(|i| Weekday::ALL[(first.from_monday() as usize + i) % 7])
}

/// The row of `day` in a week that starts on `first`: 0 to 6.
fn row_of(day: Weekday, first: Weekday) -> u8 {
    (day.from_monday() + 7 - first.from_monday()) % 7
}

impl TimeProperty {
    /// `Label.property`, as the picker lists it and as the cache keys it.
    pub fn name(&self) -> String {
        format!("{}.{}", self.label, self.property)
    }

    /// The property's type as the picker shows it beside the name.
    pub fn kind_words(&self) -> &'static str {
        match self.kind {
            PropertyKind::Date => "DATE",
            PropertyKind::DateTime { zoned: true } => "ZONED DATETIME",
            PropertyKind::DateTime { zoned: false } => "LOCAL DATETIME",
            PropertyKind::TextDate { .. } => "TEXT · inferred",
            PropertyKind::YearInteger => "INTEGER YEAR · inferred",
            _ => "",
        }
    }

    /// Whether the lens reads the dates from text or from integer years
    /// (issue #336): shown for viewing, never filtered in the engine.
    pub fn is_inferred(&self) -> bool {
        is_inferred_kind(&self.kind)
    }

    /// Whether the property holds integer years, which have no day.
    pub fn is_year(&self) -> bool {
        self.kind == PropertyKind::YearInteger
    }
}

fn is_inferred_kind(kind: &PropertyKind) -> bool {
    matches!(
        kind,
        PropertyKind::TextDate { .. } | PropertyKind::YearInteger
    )
}

fn is_lens_kind(kind: &PropertyKind) -> bool {
    matches!(kind, PropertyKind::Date | PropertyKind::DateTime { .. }) || is_inferred_kind(kind)
}

/// Every date and date-time property of every label the profiler found
/// ([`TypeProfile::dates`]), those of `label` first, each group in the
/// profile's order. Relationship properties are left out: the lens counts
/// nodes.
pub fn time_properties(profile: &TypeProfile, label: Option<&str>) -> Vec<TimeProperty> {
    let all: Vec<TimeProperty> = profile
        .dates()
        .filter_map(|p| match &p.owner {
            Owner::Label(l) => Some(TimeProperty {
                label: l.clone(),
                property: p.property.clone(),
                kind: p.kind.clone(),
            }),
            Owner::RelationshipType(_) => None,
        })
        .collect();
    let (mut first, rest): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|p| label.is_some_and(|l| p.label == l));
    first.extend(rest);
    first
}

/// What the Time lens's picker lists (issue #336): every property of
/// [`time_properties`], and the text dates and integer years of every label
/// ([`PropertyKind::TextDate`], [`PropertyKind::YearInteger`]), each label's
/// real dates before its inferred ones, the labels in the profile's order,
/// those of `label` first. [`time_properties`] itself keeps only real dates,
/// because the filter bar's date control filters in the engine.
pub fn lens_properties(profile: &TypeProfile, label: Option<&str>) -> Vec<TimeProperty> {
    let candidates: Vec<TimeProperty> = profile
        .properties
        .iter()
        .filter(|p| is_lens_kind(&p.kind))
        .filter_map(|p| match &p.owner {
            Owner::Label(l) => Some(TimeProperty {
                label: l.clone(),
                property: p.property.clone(),
                kind: p.kind.clone(),
            }),
            Owner::RelationshipType(_) => None,
        })
        .collect();
    let mut labels: Vec<&str> = Vec::new();
    for p in &candidates {
        if !labels.contains(&p.label.as_str()) {
            labels.push(&p.label);
        }
    }
    if let Some(at) = label.and_then(|l| labels.iter().position(|x| *x == l)) {
        let first = labels.remove(at);
        labels.insert(0, first);
    }
    let mut out = Vec::with_capacity(candidates.len());
    for l in labels {
        let (inferred, real): (Vec<&TimeProperty>, Vec<&TimeProperty>) = candidates
            .iter()
            .filter(|p| p.label == l)
            .partition(|p| p.is_inferred());
        out.extend(real.into_iter().cloned());
        out.extend(inferred.into_iter().cloned());
    }
    out
}

/// The filter the lens counts over: the frame's filter when it is on the
/// property's label, else the label alone, with its date range left out.
pub fn lens_filter(frame: Option<&Filter>, property: &TimeProperty) -> Filter {
    let mut filter = match frame {
        Some(f) if f.label == property.label => f.clone(),
        _ => Filter::label(property.label.clone()),
    };
    filter.dates = None;
    filter
}

/// The statement that counts `filter`'s nodes per year of `property`, at
/// most [`YEAR_LIMIT`] years. The filter's date range is left out.
pub fn years_statement(filter: &Filter, property: &str) -> Result<CompiledFilter, FilterError> {
    grain_statement(filter, property, Grain::Year, YEAR_LIMIT, None, None)
}

/// The statement that counts `filter`'s nodes per day of `property` in
/// `year`, at most [`DAY_LIMIT`] days. The filter's date range is replaced by
/// the year, in the property's own kind ([`year_range`]).
pub fn year_statement(
    filter: &Filter,
    property: &str,
    kind: &PropertyKind,
    year: i32,
) -> Result<CompiledFilter, FilterError> {
    grain_statement(
        filter,
        property,
        Grain::Day,
        DAY_LIMIT,
        Some(year_range(property, kind, year)),
        None,
    )
}

fn grain_statement(
    filter: &Filter,
    property: &str,
    grain: Grain,
    limit: usize,
    range: Option<DateRange>,
    read: Option<&DateRead>,
) -> Result<CompiledFilter, FilterError> {
    let mut filter = filter.clone();
    filter.dates = range;
    compile_read(
        &filter,
        &Output::CountsByGrain {
            property: property.to_owned(),
            grain,
            limit,
        },
        read,
    )
}

/// The range a year's day query asks for. A `DATE` takes 1 January of `year`
/// to 1 January of the next; a local date-time the same at midnight. A zoned
/// date-time takes 31 December of the year before to 2 January of the next,
/// at midnight UTC, so that a value whose own day is in the year is inside
/// whatever its offset.
pub fn year_range(property: &str, kind: &PropertyKind, year: i32) -> DateRange {
    let year = i64::from(year);
    let first = date(year, 1, 1);
    let after = date(year + 1, 1, 1);
    let bounds = match kind {
        PropertyKind::DateTime { zoned: true } => DateBounds::Zoned(
            utc_midnight(date(year - 1, 12, 31)),
            utc_midnight(date(year + 1, 1, 2)),
        ),
        PropertyKind::DateTime { zoned: false } => {
            DateBounds::Local(local_midnight(first), local_midnight(after))
        }
        _ => DateBounds::Dates(first, after),
    };
    DateRange::direct(property, bounds)
}

/// A click or drag selects the days `from` to `to_inclusive` in either order.
/// For zoned date-times, compare the same calendar days as the heatmap
/// (issue #411). Local date-times still take local midnight at each end.
pub fn day_range(property: &str, from: Date, to_inclusive: Date, kind: &PropertyKind) -> DateRange {
    let first = from.min(to_inclusive);
    let after = add_days(from.max(to_inclusive), 1);
    let bounds = match kind {
        PropertyKind::DateTime { zoned: false } => {
            DateBounds::Local(local_midnight(first), local_midnight(after))
        }
        PropertyKind::DateTime { zoned: true } => DateBounds::ZonedDays(first, after),
        _ => DateBounds::Dates(first, after),
    };
    DateRange::direct(property, bounds)
}

/// The days a shared date range covers, first and last, when it is on
/// `property`: what the lens draws as selected.
pub fn selected_days(range: &DateRange, property: &str) -> Option<(Date, Date)> {
    if range.property() != property {
        return None;
    }
    let (first, end, midnight) = match &range.bounds {
        DateBounds::Dates(a, b) | DateBounds::ZonedDays(a, b) => (*a, *b, true),
        DateBounds::Local(a, b) => (a.date, b.date, b.time == MIDNIGHT),
        DateBounds::Zoned(a, b) => (a.date, b.date, b.time == MIDNIGHT),
    };
    let last = if midnight { add_days(end, -1) } else { end };
    (first <= last).then_some((first, last))
}

fn value_day(value: &Value) -> Option<Date> {
    match value {
        Value::Date(d) => Some(*d),
        Value::LocalDateTime(t) => Some(t.date),
        Value::DateTime(t) => Some(t.date),
        _ => None,
    }
}

/// How many nodes fall on each day of one year.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DayCounts {
    pub year: i32,
    /// Only days with at least one node.
    pub by_day: BTreeMap<Date, u64>,
}

impl DayCounts {
    /// Every node counted in the year.
    pub fn total(&self) -> u64 {
        self.by_day.values().sum()
    }

    /// The count of `day`, 0 when none.
    pub fn on(&self, day: Date) -> u64 {
        self.by_day.get(&day).copied().unwrap_or(0)
    }
}

/// The day counts of `year` from the rows of [`year_statement`]: a date and
/// a count each. Days outside the year, which a widened range brings in, are
/// dropped; so are rows that are not a date and a count.
pub fn day_counts(year: i32, rows: &[Vec<Value>]) -> DayCounts {
    let by_day = rows
        .iter()
        .filter_map(|row| bucket(row))
        .filter(|(day, _)| day.year == i64::from(year))
        .collect();
    DayCounts { year, by_day }
}

/// The years with data and their counts, oldest first, from the rows of
/// [`years_statement`].
pub fn year_counts(rows: &[Vec<Value>]) -> Vec<(i32, u64)> {
    let mut years: Vec<(i32, u64)> = rows
        .iter()
        .filter_map(|row| bucket(row))
        .filter_map(|(day, count)| i32::try_from(day.year).ok().map(|y| (y, count)))
        .collect();
    years.sort();
    years
}

fn bucket(row: &[Value]) -> Option<(Date, u64)> {
    match (row.first()?, row.get(1)?) {
        (Value::Date(day), Value::Integer(count)) => Some((*day, u64::try_from(*count).ok()?)),
        _ => None,
    }
}

/// Every year from the first to the last with data, with 0 for the years in
/// between that have none, for the Year bars. When the span is more than
/// [`YEAR_LIMIT`] years, only the years with data.
pub fn year_bars(years: &[(i32, u64)]) -> Vec<(i32, u64)> {
    let (Some(first), Some(last)) = (years.first(), years.last()) else {
        return Vec::new();
    };
    let span = i64::from(last.0) - i64::from(first.0) + 1;
    if span > YEAR_LIMIT as i64 {
        return years.to_vec();
    }
    let counts: HashMap<i32, u64> = years.iter().copied().collect();
    (first.0..=last.0)
        .map(|y| (y, counts.get(&y).copied().unwrap_or(0)))
        .collect()
}

/// The weeks of the year, each from the day the week starts (`first`, the
/// system's week start) with the count of the year's days in it. The first
/// week can start in December of the year before; days outside the year are
/// not counted. Every week is listed, empty ones with 0.
pub fn weeks(days: &DayCounts, first: Weekday) -> Vec<(Date, u64)> {
    let Some((jan1, dec31)) = year_ends(days.year) else {
        return Vec::new();
    };
    let mut start = jan1 - chrono::Days::new(u64::from(row_of(Weekday::of(jan1), first)));
    let mut out = Vec::new();
    while start <= dec31 {
        let count = (0..7u64)
            .map(|i| start + chrono::Days::new(i))
            .filter(|d| d.year() == days.year)
            .map(|d| days.on(to_date(d)))
            .sum();
        out.push((to_date(start), count));
        start = start + chrono::Days::new(7);
    }
    out
}

/// The count of each month of the year, January first.
pub fn months(days: &DayCounts) -> [u64; 12] {
    let mut months = [0; 12];
    for (day, count) in &days.by_day {
        if let Some(m) = months.get_mut(usize::from(day.month).wrapping_sub(1)) {
            *m += count;
        }
    }
    months
}

/// One day of the year heatmap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeatCell {
    pub date: Date,
    /// 0 is the week's first day.
    pub row: u8,
    /// The week of the year, from 0: the week holding 1 January.
    pub column: u8,
    pub count: u64,
    /// The band of the amounts scale, 0 (`h1`) to 3 (`h4`); `None` for a
    /// day with no nodes.
    pub band: Option<u8>,
}

/// Every day of the year as a heatmap cell, in date order: a row per weekday
/// in the week starting on `first`, and a column per week. Up to 54 columns.
pub fn heatmap(days: &DayCounts, first: Weekday) -> Vec<HeatCell> {
    let Some((jan1, dec31)) = year_ends(days.year) else {
        return Vec::new();
    };
    let max = days.by_day.values().copied().max().unwrap_or(0);
    let offset = u32::from(row_of(Weekday::of(jan1), first));
    jan1.iter_days()
        .take_while(|d| *d <= dec31)
        .map(|d| {
            let date = to_date(d);
            let count = days.on(date);
            let index = d.ordinal0() + offset;
            HeatCell {
                date,
                row: (index % 7) as u8,
                column: (index / 7) as u8,
                count,
                band: band(count, max),
            }
        })
        .collect()
}

/// How many columns the heatmap of `year` has.
pub fn heatmap_columns(year: i32, first: Weekday) -> u8 {
    let Some((jan1, dec31)) = year_ends(year) else {
        return 0;
    };
    let offset = u32::from(row_of(Weekday::of(jan1), first));
    ((dec31.ordinal0() + offset) / 7 + 1) as u8
}

/// The column where each month of `year` starts, January first: where the
/// heatmap writes the month's name.
pub fn month_columns(year: i32, first: Weekday) -> [u8; 12] {
    let mut columns = [0; 12];
    let Some((jan1, _)) = year_ends(year) else {
        return columns;
    };
    let offset = u32::from(row_of(Weekday::of(jan1), first));
    for (m, column) in columns.iter_mut().enumerate() {
        if let Some(d) = NaiveDate::from_ymd_opt(year, m as u32 + 1, 1) {
            *column = ((d.ordinal0() + offset) / 7) as u8;
        }
    }
    columns
}

/// The highest count of each band, `h1` to `h4`, when the busiest day holds
/// `max`. The rule: a day with `count` nodes is in band `ceil(4 × count /
/// max) − 1`, so band `i` holds the counts above `i/4` of the busiest day's
/// and up to `(i+1)/4` of it, and the busiest day is always in the strongest
/// band. A band can be empty when `max` is under 4.
pub fn bands(max: u64) -> [u64; 4] {
    std::array::from_fn(|i| max.saturating_mul(i as u64 + 1) / 4)
}

/// The band of a day with `count` nodes when the busiest holds `max`; `None`
/// for a day with none. See [`bands`].
pub fn band(count: u64, max: u64) -> Option<u8> {
    if count == 0 || max == 0 {
        return None;
    }
    let count = count.min(max);
    Some(((4 * u128::from(count)).div_ceil(u128::from(max)) - 1).min(3) as u8)
}

/// The day with the most nodes, the earliest when several tie.
pub fn busiest(days: &DayCounts) -> Option<(Date, u64)> {
    days.by_day
        .iter()
        .fold(None, |best: Option<(Date, u64)>, (day, count)| match best {
            Some((_, most)) if most >= *count => best,
            _ => Some((*day, *count)),
        })
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A month's short name, 1 to 12.
pub fn month_name(month: u8) -> &'static str {
    MONTHS
        .get(usize::from(month).wrapping_sub(1))
        .copied()
        .unwrap_or("")
}

/// A day in words: `Fri 1 Mar 2024`.
pub fn day_words(day: Date) -> String {
    let weekday = to_naive(day).map(|d| Weekday::of(d).short());
    match weekday {
        Some(w) => format!("{w} {} {} {}", day.day, month_name(day.month), day.year),
        None => day.to_string(),
    }
}

/// A count of nodes in words: `1 node`, `1,204 nodes`.
pub fn count_words(count: u64) -> String {
    let n = group_thousands(usize::try_from(count).unwrap_or(usize::MAX));
    if count == 1 {
        format!("{n} node")
    } else {
        format!("{n} nodes")
    }
}

/// What a cell's tooltip says: the day and its count.
pub fn cell_words(cell: &HeatCell) -> String {
    format!("{} · {}", day_words(cell.date), count_words(cell.count))
}

/// The busiest day in words, as the legend ends.
pub fn busiest_words(days: &DayCounts) -> String {
    match busiest(days) {
        Some((day, count)) => format!("Busiest day: {}, {}", day_words(day), count_words(count)),
        None => format!("No nodes in {}", days.year),
    }
}

fn date(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

fn local_midnight(date: Date) -> LocalDateTime {
    LocalDateTime {
        date,
        time: MIDNIGHT,
    }
}

fn utc_midnight(date: Date) -> DateTime {
    DateTime {
        date,
        time: MIDNIGHT,
        offset_seconds: 0,
        zone: None,
    }
}

fn to_naive(day: Date) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(
        i32::try_from(day.year).ok()?,
        u32::from(day.month),
        u32::from(day.day),
    )
}

fn to_date(d: NaiveDate) -> Date {
    Date {
        year: i64::from(d.year()),
        month: d.month() as u8,
        day: d.day() as u8,
    }
}

/// `day` moved by `n` days; unchanged when it is outside chrono's range.
pub fn add_days(day: Date, n: i64) -> Date {
    let Some(d) = to_naive(day) else {
        return day;
    };
    let moved = if n >= 0 {
        d.checked_add_days(chrono::Days::new(n.unsigned_abs()))
    } else {
        d.checked_sub_days(chrono::Days::new(n.unsigned_abs()))
    };
    moved.map_or(day, to_date)
}

fn year_ends(year: i32) -> Option<(NaiveDate, NaiveDate)> {
    Some((
        NaiveDate::from_ymd_opt(year, 1, 1)?,
        NaiveDate::from_ymd_opt(year, 12, 31)?,
    ))
}

/// What the lens's counts were made over: the session's snapshot time and
/// the filter. When either changes, the cached counts are dropped.
#[derive(Debug, Clone, PartialEq)]
pub struct Basis {
    pub snapshot: SystemTime,
    pub filter: Filter,
    pub(super) read: Option<DateRead>,
}

/// A count the lens needs and has not got.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ask {
    /// The years with data, for the stepper and the Year bars.
    Years { property: TimeProperty },
    /// The days of one year.
    Days { property: TimeProperty, year: i32 },
    /// The months with data over the whole range, for the all-months chart
    /// and the gaps.
    Months { property: TimeProperty },
    /// Every value of an inferred property, counted (issue #336): the years,
    /// the days and the months all come from this one read.
    Inferred { property: TimeProperty },
}

impl Ask {
    /// The query shown in Show Cypher and read by the main chart.
    pub(super) fn for_lens(property: &TimeProperty, grain: TimeGrain, year: Option<i32>) -> Self {
        let property = property.clone();
        if property.is_inferred() {
            Self::Inferred { property }
        } else if grain != TimeGrain::Year
            && let Some(year) = year
        {
            Self::Days { property, year }
        } else {
            Self::Years { property }
        }
    }

    pub fn statement(&self, basis: &Basis) -> Result<CompiledFilter, FilterError> {
        self.on_read(&basis.filter, basis.read.as_ref())
    }

    pub(super) fn on_read(
        &self,
        filter: &Filter,
        read: Option<&DateRead>,
    ) -> Result<CompiledFilter, FilterError> {
        let (property, grain, limit, range) = match self {
            Self::Years { property } => (property, Grain::Year, YEAR_LIMIT, None),
            Self::Days { property, year } => (
                property,
                Grain::Day,
                DAY_LIMIT,
                Some(year_range(&property.property, &property.kind, *year)),
            ),
            Self::Months { property } => (property, Grain::Month, MONTH_LIMIT, None),
            Self::Inferred { property } => return inferred_statement(filter, &property.property),
        };
        grain_statement(filter, &property.property, grain, limit, range, read)
    }
}

/// The Time lens of one open database: the property, year and grain shown,
/// and the counts read for them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TimeLensState {
    pub property: Option<TimeProperty>,
    /// The year chosen with the stepper; `None` shows the latest with data.
    pub year: Option<i32>,
    pub grain: TimeGrain,
    basis: Option<Basis>,
    years: HashMap<String, Arc<Vec<(i32, u64)>>>,
    days: HashMap<(String, i32), Arc<DayCounts>>,
    /// The months per property, oldest first.
    months: HashMap<String, Arc<Vec<MonthCount>>>,
    /// The values of inferred properties, read and counted (issue #336).
    inferred: HashMap<String, Arc<InferredCounts>>,
    /// A failed read prevents only the same request on this basis (#438).
    failed: HashMap<Ask, String>,
}

impl TimeLensState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconcile the selected path, the current choice and the profile in
    /// that order. Without a valid choice only the filter label can supply
    /// a default. Clearing a stale choice resets the year too.
    pub fn reconcile(&mut self, frame: &ExploreFrame, profile: &TypeProfile) -> bool {
        let path = frame.date_path().map(|path| path.date).filter(|p| {
            profile
                .of(&Owner::Label(p.label.clone()), &p.property)
                .is_some_and(|entry| entry.kind == p.kind)
        });
        let next = path.or_else(|| {
            let label = &frame.filter.as_ref()?.label;
            let owner = Owner::Label(label.clone());
            // Keep the current choice first, then prefer a real date. Ties
            // stay in profile order, as in the picker. Only this label's
            // candidates matter, even on a store with a large schema.
            let current = self.property.as_ref().filter(|p| &p.label == label);
            let entry = profile
                .properties
                .iter()
                .filter(|p| p.owner == owner && is_lens_kind(&p.kind))
                .min_by_key(|p| {
                    let keep =
                        current.is_some_and(|c| c.property == p.property && c.kind == p.kind);
                    (!keep, is_inferred_kind(&p.kind))
                })?;
            Some(TimeProperty {
                label: label.clone(),
                property: entry.property.clone(),
                kind: entry.kind.clone(),
            })
        });
        self.change_property(next)
    }

    pub fn set_property(&mut self, property: TimeProperty) {
        self.change_property(Some(property));
    }

    /// Integer years have no day, so a year property shows the Year grain.
    fn change_property(&mut self, property: Option<TimeProperty>) -> bool {
        if self.property == property {
            return false;
        }
        if property.as_ref().is_some_and(TimeProperty::is_year) {
            self.grain = TimeGrain::Year;
        }
        self.property = property;
        self.year = None;
        true
    }

    /// The counts read for the inferred property shown, once read.
    pub fn inferred(&self) -> Option<&Arc<InferredCounts>> {
        let property = self.property.as_ref().filter(|p| p.is_inferred())?;
        self.inferred.get(&property.name())
    }

    /// Keeps the counts when `basis` is the one they were made over, else
    /// drops them. Returns whether they were dropped.
    pub fn rebase(&mut self, basis: Basis) -> bool {
        if self.basis.as_ref() == Some(&basis) {
            return false;
        }
        self.basis = Some(basis);
        self.years.clear();
        self.days.clear();
        self.months.clear();
        self.inferred.clear();
        self.failed.clear();
        true
    }

    pub fn basis(&self) -> Option<&Basis> {
        self.basis.as_ref()
    }

    /// The years with data of the property shown, once read.
    pub fn years(&self) -> Option<&Arc<Vec<(i32, u64)>>> {
        self.years.get(&self.property.as_ref()?.name())
    }

    /// The year shown: the one chosen, else the latest with data.
    pub fn year_shown(&self) -> Option<i32> {
        self.year
            .or_else(|| self.years().and_then(|y| y.last()).map(|(y, _)| *y))
    }

    /// The day counts of the year shown, once read.
    pub fn days(&self) -> Option<&Arc<DayCounts>> {
        let property = self.property.as_ref()?;
        self.days.get(&(property.name(), self.year_shown()?))
    }

    /// The months with data of the property shown, oldest first, once read.
    pub fn months(&self) -> Option<&Arc<Vec<MonthCount>>> {
        self.months.get(&self.property.as_ref()?.name())
    }

    /// A pending brush refresh must not display previous counts or errors.
    pub fn months_for(&self, expected: &Basis) -> Option<Result<&[MonthCount], &str>> {
        if self.basis() != Some(expected)
            || expected
                .read
                .as_ref()
                .is_some_and(|read| Some(&read.path.date) != self.property.as_ref())
        {
            return None;
        }
        if let Some(why) = self.months_failure() {
            return Some(Err(why));
        }
        self.months().map(|months| Ok(months.as_slice()))
    }

    fn failure_of(&self, ask: &Ask) -> Option<&str> {
        self.failed.get(ask).map(String::as_str)
    }

    fn monthly_request(&self) -> Option<Ask> {
        let property = self.property.as_ref()?;
        (!property.is_inferred() && self.months().is_none()).then(|| Ask::Months {
            property: property.clone(),
        })
    }

    pub fn months_failure(&self) -> Option<&str> {
        self.failure_of(&self.monthly_request()?)
    }

    pub fn months_ask(&self) -> Option<Ask> {
        self.monthly_request()
            .filter(|ask| self.failure_of(ask).is_none())
    }

    /// The main chart needs years, then the days of the year shown.
    /// Inferred dates supply all counts from a single request.
    fn chart_request(&self) -> Option<Ask> {
        let property = self.property.as_ref()?;
        if property.is_inferred() {
            return self.inferred().is_none().then(|| Ask::Inferred {
                property: property.clone(),
            });
        }
        if self.years().is_none() {
            return Some(Ask::Years {
                property: property.clone(),
            });
        }
        let year = self.year_shown()?;
        (self.grain != TimeGrain::Year && self.days().is_none()).then(|| Ask::Days {
            property: property.clone(),
            year,
        })
    }

    /// Only the main chart's failed request can replace the main chart.
    pub fn failure(&self) -> Option<&str> {
        self.failure_of(&self.chart_request()?)
    }

    /// Ask for months after the main chart and only if there are years.
    pub fn next_ask(&self) -> Option<Ask> {
        if let Some(ask) = self.chart_request() {
            return self.failure_of(&ask).is_none().then_some(ask);
        }
        self.year_shown()?;
        self.months_ask()
    }

    /// Keeps the rows that answered `ask`.
    pub fn store(&mut self, ask: &Ask, rows: &[Vec<Value>]) {
        self.failed.remove(ask);
        match ask {
            Ask::Years { property } => {
                self.years
                    .insert(property.name(), Arc::new(year_counts(rows)));
            }
            Ask::Days { property, year } => {
                self.days
                    .insert((property.name(), *year), Arc::new(day_counts(*year, rows)));
            }
            Ask::Months { property } => {
                self.months
                    .insert(property.name(), Arc::new(month_counts(rows)));
            }
            Ask::Inferred { property } => self.store_inferred(property, rows),
        }
    }

    /// Keeps the counts of an inferred property and, from them, its years,
    /// the days of every year from the first to the last with data (only
    /// those with data when that is more than [`YEAR_LIMIT`] years), and its
    /// months, so the charts read them as they read real dates. Integer
    /// years have no days and no months.
    fn store_inferred(&mut self, property: &TimeProperty, rows: &[Vec<Value>]) {
        let name = property.name();
        let counts = inferred_counts(rows, &property.kind);
        self.years
            .insert(name.clone(), Arc::new(counts.years.clone()));
        if !property.is_year() {
            for (year, _) in year_bars(&counts.years) {
                self.days.insert(
                    (name.clone(), year),
                    Arc::new(day_counts_from(&counts, year)),
                );
            }
            self.months
                .insert(name.clone(), Arc::new(inferred_months(&counts)));
        }
        self.inferred.insert(name, Arc::new(counts));
    }

    /// A failure replaces a previous answer for that same request only.
    pub fn fail(&mut self, ask: Ask, why: impl Into<String>) {
        match &ask {
            Ask::Years { property } => {
                self.years.remove(&property.name());
            }
            Ask::Days { property, year } => {
                self.days.remove(&(property.name(), *year));
            }
            Ask::Months { property } => {
                self.months.remove(&property.name());
            }
            Ask::Inferred { property } => {
                let name = property.name();
                self.inferred.remove(&name);
                self.years.remove(&name);
                self.days.retain(|(key, _), _| key != &name);
                self.months.remove(&name);
            }
        }
        self.failed.insert(ask, why.into());
    }

    /// The first and last year with data.
    fn year_span(&self) -> Option<(i32, i32)> {
        let years = self.years()?;
        Some((years.first()?.0, years.last()?.0))
    }

    /// The year before the one shown, while it is not before the first with
    /// data. Years in between without data are shown, empty.
    pub fn previous_year(&self) -> Option<i32> {
        let (first, _) = self.year_span()?;
        let year = self.year_shown()?;
        (year > first).then(|| year - 1)
    }

    /// The year after the one shown, while it is not after the last with
    /// data.
    pub fn next_year(&self) -> Option<i32> {
        let (_, last) = self.year_span()?;
        let year = self.year_shown()?;
        (year < last).then(|| year + 1)
    }
}

/// At most this many month buckets are asked for: as many years as the year
/// list holds.
pub const MONTH_LIMIT: usize = YEAR_LIMIT * 12;

/// The statement that counts `filter`'s nodes per month of `property` over
/// the whole range, at most [`MONTH_LIMIT`] months, oldest first. The
/// filter's date range is left out, as in [`years_statement`].
pub fn months_statement(filter: &Filter, property: &str) -> Result<CompiledFilter, FilterError> {
    grain_statement(filter, property, Grain::Month, MONTH_LIMIT, None, None)
}

/// How many nodes fall in one month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MonthCount {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    pub count: u64,
}

impl MonthCount {
    /// Months since January of year 0: consecutive months differ by one.
    fn index(&self) -> i64 {
        i64::from(self.year) * 12 + i64::from(self.month) - 1
    }

    fn at(index: i64, count: u64) -> Option<Self> {
        Some(Self {
            year: i32::try_from(index.div_euclid(12)).ok()?,
            month: (index.rem_euclid(12) + 1) as u8,
            count,
        })
    }

    /// The month's first day.
    pub fn first_day(&self) -> Date {
        date(i64::from(self.year), self.month, 1)
    }

    /// The month's last day.
    pub fn last_day(&self) -> Date {
        let next = match Self::at(self.index() + 1, 0) {
            Some(next) => next.first_day(),
            None => return date(i64::from(self.year), self.month, 28),
        };
        add_days(next, -1)
    }

    /// The month in words: `Mar 2024`.
    pub fn words(&self) -> String {
        format!("{} {}", month_name(self.month), self.year)
    }
}

/// The months with data and their counts, oldest first, from the rows of
/// [`months_statement`]: a date (the month's first day) and a count each.
/// Rows that are not a date and a count are dropped; two rows of one month
/// are added up.
pub fn month_counts(rows: &[Vec<Value>]) -> Vec<MonthCount> {
    let mut by_month: BTreeMap<(i32, u8), u64> = BTreeMap::new();
    for (day, count) in rows.iter().filter_map(|row| bucket(row)) {
        let Ok(year) = i32::try_from(day.year) else {
            continue;
        };
        if !(1..=12).contains(&day.month) {
            continue;
        }
        *by_month.entry((year, day.month)).or_default() += count;
    }
    by_month
        .into_iter()
        .map(|((year, month), count)| MonthCount { year, month, count })
        .collect()
}

/// Every month from the first to the last with data, with 0 for the months
/// in between that have none, for the all-months chart. When the span is
/// more than [`MONTH_LIMIT`] months, only the months with data.
pub fn all_months(counts: &[MonthCount]) -> Vec<MonthCount> {
    let mut sorted = counts.to_vec();
    sorted.sort();
    let (Some(first), Some(last)) = (sorted.first(), sorted.last()) else {
        return Vec::new();
    };
    let span = last.index() - first.index() + 1;
    if span > MONTH_LIMIT as i64 {
        return sorted;
    }
    let by_index: HashMap<i64, u64> = sorted.iter().map(|m| (m.index(), m.count)).collect();
    (first.index()..=last.index())
        .filter_map(|i| MonthCount::at(i, by_index.get(&i).copied().unwrap_or(0)))
        .collect()
}

/// The count of each weekday over the year in view, from its day counts, in
/// the order of a week that starts on `first` ([`weekday_order`]). The counts
/// come from the days already read, so they agree with the heatmap and need
/// no statement of their own (provisional).
pub fn weekday_counts(days: &DayCounts, first: Weekday) -> [(Weekday, u64); 7] {
    let mut by_day = [0u64; 7];
    for (day, count) in &days.by_day {
        if let Some(d) = to_naive(*day) {
            by_day[usize::from(Weekday::of(d).from_monday())] += count;
        }
    }
    weekday_order(first).map(|w| (w, by_day[usize::from(w.from_monday())]))
}

/// A month is thin when it holds less than one `GAP_SHARE`th of the typical
/// month, and a thin run is a gap only when its neighbours hold at least
/// `GAP_SHARE` times its busiest month (provisional, see [`gaps`]).
pub const GAP_SHARE: u64 = 4;

/// How many months on each side of a thin run are its neighbours.
pub const GAP_CONTEXT: usize = 3;

/// A period that is thin compared with its neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    /// The first month, as year and month.
    pub first: (i32, u8),
    /// The last month, as year and month.
    pub last: (i32, u8),
    /// The highest count of a month in the run.
    pub most: u64,
    /// Every node in the run.
    pub total: u64,
    /// The median count of the months right before the run.
    pub before: u64,
    /// The median count of the months right after the run.
    pub after: u64,
}

impl Gap {
    /// How many months the run spans.
    pub fn months(&self) -> i64 {
        let index = |(y, m): (i32, u8)| i64::from(y) * 12 + i64::from(m);
        index(self.last) - index(self.first) + 1
    }

    /// The gap's first month, as a count of 0, for the Show button.
    pub fn first_month(&self) -> MonthCount {
        MonthCount {
            year: self.first.0,
            month: self.first.1,
            count: 0,
        }
    }
}

/// The median of `values`: the middle one, or the mean of the two middle
/// ones, rounded down. 0 for none.
fn median(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    let n = values.len();
    match n {
        0 => 0,
        _ if n % 2 == 1 => values[n / 2],
        _ => ((u128::from(values[n / 2 - 1]) + u128::from(values[n / 2])) / 2) as u64,
    }
}

/// The periods that are thin compared with their neighbours, longest first,
/// then earliest. The rule (provisional, issue #45), over [`all_months`]:
///
/// 1. The typical month is the median of the months with at least one node.
/// 2. A month is thin when `count × GAP_SHARE < typical`.
/// 3. A run of consecutive thin months, as long as it goes, is a candidate
///    when it touches neither the first nor the last month of the range: an
///    end may be data that has not started or has stopped.
/// 4. It is a gap when the median of up to [`GAP_CONTEXT`] months that are
///    not thin right before it, and the same right after it, are each at
///    least 1 and at least `GAP_SHARE` times the run's busiest month.
pub fn gaps(months: &[MonthCount]) -> Vec<Gap> {
    let all = all_months(months);
    let mut nonzero: Vec<u64> = all.iter().map(|m| m.count).filter(|c| *c > 0).collect();
    if nonzero.is_empty() {
        return Vec::new();
    }
    let typical = median(&mut nonzero);
    let thin: Vec<bool> = all
        .iter()
        .map(|m| m.count.saturating_mul(GAP_SHARE) < typical)
        .collect();
    let consecutive = |a: usize, b: usize| all[b].index() - all[a].index() == 1;
    let mut found = Vec::new();
    let mut at = 0;
    while at < all.len() {
        if !thin[at] {
            at += 1;
            continue;
        }
        let start = at;
        while at + 1 < all.len() && thin[at + 1] && consecutive(at, at + 1) {
            at += 1;
        }
        let end = at;
        at += 1;
        if start == 0 || end + 1 == all.len() {
            continue;
        }
        let mut before: Vec<u64> = (0..start)
            .rev()
            .take_while(|&i| !thin[i])
            .take(GAP_CONTEXT)
            .map(|i| all[i].count)
            .collect();
        let mut after: Vec<u64> = (end + 1..all.len())
            .take_while(|&i| !thin[i])
            .take(GAP_CONTEXT)
            .map(|i| all[i].count)
            .collect();
        let run = &all[start..=end];
        let most = run.iter().map(|m| m.count).max().unwrap_or(0);
        let total = run.iter().map(|m| m.count).sum();
        let (before, after) = (median(&mut before), median(&mut after));
        let enough = |side: u64| side >= 1 && side >= most.saturating_mul(GAP_SHARE);
        if enough(before) && enough(after) {
            found.push(Gap {
                first: (all[start].year, all[start].month),
                last: (all[end].year, all[end].month),
                most,
                total,
                before,
                after,
            });
        }
    }
    found.sort_by(|a, b| b.months().cmp(&a.months()).then(a.first.cmp(&b.first)));
    found
}

/// A gap's months in words: `Mar 2023`, `Jul to Oct 2024` or
/// `Nov 2024 to Feb 2025`.
fn gap_months_words(g: &Gap) -> String {
    let (first, last) = (g.first, g.last);
    if first == last {
        format!("in {} {}", month_name(first.1), first.0)
    } else if first.0 == last.0 {
        format!(
            "from {} to {} {}",
            month_name(first.1),
            month_name(last.1),
            last.0
        )
    } else {
        format!(
            "from {} {} to {} {}",
            month_name(first.1),
            first.0,
            month_name(last.1),
            last.0
        )
    }
}

/// What the callout says about a gap: `No nodes from Jul to Oct 2024,
/// against 1 a month before and after`, or `Only 3 nodes in Mar 2023,
/// against 40 a month before and 38 after`.
pub fn gap_words(g: &Gap) -> String {
    let what = if g.total == 0 {
        "No nodes".to_owned()
    } else {
        format!("Only {}", count_words(g.total))
    };
    let n = |c: u64| group_thousands(usize::try_from(c).unwrap_or(usize::MAX));
    let context = if g.before == g.after {
        format!("{} a month before and after", n(g.before))
    } else {
        format!("{} a month before and {} after", n(g.before), n(g.after))
    };
    format!("{what} {}, against {context}", gap_months_words(g))
}

/// At most this many distinct values of an inferred property are read: the
/// commonest first. A display limit, said in words when it applies
/// ([`INFERRED_CUT`]); the statement timeout bounds the work (ADR-0048).
pub const INFERRED_LIMIT: usize = 10_000;

/// What the lens says when [`INFERRED_LIMIT`] values came back.
pub const INFERRED_CUT: &str = "Read from the 10,000 commonest values; rarer values are not shown.";

/// The note beside an inferred property.
pub const INFERRED_NOTE: &str = "Inferred: these dates are read from the stored values for viewing. \
     They cannot be filtered in the engine until they are converted to dates, which edit mode \
     will offer (M4).";

/// What a click or a drag on the days of an inferred property says.
pub const INFERRED_NO_SELECTION: &str =
    "Inferred dates cannot be selected: the engine cannot filter them as dates.";

/// Why the right panel offers no date picker for an inferred property.
pub const INFERRED_NO_PICKER: &str = "The date picker sets a filter the engine runs, and inferred \
     dates cannot be filtered there.";

/// Why Day, Week and Month are off for integer years.
pub const YEAR_ONLY: &str = "A year has no day: only the Year grain is shown.";

/// The most samples [`Unparsed`] keeps.
pub const UNPARSED_SAMPLES: usize = 5;

/// The day `text` holds, read as the profiler reads a text date
/// ([`crate::catalog::reads_as_date`]): `YYYY-MM-DD`, or an ISO date-time with
/// `T` or a space, optional seconds, fraction, `Z`, offset and `[Zone]`. The
/// day is the date part, its day on its own clock. `None` for anything else,
/// and for a date that does not exist (provisional, issue #336).
pub fn parse_text_date(text: &str) -> Option<Date> {
    if !reads_as_date(text) {
        return None;
    }
    // `reads_as_date` checked that the first ten bytes are `DDDD-DD-DD`.
    Some(Date {
        year: text.get(0..4)?.parse().ok()?,
        month: text.get(5..7)?.parse().ok()?,
        day: text.get(8..10)?.parse().ok()?,
    })
}

/// The year an integer holds: one from 1000 to 2100, the profiler's rule for
/// a year ([`YEAR_RANGE`]). `None` for anything else.
pub fn parse_year(value: &Value) -> Option<i32> {
    match value {
        Value::Integer(n) if YEAR_RANGE.contains(n) => i32::try_from(*n).ok(),
        _ => None,
    }
}

/// The statement that counts `filter`'s nodes per value of the inferred
/// `property`: [`Output::CountsByProperty`], grouped in the engine, the
/// commonest first, at most [`INFERRED_LIMIT`] values, every value a
/// parameter. The filter's date range is left out, as for real dates.
pub fn inferred_statement(filter: &Filter, property: &str) -> Result<CompiledFilter, FilterError> {
    let mut filter = filter.clone();
    filter.dates = None;
    compile(
        &filter,
        &Output::CountsByProperty {
            property: property.to_owned(),
            limit: INFERRED_LIMIT,
        },
    )
}

/// The statement the lens runs for `property` with `grain` and the year
/// shown, over the lens's filter ([`lens_filter`]): for an inferred property
/// [`inferred_statement`]; else the count per year with the Year grain or
/// while no year is known, and the count per day of the year shown otherwise.
pub fn lens_statement(
    filter: &Filter,
    property: &TimeProperty,
    grain: TimeGrain,
    year: Option<i32>,
) -> Result<CompiledFilter, FilterError> {
    Ask::for_lens(property, grain, year).on_read(filter, None)
}

/// The values of an inferred property that were not read as a date or a
/// year.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Unparsed {
    /// How many nodes hold one.
    pub count: u64,
    /// How many distinct values.
    pub values: u64,
    /// At most [`UNPARSED_SAMPLES`] distinct values, the commonest first.
    pub samples: Vec<String>,
}

/// What the lens read from an inferred property's values.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InferredCounts {
    /// The nodes per day; empty for integer years.
    pub days: BTreeMap<Date, u64>,
    /// The nodes per year, oldest first.
    pub years: Vec<(i32, u64)>,
    pub unparsed: Unparsed,
    /// [`INFERRED_LIMIT`] values came back, so rarer ones may be missing.
    pub cut: bool,
}

impl InferredCounts {
    /// Every node whose value was read.
    pub fn total(&self) -> u64 {
        self.years.iter().map(|(_, c)| c).sum()
    }
}

/// Reads the rows of [`inferred_statement`], a value and a count each, as
/// `kind` says: text dates by [`parse_text_date`], years by [`parse_year`].
/// A null value (nodes without the property) is skipped; any other value
/// that does not read is counted in [`Unparsed`].
pub fn inferred_counts(rows: &[Vec<Value>], kind: &PropertyKind) -> InferredCounts {
    let mut days: BTreeMap<Date, u64> = BTreeMap::new();
    let mut years: BTreeMap<i32, u64> = BTreeMap::new();
    let mut unparsed = Unparsed::default();
    let mut samples: Vec<(String, u64)> = Vec::new();
    for row in rows {
        let (Some(value), Some(Value::Integer(count))) = (row.first(), row.get(1)) else {
            continue;
        };
        let Ok(count) = u64::try_from(*count) else {
            continue;
        };
        if *value == Value::Null {
            continue;
        }
        let read = match kind {
            PropertyKind::YearInteger => parse_year(value).map(|y| (None, y)),
            _ => match value {
                Value::String(text) => parse_text_date(text)
                    .and_then(|d| i32::try_from(d.year).ok().map(|y| (Some(d), y))),
                _ => None,
            },
        };
        match read {
            Some((day, year)) => {
                if let Some(day) = day {
                    *days.entry(day).or_default() += count;
                }
                *years.entry(year).or_default() += count;
            }
            None => {
                unparsed.count += count;
                unparsed.values += 1;
                let text = match value {
                    Value::String(text) => text.clone(),
                    other => param_row("", other).text,
                };
                samples.push((text, count));
            }
        }
    }
    // Stable: values of equal count keep the engine's order.
    samples.sort_by_key(|a| std::cmp::Reverse(a.1));
    unparsed.samples = samples
        .into_iter()
        .take(UNPARSED_SAMPLES)
        .map(|(text, _)| text)
        .collect();
    InferredCounts {
        days,
        years: years.into_iter().collect(),
        unparsed,
        cut: rows.len() >= INFERRED_LIMIT,
    }
}

/// The day counts of `year` from an inferred property's counts, for the
/// heatmap, the bars and the weekdays.
pub fn day_counts_from(inferred: &InferredCounts, year: i32) -> DayCounts {
    DayCounts {
        year,
        by_day: inferred
            .days
            .iter()
            .filter(|(day, _)| day.year == i64::from(year))
            .map(|(day, count)| (*day, *count))
            .collect(),
    }
}

/// The months with data of an inferred property, oldest first, for the
/// all-months chart and the gaps.
pub fn inferred_months(inferred: &InferredCounts) -> Vec<MonthCount> {
    let mut by_month: BTreeMap<(i32, u8), u64> = BTreeMap::new();
    for (day, count) in &inferred.days {
        if let Ok(year) = i32::try_from(day.year) {
            *by_month.entry((year, day.month)).or_default() += count;
        }
    }
    by_month
        .into_iter()
        .map(|((year, month), count)| MonthCount { year, month, count })
        .collect()
}

/// One value as the callout lists it: in quotes, the empty string as
/// `(empty text)`.
fn sample_words(text: &str) -> String {
    if text.is_empty() {
        "(empty text)".to_owned()
    } else {
        format!("‘{text}’")
    }
}

/// The values not read, in words: `6 nodes hold a value that was not read:
/// (empty text), ‘2023-02-29’, … and 1 more value`, or `Every value was
/// read.`
pub fn unparsed_words(u: &Unparsed) -> String {
    if u.count == 0 {
        return "Every value was read.".to_owned();
    }
    let n = |c: u64| group_thousands(usize::try_from(c).unwrap_or(usize::MAX));
    let who = if u.count == 1 {
        "1 node holds a value".to_owned()
    } else if u.values == 1 {
        format!("{} nodes hold a value", n(u.count))
    } else {
        format!("{} nodes hold {} values", n(u.count), n(u.values))
    };
    let samples: Vec<String> = u.samples.iter().map(|s| sample_words(s)).collect();
    let more = u.values.saturating_sub(u.samples.len() as u64);
    let more = match more {
        0 => String::new(),
        1 => " and 1 more value".to_owned(),
        m => format!(" and {} more values", n(m)),
    };
    let verb = if u.values == 1 { "was" } else { "were" };
    format!("{who} that {verb} not read: {}{more}", samples.join(", "))
}

/// Whether the lens offers `grain` for a property of `kind`: integer years
/// only the Year grain, everything else every grain.
pub fn grain_offered(kind: &PropertyKind, grain: TimeGrain) -> bool {
    *kind != PropertyKind::YearInteger || grain == TimeGrain::Year
}

/// A relationship property over time: a relationship type with a real date
/// and a number.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SparkSeries {
    pub relationship_type: String,
    pub date_property: String,
    pub value_property: String,
}

/// At most this many relationships are read for the sparkline. A display
/// limit: the words say how many are drawn.
pub const SPARK_LIMIT: usize = 500;

/// Every real date or date-time paired with every numeric property of
/// the same relationship type (#457). Catalog order keeps the first date
/// and the first number of the first eligible type as the default.
pub fn spark_series(profile: &TypeProfile, catalog: &Catalog) -> Vec<SparkSeries> {
    let mut series = Vec::new();
    for rel in &catalog.relationship_types {
        let owner = Owner::RelationshipType(rel.name.clone());
        let numeric: Vec<_> = rel
            .properties
            .iter()
            .filter(|value| {
                let types = base_types(&value.types);
                !types.is_empty() && types.iter().all(|t| matches!(*t, "INTEGER" | "FLOAT"))
            })
            .collect();
        for date in profile.dates().filter(|p| p.owner == owner) {
            for value in &numeric {
                if value.name != date.property {
                    series.push(SparkSeries {
                        relationship_type: rel.name.clone(),
                        date_property: date.property.clone(),
                        value_property: value.name.clone(),
                    });
                }
            }
        }
    }
    series
}

/// The sparkline's statement: the node's relationships of the series' type,
/// either way, that have both properties, oldest first, at most `$limit`.
/// Every value is a parameter; a type cannot be one in a pattern, so it is
/// compared with `type(r)`.
pub const SPARK_STATEMENT: &str = "MATCH (n)-[r]-() WHERE id(n) = $id AND type(r) = $type \
     WITH DISTINCT r \
     WHERE r[$date] IS NOT NULL AND r[$value] IS NOT NULL \
     RETURN r[$date] AS at, r[$value] AS value ORDER BY at LIMIT $limit";

/// [`SPARK_STATEMENT`] and its parameters for node `node_id`.
pub fn spark_statement(node_id: i64, series: &SparkSeries) -> (String, Params) {
    let mut params = Params::new();
    params.insert("id".into(), Value::Integer(node_id));
    params.insert(
        "type".into(),
        Value::String(series.relationship_type.clone()),
    );
    params.insert("date".into(), Value::String(series.date_property.clone()));
    params.insert("value".into(), Value::String(series.value_property.clone()));
    params.insert("limit".into(), Value::Integer(SPARK_LIMIT as i64));
    (SPARK_STATEMENT.to_owned(), params)
}

/// The points of the sparkline from the rows of [`spark_statement`]: the day
/// (a date-time's day on its own clock) and the number, oldest first. Rows
/// that are not a date and a number are dropped.
pub fn spark_points(rows: &[Vec<Value>]) -> Vec<(Date, f64)> {
    let mut points: Vec<(Date, f64)> = rows
        .iter()
        .filter_map(|row| {
            let day = value_day(row.first()?)?;
            let value = match row.get(1)? {
                Value::Integer(n) => *n as f64,
                Value::Float(f) if f.is_finite() => *f,
                _ => return None,
            };
            Some((day, value))
        })
        .collect();
    points.sort_by_key(|a| a.0);
    points
}

/// Where each point goes in a box from 0 to 1 each way: across by its day,
/// up by its value. All on one day sit in the middle across; all of one
/// value in the middle up.
pub fn spark_positions(points: &[(Date, f64)]) -> Vec<(f64, f64)> {
    let days: Vec<Option<i64>> = points
        .iter()
        .map(|(d, _)| to_naive(*d).map(|n| i64::from(n.num_days_from_ce())))
        .collect();
    let known: Vec<i64> = days.iter().flatten().copied().collect();
    let (first, last) = (
        known.iter().min().copied().unwrap_or(0),
        known.iter().max().copied().unwrap_or(0),
    );
    let (lo, hi) = points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (_, v)| {
            (lo.min(*v), hi.max(*v))
        });
    points
        .iter()
        .zip(days)
        .map(|((_, v), day)| {
            let x = match day {
                Some(day) if last > first => (day - first) as f64 / (last - first) as f64,
                _ => 0.5,
            };
            let y = if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
            (x, y)
        })
        .collect()
}

/// A day without its weekday: `2 Jan 1990`.
fn short_day(day: Date) -> String {
    format!("{} {} {}", day.day, month_name(day.month), day.year)
}

/// A number as the sparkline's words show it: with one decimal when any of
/// the series' values has a fraction.
fn spark_number(value: f64, decimals: bool) -> String {
    if decimals {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    }
}

/// What the sparkline says under it: `14 ROAD relationships · 2 Jan 1990 to
/// 13 Mar 2014 · km 5.0 to 402.3`. With [`SPARK_LIMIT`] points it says only
/// that many are drawn.
pub fn spark_words(points: &[(Date, f64)], series: &SparkSeries) -> String {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return spark_none_words(series);
    };
    let n = points.len();
    let count = if n == 1 {
        format!("1 {} relationship", series.relationship_type)
    } else if n >= SPARK_LIMIT {
        format!(
            "The first {} {} relationships",
            group_thousands(n),
            series.relationship_type
        )
    } else {
        format!(
            "{} {} relationships",
            group_thousands(n),
            series.relationship_type
        )
    };
    let span = if first.0 == last.0 {
        short_day(first.0)
    } else {
        format!("{} to {}", short_day(first.0), short_day(last.0))
    };
    let decimals = points.iter().any(|(_, v)| v.fract() != 0.0);
    let (lo, hi) = points
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (_, v)| {
            (lo.min(*v), hi.max(*v))
        });
    let values = if lo == hi {
        format!("{} {}", series.value_property, spark_number(lo, decimals))
    } else {
        format!(
            "{} {} to {}",
            series.value_property,
            spark_number(lo, decimals),
            spark_number(hi, decimals)
        )
    };
    format!("{count} · {span} · {values}")
}

/// What the sparkline says when the node has none of the series'
/// relationships: `This node has no ROAD with opened and km`.
pub fn spark_none_words(series: &SparkSeries) -> String {
    format!(
        "This node has no {} with {} and {}",
        series.relationship_type, series.date_property, series.value_property
    )
}

/// The sparkline's caption: `ROAD km over opened`.
pub fn spark_caption(series: &SparkSeries) -> String {
    format!(
        "{} {} over {}",
        series.relationship_type, series.value_property, series.date_property
    )
}

#[cfg(test)]
#[path = "time_tests.rs"]
mod tests;
