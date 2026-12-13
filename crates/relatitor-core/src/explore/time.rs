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
//! the year list per property and the day counts per property and year. The
//! cache is for one [`Basis`]: the session's snapshot time and the filter the
//! counts were made over. A new snapshot or another filter clears it, so the
//! lens runs again; that is the lenses' one re-run rule.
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

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

use chrono::{Datelike, NaiveDate};

use super::filter::{CompiledFilter, DateRange, Filter, FilterError, Grain, Output, compile};
use super::profile::{PropertyKind, TypeProfile};
use crate::catalog::Owner;
use crate::result::{Date, DateTime, LocalDateTime, LocalTime, Value, group_thousands};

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

/// A date or date-time property of a label: what drives the lens.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeProperty {
    pub label: String,
    pub property: String,
    pub kind: PropertyKind,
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
            _ => "",
        }
    }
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
    let mut filter = filter.clone();
    filter.dates = None;
    compile(
        &filter,
        &Output::CountsByGrain {
            property: property.to_owned(),
            grain: Grain::Year,
            limit: YEAR_LIMIT,
        },
    )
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
    let mut filter = filter.clone();
    filter.dates = Some(year_range(property, kind, year));
    compile(
        &filter,
        &Output::CountsByGrain {
            property: property.to_owned(),
            grain: Grain::Day,
            limit: DAY_LIMIT,
        },
    )
}

/// The range a year's day query asks for. A `DATE` takes 1 January of `year`
/// to 1 January of the next; a local date-time the same at midnight. A zoned
/// date-time takes 31 December of the year before to 2 January of the next,
/// at midnight UTC, so that a value whose own day is in the year is inside
/// whatever its offset.
pub fn year_range(property: &str, kind: &PropertyKind, year: i32) -> DateRange {
    let year = i64::from(year);
    let (from, to) = match kind {
        PropertyKind::DateTime { zoned: true } => (
            utc_midnight(date(year - 1, 12, 31)),
            utc_midnight(date(year + 1, 1, 2)),
        ),
        PropertyKind::DateTime { zoned: false } => (
            local_midnight(date(year, 1, 1)),
            local_midnight(date(year + 1, 1, 1)),
        ),
        _ => (
            Value::Date(date(year, 1, 1)),
            Value::Date(date(year + 1, 1, 1)),
        ),
    };
    DateRange {
        property: property.to_owned(),
        from,
        to,
    }
}

/// What a click or a drag sets on the shared filter: the days `from` to
/// `to_inclusive`, in either order, as a half-open range of the property's
/// own kind. A `DATE` takes the dates; a local date-time midnight of each; a
/// zoned date-time midnight UTC of each (provisional, see the pull request).
pub fn day_range(property: &str, from: Date, to_inclusive: Date, kind: &PropertyKind) -> DateRange {
    let (first, last) = if from <= to_inclusive {
        (from, to_inclusive)
    } else {
        (to_inclusive, from)
    };
    let after = add_days(last, 1);
    let (from, to) = match kind {
        PropertyKind::DateTime { zoned: true } => (utc_midnight(first), utc_midnight(after)),
        PropertyKind::DateTime { zoned: false } => (local_midnight(first), local_midnight(after)),
        _ => (Value::Date(first), Value::Date(after)),
    };
    DateRange {
        property: property.to_owned(),
        from,
        to,
    }
}

/// The days a shared date range covers, first and last, when it is on
/// `property`: what the lens draws as selected.
pub fn selected_days(range: &DateRange, property: &str) -> Option<(Date, Date)> {
    if range.property != property {
        return None;
    }
    let first = value_day(&range.from)?;
    let (end, midnight) = match &range.to {
        Value::Date(d) => (*d, true),
        Value::LocalDateTime(t) => (t.date, t.time == MIDNIGHT),
        Value::DateTime(t) => (t.date, t.time == MIDNIGHT),
        _ => return None,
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

fn local_midnight(date: Date) -> Value {
    Value::LocalDateTime(LocalDateTime {
        date,
        time: MIDNIGHT,
    })
}

fn utc_midnight(date: Date) -> Value {
    Value::DateTime(DateTime {
        date,
        time: MIDNIGHT,
        offset_seconds: 0,
        zone: None,
    })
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
}

/// A count the lens needs and has not got.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The years with data, for the stepper and the Year bars.
    Years { property: TimeProperty },
    /// The days of one year.
    Days { property: TimeProperty, year: i32 },
    /// The months with data over the whole range, for the all-months chart
    /// and the gaps.
    Months { property: TimeProperty },
}

impl Ask {
    /// The statement that answers it, over `filter`.
    pub fn statement(&self, filter: &Filter) -> Result<CompiledFilter, FilterError> {
        match self {
            Self::Years { property } => years_statement(filter, &property.property),
            Self::Days { property, year } => {
                year_statement(filter, &property.property, &property.kind, *year)
            }
            Self::Months { property } => months_statement(filter, &property.property),
        }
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
    /// The months with data per property, oldest first.
    months: HashMap<String, Arc<Vec<MonthCount>>>,
    /// A count that failed, and why, so it is not asked for again until the
    /// basis changes.
    failed: Option<(Ask, String)>,
}

impl TimeLensState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows `property`, from its latest year with data.
    pub fn set_property(&mut self, property: TimeProperty) {
        if self.property.as_ref() != Some(&property) {
            self.property = Some(property);
            self.year = None;
        }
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
        self.failed = None;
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
    /// [`all_months`] fills the empty ones between.
    pub fn months(&self) -> Option<&Arc<Vec<MonthCount>>> {
        self.months.get(&self.property.as_ref()?.name())
    }

    /// Why the last count failed, while the basis is unchanged.
    pub fn failure(&self) -> Option<&str> {
        self.failed.as_ref().map(|(_, why)| why.as_str())
    }

    /// The next count to read for what is shown, if any: the years first,
    /// then the days of the year shown, unless the grain is Year, then the
    /// months of the whole range. Nothing more once the years are read and
    /// there are none. A count that failed is not asked for again.
    pub fn next_ask(&self) -> Option<Ask> {
        let property = self.property.clone()?;
        let ask = if self.years().is_none() {
            Ask::Years { property }
        } else {
            let year = self.year_shown()?;
            if self.grain != TimeGrain::Year && self.days().is_none() {
                Ask::Days { property, year }
            } else if self.months().is_none() {
                Ask::Months { property }
            } else {
                return None;
            }
        };
        match &self.failed {
            Some((failed, _)) if *failed == ask => None,
            _ => Some(ask),
        }
    }

    /// Keeps the rows that answered `ask`.
    pub fn store(&mut self, ask: &Ask, rows: &[Vec<Value>]) {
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
        }
    }

    /// Records that `ask` failed.
    pub fn fail(&mut self, ask: Ask, why: impl Into<String>) {
        self.failed = Some((ask, why.into()));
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
    let mut filter = filter.clone();
    filter.dates = None;
    compile(
        &filter,
        &Output::CountsByGrain {
            property: property.to_owned(),
            grain: Grain::Month,
            limit: MONTH_LIMIT,
        },
    )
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

#[cfg(test)]
#[path = "time_tests.rs"]
mod tests;
