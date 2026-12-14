//! The date picker (issue #44, ADR-0026): one month grid, shaded by how many
//! nodes fall on each day, used wherever a date filter is set.
//!
//! - [`month_grid`] lays out a month as six weeks of seven days, starting on
//!   the system's week start, with the days of the months either side. Each
//!   day takes its band of the amounts scale from the same day counts and the
//!   same rule as the Time lens's heatmap ([`super::time::band`]), so the
//!   picker and the heatmap shade a day alike.
//! - [`PickerState`] is what the keyboard and the pointer change: the mode
//!   (Day, Week, Month or Range), the month shown, the cursor, a range's
//!   anchor and the days chosen. The days chosen are half-open: from
//!   inclusive, to exclusive.
//! - [`date_range`] turns the days chosen into the shared filter's date range
//!   through [`super::time::day_range`], so a zoned property follows the Time
//!   lens's rule (each value's own day, issue #411).
//! - [`summary_statement`] counts the nodes in the range by one property, for
//!   the top items under the grid. The count under the grid is the sum of the
//!   day counts over the range ([`range_count`]), so it matches the shading;
//!   no statement is run for it.
//!
//! The day counts are read by the Time lens's own statements
//! ([`super::time::Ask`]); this module only reads them.

use chrono::{Datelike, NaiveDate};

use super::filter::{CompiledFilter, DateRange, Filter, FilterError, Output, compile_read};
use super::profile::{PropertyKind, TypeProfile};
use super::time::Basis;
use super::time::{DayCounts, Weekday, add_days, band, day_range, day_words, selected_days};
use crate::catalog::Owner;
use crate::result::{CAPTION_KEYS, Date, Value};

/// How many values the summary under the grid lists, most first.
pub const SUMMARY_TOP: usize = 5;

/// Weeks in a month grid: always six, so the grid does not change height
/// from one month to the next.
pub const GRID_WEEKS: u8 = 6;

/// What a select chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PickMode {
    /// One day.
    #[default]
    Day,
    /// The week holding the day, from the system's week start.
    Week,
    /// The month holding the day.
    Month,
    /// The days from an anchor to the cursor.
    Range,
}

impl PickMode {
    pub const ALL: [PickMode; 4] = [Self::Day, Self::Week, Self::Month, Self::Range];

    /// The mode's name on its segment.
    pub fn title(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Range => "Range",
        }
    }

    /// The mode in lower case, as start words write it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Range => "range",
        }
    }

    /// The mode named `word`, in any case.
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|m| m.word().eq_ignore_ascii_case(word.trim()))
    }

    /// Its position in [`PickMode::ALL`].
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|m| *m == self)
            .expect("every mode is in ALL")
    }
}

/// One day of a month grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridCell {
    pub date: Date,
    /// Whether the day is in the month shown, not the one before or after.
    pub in_month: bool,
    /// The week of the grid, 0 to 5.
    pub row: u8,
    /// The day of the week, 0 for the week's first day.
    pub column: u8,
    pub count: u64,
    /// The band of the amounts scale, 0 (`h1`) to 3 (`h4`); `None` for a day
    /// with no nodes.
    pub band: Option<u8>,
}

/// A month laid out as six weeks of seven days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthGrid {
    pub year: i32,
    pub month: u8,
    /// 42 days, week by week, in date order.
    pub cells: Vec<GridCell>,
}

/// The grid of `month` of `year`, from the week holding the 1st, in weeks
/// starting on `first`, always six weeks. Each day's count is read from
/// `counts` (a day outside the year those counts are for has none), and its
/// band is [`band`]`(count, max)`, where `max` is the busiest day of the year
/// read, as the heatmap's scale is ([`busiest_count`]).
pub fn month_grid(
    year: i32,
    month: u8,
    first: Weekday,
    counts: Option<&DayCounts>,
    max: u64,
) -> MonthGrid {
    let Some(start) = NaiveDate::from_ymd_opt(year, u32::from(month), 1) else {
        return MonthGrid {
            year,
            month,
            cells: Vec::new(),
        };
    };
    let lead = column_of(start, first);
    let start = to_date(start);
    let cells = (0..u32::from(GRID_WEEKS) * 7)
        .map(|i| {
            let date = add_days(start, i64::from(i) - i64::from(lead));
            let count = counts.map_or(0, |c| c.on(date));
            GridCell {
                date,
                in_month: date.year == i64::from(year) && date.month == month,
                row: (i / 7) as u8,
                column: (i % 7) as u8,
                count,
                band: band(count, max),
            }
        })
        .collect();
    MonthGrid { year, month, cells }
}

/// The count of the busiest day in `counts`: the top of the amounts scale.
pub fn busiest_count(counts: &DayCounts) -> u64 {
    counts.by_day.values().copied().max().unwrap_or(0)
}

/// The column of `day` in a week that starts on `first`: 0 to 6.
fn column_of(day: NaiveDate, first: Weekday) -> u8 {
    let from_monday = day.weekday().num_days_from_monday() as u8;
    (from_monday + 7 - first.from_monday()) % 7
}

/// The first day of the week holding `day`, in weeks starting on `first`.
pub fn week_start(day: Date, first: Weekday) -> Date {
    match to_naive(day) {
        Some(d) => add_days(day, -i64::from(column_of(d, first))),
        None => day,
    }
}

/// The 1st of the month holding `day`.
fn month_start(day: Date) -> Date {
    Date { day: 1, ..day }
}

/// The 1st of the month `n` months after (or before) the month of `day`.
fn months_after(day: Date, n: i32) -> Date {
    let index = day.year * 12 + i64::from(day.month) - 1 + i64::from(n);
    Date {
        year: index.div_euclid(12),
        month: (index.rem_euclid(12) + 1) as u8,
        day: 1,
    }
}

/// How many days `year` and `month` have.
fn days_in_month(year: i64, month: u8) -> u8 {
    let next = months_after(
        Date {
            year,
            month,
            day: 1,
        },
        1,
    );
    add_days(next, -1).day
}

/// The year and month of `day`, as a grid is shown.
fn shown_of(day: Date) -> (i32, u8) {
    (i32::try_from(day.year).unwrap_or(i32::MAX), day.month)
}

/// The days from `a` to `b`, in either order, both included, as a half-open
/// range.
pub fn span(a: Date, b: Date) -> (Date, Date) {
    let (first, last) = if a <= b { (a, b) } else { (b, a) };
    (first, add_days(last, 1))
}

/// The picker's state: what its keys and clicks change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerState {
    pub mode: PickMode,
    /// The year and month shown.
    pub shown: (i32, u8),
    /// The day the keyboard is on.
    pub cursor: Date,
    /// Where a range started, while one is being chosen.
    pub anchor: Option<Date>,
    /// The days chosen, half-open: from inclusive, to exclusive.
    pub chosen: Option<(Date, Date)>,
    /// The week start the system says (ADR-0026).
    pub first: Weekday,
}

impl PickerState {
    /// A picker on `cursor`'s month, in Day mode, with nothing chosen.
    pub fn new(cursor: Date, first: Weekday) -> Self {
        Self {
            mode: PickMode::Day,
            shown: shown_of(cursor),
            cursor,
            anchor: None,
            chosen: None,
            first,
        }
    }

    /// The days chosen, half-open.
    pub fn range(&self) -> Option<(Date, Date)> {
        self.chosen
    }

    /// Moves the cursor `days` days (the arrows: ±1, ±7). The month shown
    /// follows the cursor.
    pub fn move_by(&mut self, days: i64) {
        self.cursor = add_days(self.cursor, days);
        self.shown = shown_of(self.cursor);
    }

    /// Puts the cursor on `day` and shows its month.
    pub fn move_to(&mut self, day: Date) {
        self.cursor = day;
        self.shown = shown_of(day);
    }

    /// Shows the month `n` months after the one shown (the stepper, Page Up
    /// and Page Down). The cursor keeps its day of the month, or the last
    /// day when the month is shorter.
    pub fn step_month(&mut self, n: i32) {
        let (year, month) = self.shown;
        let start = months_after(
            Date {
                year: i64::from(year),
                month,
                day: 1,
            },
            n,
        );
        let day = self.cursor.day.min(days_in_month(start.year, start.month));
        self.cursor = Date { day, ..start };
        self.shown = shown_of(start);
    }

    /// Changes the mode. A range being chosen is dropped; the days chosen
    /// stay until the next select.
    pub fn set_mode(&mut self, mode: PickMode) {
        self.mode = mode;
        self.anchor = None;
    }

    /// Selects at the cursor (Enter or a click), and returns the days chosen
    /// when the select completes them. Day gives the cursor's day; Week the
    /// week holding it; Month its month. Range sets the anchor on the first
    /// select and closes the range from the anchor to the cursor on the
    /// second.
    pub fn select(&mut self) -> Option<(Date, Date)> {
        let c = self.cursor;
        let chosen = match self.mode {
            PickMode::Day => (c, add_days(c, 1)),
            PickMode::Week => {
                let start = week_start(c, self.first);
                (start, add_days(start, 7))
            }
            PickMode::Month => (month_start(c), months_after(c, 1)),
            PickMode::Range => match self.anchor.take() {
                Some(anchor) => span(anchor, c),
                None => {
                    self.anchor = Some(c);
                    return None;
                }
            },
        };
        self.chosen = Some(chosen);
        Some(chosen)
    }

    /// Puts the cursor on `day`, then selects there: a click.
    pub fn click(&mut self, day: Date) -> Option<(Date, Date)> {
        self.move_to(day);
        self.select()
    }

    /// Extends a range by moving the cursor `days` days (Shift and an
    /// arrow): switches to Range, anchors at the cursor when no range is
    /// being chosen, and shows the days from the anchor to the cursor as the
    /// range so far. The next select sets it.
    pub fn extend_by(&mut self, days: i64) {
        self.mode = PickMode::Range;
        let anchor = *self.anchor.get_or_insert(self.cursor);
        self.move_by(days);
        self.chosen = Some(span(anchor, self.cursor));
    }

    /// Shows `chosen` as the days chosen: the cursor on its first day, its
    /// month shown, and the mode that gives it (see [`mode_of`]).
    pub fn show(&mut self, chosen: (Date, Date)) {
        self.mode = mode_of(chosen, self.first);
        self.anchor = None;
        self.chosen = Some(chosen);
        self.move_to(chosen.0);
    }

    /// Shows the shared filter's date range when it is on `property`;
    /// returns whether it was.
    pub fn from_range(&mut self, range: &DateRange, property: &str) -> bool {
        match chosen_of(range, property) {
            Some(chosen) => {
                self.show(chosen);
                true
            }
            None => false,
        }
    }
}

/// The days a shared date range covers, half-open, when it is on `property`.
pub fn chosen_of(range: &DateRange, property: &str) -> Option<(Date, Date)> {
    selected_days(range, property).map(|(first, last)| (first, add_days(last, 1)))
}

/// The mode that chooses exactly `chosen`: Day for one day, Week for a week
/// from `first`, Month for a whole month, else Range.
pub fn mode_of(chosen: (Date, Date), first: Weekday) -> PickMode {
    let (from, to) = chosen;
    if to == add_days(from, 1) {
        PickMode::Day
    } else if from == week_start(from, first) && to == add_days(from, 7) {
        PickMode::Week
    } else if from.day == 1 && to == months_after(from, 1) {
        PickMode::Month
    } else {
        PickMode::Range
    }
}

/// The shared filter's half-open date range for the days chosen on
/// `property`, using the same [`day_range`] as the heatmap.
pub fn date_range(property: &str, kind: &PropertyKind, chosen: (Date, Date)) -> DateRange {
    let (from, to) = chosen;
    day_range(property, from, add_days(to, -1).max(from), kind)
}

const MONTH_TITLES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The month's full name and the year, as the stepper shows it:
/// `March 2024`.
pub fn month_title(year: i32, month: u8) -> String {
    let name = MONTH_TITLES
        .get(usize::from(month).wrapping_sub(1))
        .copied()
        .unwrap_or("");
    format!("{name} {year}")
}

/// A weekday's initials, as the grid's header shows them: `Mo`, `Tu`.
pub fn weekday_initials(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "Mo",
        Weekday::Tuesday => "Tu",
        Weekday::Wednesday => "We",
        Weekday::Thursday => "Th",
        Weekday::Friday => "Fr",
        Weekday::Saturday => "Sa",
        Weekday::Sunday => "Su",
    }
}

fn short_day(day: Date) -> String {
    format!("{} {}", day.day, super::time::month_name(day.month))
}

/// The days chosen in words: one day as `Fri 1 Mar 2024`, a whole month as
/// `March 2024`, else the first and last day, `4 – 10 Mar 2024`,
/// `26 Feb – 3 Mar 2024` or `30 Dec 2024 – 5 Jan 2025`.
pub fn range_words(chosen: (Date, Date)) -> String {
    let (from, to) = chosen;
    let last = add_days(to, -1).max(from);
    if last == from {
        return day_words(from);
    }
    if from.day == 1 && to == months_after(from, 1) {
        return month_title(i32::try_from(from.year).unwrap_or(i32::MAX), from.month);
    }
    let end = format!("{} {}", short_day(last), last.year);
    if from.year != last.year {
        format!("{} {} – {end}", short_day(from), from.year)
    } else if from.month != last.month {
        format!("{} – {end}", short_day(from))
    } else {
        format!("{} – {end}", from.day)
    }
}

/// How many nodes the days chosen hold, summed from `counts`: the days of
/// the year those counts are for. It matches the shading.
pub fn range_count(counts: &DayCounts, chosen: (Date, Date)) -> u64 {
    let (from, to) = chosen;
    counts.by_day.range(from..to).map(|(_, c)| c).sum()
}

/// The statement that counts `filter`'s nodes in `range` by the values of
/// `by`, most first, at most `limit` values: the top items under the grid.
/// The filter's own date range is replaced by `range`; every value is a
/// parameter.
pub fn summary_statement(
    filter: &Filter,
    range: &DateRange,
    by: &str,
    limit: usize,
) -> Result<CompiledFilter, FilterError> {
    summary(filter, range, by, limit, None)
}

impl Basis {
    /// Top values on the same dated nodes as the day and month counts.
    pub fn summary_statement(
        &self,
        range: &DateRange,
        by: &str,
        limit: usize,
    ) -> Result<CompiledFilter, FilterError> {
        summary(&self.filter, range, by, limit, self.read.as_ref())
    }
}

fn summary(
    filter: &Filter,
    range: &DateRange,
    by: &str,
    limit: usize,
    read: Option<&super::dates::DateRead>,
) -> Result<CompiledFilter, FilterError> {
    let mut filter = filter.clone();
    filter.dates = Some(range.clone());
    compile_read(
        &filter,
        &Output::DateSummary {
            property: by.to_owned(),
            limit,
        },
        read,
    )
}

/// The rows of [`summary_statement`]: each value and its count, most first.
/// Rows that are not a value and a count are dropped.
pub fn summary_rows(rows: &[Vec<Value>]) -> Vec<(Value, u64)> {
    rows.iter()
        .filter_map(|row| match (row.first()?, row.get(1)?) {
            (value, Value::Integer(count)) => Some((value.clone(), u64::try_from(*count).ok()?)),
            _ => None,
        })
        .collect()
}

/// Today in UTC, where a picker starts before it knows where the data is.
pub fn today() -> Date {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400);
    add_days(
        Date {
            year: 1970,
            month: 1,
            day: 1,
        },
        i64::try_from(days).unwrap_or(0),
    )
}

/// The properties of `label` the summary can group by, from `names` (the
/// catalog's, sorted): the caption keys first (`name`, `title`, `caption`,
/// `label`), then the rest in order. The date property itself, vectors and
/// long text are left out, as the type profile names them.
pub fn summary_properties(
    names: &[String],
    profile: Option<&TypeProfile>,
    label: &str,
    date_property: &str,
) -> Vec<String> {
    let skipped = |name: &str| {
        name == date_property
            || profile.is_some_and(|p| {
                p.properties.iter().any(|t| {
                    t.owner == Owner::Label(label.to_owned())
                        && t.property == name
                        && matches!(t.kind, PropertyKind::Vector { .. } | PropertyKind::LongText)
                })
            })
    };
    let kept: Vec<&String> = names.iter().filter(|n| !skipped(n)).collect();
    let (mut first, rest): (Vec<&String>, Vec<&String>) = kept
        .into_iter()
        .partition(|n| CAPTION_KEYS.contains(&n.as_str()));
    first.sort_by_key(|n| CAPTION_KEYS.iter().position(|k| k == n));
    first.into_iter().chain(rest).cloned().collect()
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

#[cfg(test)]
#[path = "calendar_tests.rs"]
mod tests;
