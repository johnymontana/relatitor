//! Count requests and their results for the Time lens, date picker and Map brush.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use super::{
    DAY_LIMIT, DayCounts, InferredCounts, MONTH_LIMIT, MonthCount, TimeGrain, YEAR_LIMIT,
    day_counts, day_counts_from, grain_statement, inferred_counts, inferred_months,
    inferred_statement, is_inferred_kind, is_lens_kind, month_counts, year_bars, year_counts,
    year_range,
};
use crate::catalog::Owner;
use crate::explore::TypeProfile;
use crate::explore::dates::{DateRange, DateRead, TimeProperty};
use crate::explore::filter::{CompiledFilter, Filter, FilterError, Grain, date_summary};
use crate::result::Value;

/// What the lens's counts were made over: the session's snapshot time and
/// the filter. When either changes, the cached counts are dropped.
#[derive(Debug, Clone, PartialEq)]
pub struct Basis {
    pub snapshot: SystemTime,
    pub filter: Filter,
    pub(in crate::explore) read: Option<DateRead>,
}

impl Basis {
    /// Top values on the same dated nodes as the day and month counts.
    pub fn summary_statement(
        &self,
        range: &DateRange,
        by: &str,
        limit: usize,
    ) -> Result<CompiledFilter, FilterError> {
        date_summary(&self.filter, range, by, limit, self.read.as_ref())
    }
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
    fn property(&self) -> &TimeProperty {
        match self {
            Self::Years { property }
            | Self::Days { property, .. }
            | Self::Months { property }
            | Self::Inferred { property } => property,
        }
    }

    /// The query shown in Show Cypher and read by the main chart.
    pub(in crate::explore) fn for_lens(
        property: &TimeProperty,
        grain: TimeGrain,
        year: Option<i32>,
    ) -> Self {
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

    pub(in crate::explore) fn on_read(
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

/// All charts of an inferred property come from the same read. They
/// are replaced together when that read succeeds again or fails.
#[derive(Debug, Clone, PartialEq)]
struct InferredRead {
    parsed: Arc<InferredCounts>,
    years: Arc<Vec<(i32, u64)>>,
    days: HashMap<i32, Arc<DayCounts>>,
    months: Option<Arc<Vec<MonthCount>>>,
}

impl InferredRead {
    fn new(property: &TimeProperty, rows: &[Vec<Value>]) -> Self {
        let parsed = inferred_counts(rows, &property.kind);
        let mut days = HashMap::new();
        let months = (!property.is_year()).then(|| {
            for (year, _) in year_bars(&parsed.years) {
                days.insert(year, Arc::new(day_counts_from(&parsed, year)));
            }
            Arc::new(inferred_months(&parsed))
        });
        Self {
            years: Arc::new(parsed.years.clone()),
            parsed: Arc::new(parsed),
            days,
            months,
        }
    }
}

type Outcome<T> = Result<Arc<T>, String>;

/// The scheduler needs only the progress of a read, independent of its rows.
enum RequestStatus<'a> {
    Unread(Ask),
    Succeeded,
    Failed(&'a str),
}

impl<'a> RequestStatus<'a> {
    fn from_slot<T>(ask: Ask, outcome: Option<&'a Outcome<T>>) -> Self {
        match outcome {
            None => Self::Unread(ask),
            Some(Ok(_)) => Self::Succeeded,
            Some(Err(why)) => Self::Failed(why),
        }
    }

    fn failure(self) -> Option<&'a str> {
        match self {
            Self::Failed(why) => Some(why),
            _ => None,
        }
    }
}

/// Each completed request has one typed slot. The days of different
/// years and the reads of different properties survive a change of view.
#[derive(Debug, Clone, PartialEq, Default)]
struct PropertyCounts {
    years: Option<Outcome<Vec<(i32, u64)>>>,
    days: HashMap<i32, Outcome<DayCounts>>,
    months: Option<Outcome<Vec<MonthCount>>>,
    inferred: Option<Outcome<InferredRead>>,
}

impl PropertyCounts {
    fn inferred(&self) -> Option<&InferredRead> {
        self.inferred.as_ref()?.as_deref().ok()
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
    /// One completed outcome per request on this basis (#438).
    outcomes: HashMap<TimeProperty, PropertyCounts>,
}

impl TimeLensState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconcile the selected path, the current choice and the profile in
    /// that order. Without a valid choice only the filter label can supply
    /// a default. Clearing a stale choice resets the year too.
    pub fn reconcile(
        &mut self,
        selected: Option<TimeProperty>,
        label: Option<&str>,
        profile: &TypeProfile,
    ) -> bool {
        let path = selected.filter(|p| {
            profile
                .of(&Owner::Label(p.label.clone()), &p.property)
                .is_some_and(|entry| entry.kind == p.kind)
        });
        let next = path.or_else(|| {
            let label = label?;
            let owner = Owner::Label(label.to_owned());
            // Keep the current choice first, then prefer a real date. Ties
            // stay in profile order, as in the picker. Only this label's
            // candidates matter, even on a store with a large schema.
            let current = self.property.as_ref().filter(|p| p.label == label);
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
                label: label.to_owned(),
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

    fn current(&self) -> Option<&PropertyCounts> {
        self.outcomes.get(self.property.as_ref()?)
    }

    pub fn inferred(&self) -> Option<&Arc<InferredCounts>> {
        Some(&self.current()?.inferred()?.parsed)
    }

    /// Keeps the counts when `basis` is the one they were made over, else
    /// drops them. Returns whether they were dropped.
    pub fn rebase(&mut self, basis: Basis) -> bool {
        if self.basis.as_ref() == Some(&basis) {
            return false;
        }
        self.basis = Some(basis);
        self.outcomes.clear();
        true
    }

    pub fn basis(&self) -> Option<&Basis> {
        self.basis.as_ref()
    }

    /// The years with data of the property shown, once read.
    pub fn years(&self) -> Option<&Arc<Vec<(i32, u64)>>> {
        let counts = self.current()?;
        if let Some(read) = counts.inferred() {
            return Some(&read.years);
        }
        counts.years.as_ref()?.as_ref().ok()
    }

    /// The year shown: the one chosen, else the latest with data.
    pub fn year_shown(&self) -> Option<i32> {
        self.year
            .or_else(|| self.years().and_then(|y| y.last()).map(|(y, _)| *y))
    }

    /// The day counts of the year shown, once read.
    pub fn days(&self) -> Option<&Arc<DayCounts>> {
        let year = self.year_shown()?;
        let counts = self.current()?;
        if let Some(read) = counts.inferred() {
            return read.days.get(&year);
        }
        counts.days.get(&year)?.as_ref().ok()
    }

    /// The months with data of the property shown, oldest first, once read.
    pub fn months(&self) -> Option<&Arc<Vec<MonthCount>>> {
        let counts = self.current()?;
        if let Some(read) = counts.inferred() {
            return read.months.as_ref();
        }
        counts.months.as_ref()?.as_ref().ok()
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

    fn status(&self, ask: Ask) -> RequestStatus<'_> {
        let Some(counts) = self.outcomes.get(ask.property()) else {
            return RequestStatus::Unread(ask);
        };
        match ask {
            Ask::Years { .. } => RequestStatus::from_slot(ask, counts.years.as_ref()),
            Ask::Days { year, .. } => RequestStatus::from_slot(ask, counts.days.get(&year)),
            Ask::Months { .. } => RequestStatus::from_slot(ask, counts.months.as_ref()),
            Ask::Inferred { .. } => RequestStatus::from_slot(ask, counts.inferred.as_ref()),
        }
    }

    fn monthly_status(&self) -> Option<RequestStatus<'_>> {
        let property = self.property.as_ref().filter(|p| !p.is_inferred())?;
        Some(self.status(Ask::Months {
            property: property.clone(),
        }))
    }

    pub fn months_failure(&self) -> Option<&str> {
        self.monthly_status()?.failure()
    }

    pub fn months_ask(&self) -> Option<Ask> {
        match self.monthly_status()? {
            RequestStatus::Unread(ask) => Some(ask),
            _ => None,
        }
    }

    /// Advance from years to days only after the years read succeeds.
    /// Inferred dates supply all charts from one request.
    fn chart_status(&self) -> Option<RequestStatus<'_>> {
        let property = self.property.clone()?;
        if property.is_inferred() {
            return Some(self.status(Ask::Inferred { property }));
        }
        let years = self.status(Ask::Years {
            property: property.clone(),
        });
        if matches!(years, RequestStatus::Succeeded) && self.grain != TimeGrain::Year {
            let year = self.year_shown()?;
            return Some(self.status(Ask::Days { property, year }));
        }
        Some(years)
    }

    /// Only the main chart's failed request can replace the main chart.
    pub fn failure(&self) -> Option<&str> {
        self.chart_status()?.failure()
    }

    /// Ask for months after the main chart and only if there are years.
    pub fn next_ask(&self) -> Option<Ask> {
        match self.chart_status()? {
            RequestStatus::Unread(ask) => Some(ask),
            RequestStatus::Failed(_) => None,
            RequestStatus::Succeeded => {
                self.year_shown()?;
                self.months_ask()
            }
        }
    }

    pub fn store(&mut self, ask: &Ask, rows: &[Vec<Value>]) {
        self.finish(ask, Ok(rows));
    }

    pub fn fail(&mut self, ask: Ask, why: impl Into<String>) {
        self.finish(&ask, Err(why.into()));
    }

    fn finish(&mut self, ask: &Ask, rows: Result<&[Vec<Value>], String>) {
        let counts = self.outcomes.entry(ask.property().clone()).or_default();
        match ask {
            Ask::Years { .. } => counts.years = Some(rows.map(|rows| Arc::new(year_counts(rows)))),
            Ask::Days { year, .. } => {
                counts
                    .days
                    .insert(*year, rows.map(|rows| Arc::new(day_counts(*year, rows))));
            }
            Ask::Months { .. } => {
                counts.months = Some(rows.map(|rows| Arc::new(month_counts(rows))))
            }
            Ask::Inferred { property } => {
                counts.inferred =
                    Some(rows.map(|rows| Arc::new(InferredRead::new(property, rows))));
            }
        }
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
