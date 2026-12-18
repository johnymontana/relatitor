//! The Explore tab's frame (issue #42, ADR-0020): which lenses the data
//! supports, the filter the lenses share, the words of its chips, and the
//! statement "Show Cypher" shows.
//!
//! - [`lens_availability`] is the one place the rule for offering a lens
//!   lives. Graph and Table are always offered; Map, Time, Vectors and Reader
//!   only when the type profile finds what they need. A lens that is not
//!   offered carries the reason, for the tooltip of its disabled tab.
//! - [`ExploreFrame`] holds the lens showing and the shared [`Filter`]. It is
//!   kept per open database in [`ExploreState`](super::ExploreState), so it is
//!   dropped when the database closes.
//! - [`chips`] gives the words of each part of the filter, and
//!   [`show_cypher_for`] gives the statement the lens showing runs: the
//!   frame's nodes statement for Graph and Table (and the lenses whose own
//!   output is not built), the count statement on Time (issue #410), and
//!   the places statement on Map (issue #417).

use std::time::SystemTime;

use super::TypeProfile;
use super::calendar::{chosen_of, range_words};
use super::conditions::ConditionError;
use super::dates::{DatePath, DateRead};
use super::filter::{
    AreaFilter, CompiledFilter, Filter, FilterError, Output, PropertyEquals, TextMatch, compile,
};
#[cfg(test)]
use super::map::MAP_POINT_LIMIT;
use super::map::{MapChoice, MapStatements};
use super::state::{ProfileKey, ProfileState};
use super::time::{self, Ask, Basis, TimeGrain, TimeProperty};
use crate::query::param_row;
use crate::result::{Date, Value};
use crate::settings::Lens;

/// Every lens, in the order the lens row shows them.
pub const LENSES: [Lens; 6] = [
    Lens::Graph,
    Lens::Table,
    Lens::Map,
    Lens::Time,
    Lens::Vectors,
    Lens::Reader,
];

/// The confidence a document shape needs for the Reader lens to be offered.
/// Provisional: the `document` fixture's shape scores 1.0, and the sensor
/// readings of the `findings` fixture, which chain but are not a document,
/// score 0.6 and must not be offered (owner decisions, M2, item 13).
pub const READER_MIN_CONFIDENCE: f64 = 0.8;

/// How many nodes a lens asks for at most: the Graph lens's sample and the
/// Table lens's page (issue #337, [`super::graph`]), and what Show Cypher
/// shows. Provisional; the cap is stated in words, never as protection
/// (ADR-0048).
pub const EXPLORE_NODE_LIMIT: usize = 1_000;

/// Why a lens waits: the type profile has not been read yet.
pub const CHECKING: &str = "Checking the data…";
/// Why the Map lens is not offered.
pub const NO_POINTS: &str = "No label has a point property.";
/// Why the Time lens is not offered.
pub const NO_DATES: &str = "No label has a date, a date stored as text or a year.";
/// Why the Vectors lens is not offered.
pub const NO_VECTORS: &str = "No label has a vector property.";
/// Why the Reader lens is not offered.
pub const NO_DOCUMENT: &str = "No document shape was found.";
/// Why a lens is not offered when the type profile could not be read.
pub const NOT_CHECKED: &str = "The data could not be checked.";

/// Whether the lens row offers a lens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    /// The data supports the lens.
    Offered,
    /// The type profile is being read.
    Checking,
    /// The data does not support the lens, and why.
    Unavailable(&'static str),
}

impl Availability {
    pub fn is_offered(self) -> bool {
        self == Self::Offered
    }

    /// The words of the disabled tab's tooltip; `None` when it is offered.
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Offered => None,
            Self::Checking => Some(CHECKING),
            Self::Unavailable(why) => Some(why),
        }
    }
}

/// Which lenses `profile` supports, in the order of [`LENSES`]. With no
/// profile yet, Graph and Table are offered and the others are checking.
///
/// The rule:
/// - Graph and Table: always.
/// - Map: a property holds points ([`TypeProfile::points`]).
/// - Time: a label's property holds real dates or date-times
///   ([`TypeProfile::dates`]), text that reads as a date or integer years
///   (read for viewing and marked inferred, issue #336; [`time::lens_properties`]).
/// - Vectors: a property holds vectors ([`TypeProfile::vectors`]).
/// - Reader: a document shape scores at least [`READER_MIN_CONFIDENCE`].
pub fn lens_availability(profile: Option<&TypeProfile>) -> [(Lens, Availability); 6] {
    LENSES.map(|lens| (lens, availability_of(lens, profile)))
}

fn availability_of(lens: Lens, profile: Option<&TypeProfile>) -> Availability {
    let offered_if = |yes: bool, why: &'static str| {
        if yes {
            Availability::Offered
        } else {
            Availability::Unavailable(why)
        }
    };
    match (lens, profile) {
        (Lens::Graph | Lens::Table, _) => Availability::Offered,
        (_, None) => Availability::Checking,
        (Lens::Map, Some(p)) => offered_if(p.points().next().is_some(), NO_POINTS),
        (Lens::Time, Some(p)) => offered_if(!time::lens_properties(p, None).is_empty(), NO_DATES),
        (Lens::Vectors, Some(p)) => offered_if(p.vectors().next().is_some(), NO_VECTORS),
        (Lens::Reader, Some(p)) => offered_if(
            p.document
                .as_ref()
                .is_some_and(|shape| shape.confidence >= READER_MIN_CONFIDENCE),
            NO_DOCUMENT,
        ),
    }
}

/// Which lenses are offered for a database whose profile is in `state`, as
/// the store is now (`key`): from the profile read for that key, checking
/// while none is, and [`NOT_CHECKED`] for the lenses that need a profile when
/// reading it failed.
pub fn availability_for(
    state: &ProfileState,
    key: Option<&ProfileKey>,
) -> [(Lens, Availability); 6] {
    match state {
        ProfileState::Loaded(k, profile) if Some(k) == key => lens_availability(Some(profile)),
        ProfileState::Failed(k, _) if Some(k) == key => {
            lens_availability(None).map(|(lens, availability)| {
                let availability = match availability {
                    Availability::Checking => Availability::Unavailable(NOT_CHECKED),
                    other => other,
                };
                (lens, availability)
            })
        }
        _ => lens_availability(None),
    }
}

/// The availability of `lens` in `row`.
pub fn availability_in(row: &[(Lens, Availability)], lens: Lens) -> Availability {
    row.iter()
        .find(|(l, _)| *l == lens)
        .map_or(Availability::Checking, |(_, a)| *a)
}

/// What the lens row does with the lens saved for a database once it knows
/// which lenses are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restore {
    /// The saved lens is still being checked: wait.
    Wait,
    /// Show the saved lens.
    Use(Lens),
    /// Nothing saved, or the saved lens is not offered: keep the lens showing.
    Keep,
}

/// What to do with `saved`, the last lens shown for a database, given `row`.
pub fn restore_lens(saved: Option<Lens>, row: &[(Lens, Availability)]) -> Restore {
    let Some(lens) = saved else {
        return Restore::Keep;
    };
    match availability_in(row, lens) {
        Availability::Offered => Restore::Use(lens),
        Availability::Checking => Restore::Wait,
        Availability::Unavailable(_) => Restore::Keep,
    }
}

/// The lens to show when `current` was showing: itself while it is offered or
/// being checked, else Graph.
pub fn fallback_lens(current: Lens, row: &[(Lens, Availability)]) -> Lens {
    match availability_in(row, current) {
        Availability::Unavailable(_) => Lens::Graph,
        _ => current,
    }
}

/// A lens's name on its tab.
pub fn lens_title(lens: Lens) -> &'static str {
    match lens {
        Lens::Graph => "Graph",
        Lens::Table => "Table",
        Lens::Map => "Map",
        Lens::Time => "Time",
        Lens::Vectors => "Vectors",
        Lens::Reader => "Reader",
    }
}

/// A lens's name in lower case, as start words and action ids write it.
pub fn lens_word(lens: Lens) -> &'static str {
    match lens {
        Lens::Graph => "graph",
        Lens::Table => "table",
        Lens::Map => "map",
        Lens::Time => "time",
        Lens::Vectors => "vectors",
        Lens::Reader => "reader",
    }
}

/// The lens named `word`, in any case.
pub fn lens_from_word(word: &str) -> Option<Lens> {
    LENSES
        .into_iter()
        .find(|lens| lens_word(*lens).eq_ignore_ascii_case(word.trim()))
}

/// The issue that builds a lens's contents, and its milestone, for the empty
/// state the lens shows until then.
pub fn lens_builder(lens: Lens) -> (&'static str, &'static str) {
    match lens {
        Lens::Graph | Lens::Table => ("#337", "M2"),
        Lens::Map => ("#49", "M2"),
        Lens::Time => ("#43", "M2"),
        Lens::Vectors => ("#92", "M6"),
        Lens::Reader => ("#94", "M6"),
    }
}

/// An active range owns its path in the shared filter. Only a brush
/// without bounds needs to keep a separate path for the next selection.
#[derive(Debug, Clone, PartialEq)]
enum Brush {
    Off,
    Unbounded(DatePath),
    Filtered,
}

/// The lens showing and the filter the lenses share, for one open database.
#[derive(Debug, Clone, PartialEq)]
pub struct ExploreFrame {
    pub lens: Lens,
    /// The shared filter; `None` until a label is chosen.
    filter: Option<Filter>,
    brush: Brush,
}

impl Default for ExploreFrame {
    fn default() -> Self {
        Self {
            lens: Lens::Graph,
            filter: None,
            brush: Brush::Off,
        }
    }
}

impl ExploreFrame {
    pub fn new() -> Self {
        Self::default()
    }

    /// The constraints currently shared by every lens.
    pub fn filter(&self) -> Option<&Filter> {
        self.filter.as_ref()
    }

    /// Puts the text match on the frame's filter, replacing one already there.
    /// Refused while no label is chosen.
    pub fn add_text(&mut self, text: TextMatch) -> Result<(), ConditionError> {
        let filter = self.filter.as_mut().ok_or(ConditionError::NoLabel)?;
        filter.text = Some(text);
        Ok(())
    }

    /// Puts the equality on the frame's filter, replacing one already there.
    /// Refused while no label is chosen.
    pub fn add_equals(&mut self, equals: PropertyEquals) -> Result<(), ConditionError> {
        let filter = self.filter.as_mut().ok_or(ConditionError::NoLabel)?;
        filter.equals = Some(equals);
        Ok(())
    }

    pub fn set_area(&mut self, area: AreaFilter) -> Result<(), ConditionError> {
        self.filter.as_mut().ok_or(ConditionError::NoLabel)?.area = Some(area);
        Ok(())
    }

    /// Filters `label`'s nodes. Choosing another label drops every condition,
    /// since they name the old label's properties; choosing the same one
    /// keeps them.
    pub fn set_label(&mut self, label: &str) {
        if self.filter.as_ref().is_some_and(|f| f.label == label) {
            return;
        }
        self.filter = Some(Filter::label(label));
        self.brush = Brush::Off;
    }

    pub fn has_brush(&self) -> bool {
        !matches!(self.brush, Brush::Off)
    }

    /// An existing direct range is visible on Map without changing it.
    pub fn date_path(&self) -> Option<DatePath> {
        let filter = self.filter()?;
        match &self.brush {
            Brush::Unbounded(path) => Some(path.clone()),
            Brush::Off | Brush::Filtered => Some(filter.dates.as_ref()?.path(&filter.label)),
        }
    }

    /// Map and Time keep the same range only for the same date and
    /// directed step. Switching the point property does not change either.
    fn change_date_path(&mut self, path: Option<DatePath>) {
        let Some(filter) = &mut self.filter else {
            return;
        };
        if let Some(range) = &filter.dates
            && Some(&range.path(&filter.label)) == path.as_ref()
        {
            self.brush = Brush::Filtered;
        } else {
            filter.dates = None;
            self.brush = path.map_or(Brush::Off, Brush::Unbounded);
        }
    }

    pub fn set_date_path(&mut self, path: DatePath) {
        self.change_date_path(Some(path));
    }

    /// Real dates on the same traversal retain the place and its other
    /// conditions. An unrelated or inferred property follows its own label.
    pub fn set_time_property(&mut self, property: &TimeProperty) {
        if self.has_brush()
            && let Some(mut path) = self.date_path()
            && !property.is_inferred()
            && path.date.label == property.label
        {
            path.date = property.clone();
            self.set_date_path(path);
        } else {
            self.set_label(&property.label);
            if self
                .date_path()
                .is_some_and(|path| path.step.is_some() || path.date != *property)
            {
                self.change_date_path(None);
            }
        }
    }

    /// The picker supplies half-open days for the current source. Refuse
    /// stale choices, including the same property name on a different label.
    pub fn select_dates(&mut self, property: &TimeProperty, chosen: (Date, Date)) -> bool {
        let Some(path) = self.date_for(property) else {
            return false;
        };
        if property.is_inferred() {
            return false;
        }
        let bounds = super::calendar::date_bounds(&property.kind, chosen);
        if self.lens == Lens::Map || self.has_brush() {
            self.brush = Brush::Filtered;
        }
        if let Some(filter) = &mut self.filter {
            filter.dates = Some(path.with_bounds(bounds));
        }
        true
    }

    fn date_for(&self, property: &TimeProperty) -> Option<DatePath> {
        match self.date_path() {
            Some(path) => (path.date == *property).then_some(path),
            None => (self.filter()?.label == property.label).then(|| DatePath {
                step: None,
                date: property.clone(),
            }),
        }
    }

    pub fn uses_date(&self, property: &TimeProperty) -> bool {
        self.date_for(property).is_some()
    }

    /// An inferred property can be viewed but cannot be filtered (#336).
    pub fn rejects_dates(&self, property: &TimeProperty) -> bool {
        property.is_inferred()
            && self.filter.as_ref().is_some_and(|filter| {
                filter.dates.as_ref().is_some_and(|range| {
                    let date = range.path(&filter.label).date;
                    date.label == property.label && date.property == property.property
                })
            })
    }

    /// The same source for counts, picker summaries and Show Cypher.
    /// Time by itself counts the whole label. A brush counts only places
    /// with a WGS-84 point in the resolved property.
    fn time_source(
        &self,
        property: &TimeProperty,
        point: Option<&str>,
    ) -> (Filter, Option<DateRead>) {
        let path = self.date_path().filter(|path| path.date == *property);
        let read = path
            .filter(|path| path.step.is_some() || self.has_brush() || self.lens == Lens::Map)
            .map(|path| DateRead {
                path,
                point: point.map(str::to_owned),
            });
        let mut filter = match (&self.filter, &read) {
            (Some(f), Some(_)) => f.clone(),
            _ => time::lens_filter(self.filter.as_ref(), property),
        };
        filter.dates = None;
        (filter, read)
    }

    pub fn time_basis(
        &self,
        snapshot: SystemTime,
        property: &TimeProperty,
        point: Option<&str>,
    ) -> Basis {
        let (filter, read) = self.time_source(property, point);
        Basis {
            snapshot,
            filter,
            read,
        }
    }

    pub fn remove_area(&mut self) {
        if let Some(filter) = &mut self.filter {
            filter.area = None;
        }
    }

    pub fn remove_dates(&mut self) {
        if self.lens == Lens::Map || self.has_brush() {
            self.brush = self.date_path().map_or(Brush::Off, Brush::Unbounded);
        }
        if let Some(filter) = &mut self.filter {
            filter.dates = None;
        }
    }

    pub fn remove_text(&mut self) {
        if let Some(filter) = &mut self.filter {
            filter.text = None;
        }
    }

    pub fn remove_equals(&mut self) {
        if let Some(filter) = &mut self.filter {
            filter.equals = None;
        }
    }

    /// Removes the condition a chip of `kind` stands for. The label's chip is
    /// not removed: the label pill changes it.
    pub fn remove(&mut self, kind: ChipKind) {
        match kind {
            ChipKind::Label => {}
            ChipKind::Area => self.remove_area(),
            ChipKind::Dates => self.remove_dates(),
            ChipKind::Text => self.remove_text(),
            ChipKind::Equals => self.remove_equals(),
        }
    }

    /// Removes every condition. The label stays.
    pub fn clear(&mut self) {
        self.remove_dates();
        if let Some(filter) = &mut self.filter {
            filter.area = None;
            filter.text = None;
            filter.equals = None;
        }
    }

    /// Whether the filter has a condition besides its label.
    pub fn has_conditions(&self) -> bool {
        self.filter.as_ref().is_some_and(Filter::has_conditions)
    }
}

/// Which part of the filter a chip shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChipKind {
    Label,
    Area,
    Dates,
    Text,
    Equals,
}

impl ChipKind {
    /// Whether the chip has an ×. The label's has not.
    pub fn removable(self) -> bool {
        self != Self::Label
    }
}

/// One chip of the filter bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub kind: ChipKind,
    pub text: String,
}

/// The chips of `filter`: the label, then the area, the dates, the text and
/// the equality, each when set.
pub fn chips(filter: &Filter) -> Vec<Chip> {
    let mut chips = vec![Chip {
        kind: ChipKind::Label,
        text: filter.label.clone(),
    }];
    if let Some(area) = &filter.area {
        chips.push(Chip {
            kind: ChipKind::Area,
            text: area_words(area),
        });
    }
    if let Some(dates) = &filter.dates {
        let property = dates.step().map_or_else(
            || dates.property().to_owned(),
            |step| format!("{}.{}", step.to, dates.property()),
        );
        let days =
            chosen_of(dates, dates.property()).map_or_else(|| "No days".to_owned(), range_words);
        chips.push(Chip {
            kind: ChipKind::Dates,
            text: format!("{property} · {days}"),
        });
    }
    if let Some(text) = &filter.text {
        let words = match (&text.property, &text.index) {
            (Some(property), None) => format!("{property} contains ‘{}’", text.text),
            (Some(property), Some(index)) => {
                format!("{property} matches ‘{}’ in {index}", text.text)
            }
            (None, Some(index)) => format!("matches ‘{}’ in {index}", text.text),
            (None, None) => format!("contains ‘{}’", text.text),
        };
        chips.push(Chip {
            kind: ChipKind::Text,
            text: words,
        });
    }
    if let Some(equals) = &filter.equals {
        chips.push(Chip {
            kind: ChipKind::Equals,
            text: format!("{} = {}", equals.property, value_words(&equals.value)),
        });
    }
    chips
}

fn area_words(area: &AreaFilter) -> String {
    match area {
        AreaFilter::Box { property, .. } => format!("{property} inside a box"),
        AreaFilter::Radius {
            property,
            longitude,
            latitude,
            metres,
        } => format!(
            "{property} within {} of {}",
            distance_words(*metres),
            place_words(*longitude, *latitude)
        ),
        AreaFilter::Region { property, region } => format!("{property} in {}", region.name()),
        AreaFilter::Polygon { property, ring } => {
            format!("{property} inside a polygon of {} points", ring.len())
        }
    }
}

/// A distance in metres up to a kilometre, else in kilometres with at most
/// one decimal.
pub fn distance_words(metres: f64) -> String {
    if metres < 1_000.0 {
        format!("{} m", metres.round())
    } else {
        let km = (metres / 100.0).round() / 10.0;
        if km.fract() == 0.0 {
            format!("{km:.0} km")
        } else {
            format!("{km:.1} km")
        }
    }
}

/// A place as latitude and longitude with two decimals and a hemisphere:
/// `51.51° N, 0.13° W`.
pub fn place_words(longitude: f64, latitude: f64) -> String {
    let ns = if latitude < 0.0 { 'S' } else { 'N' };
    let ew = if longitude < 0.0 { 'W' } else { 'E' };
    format!("{:.2}° {ns}, {:.2}° {ew}", latitude.abs(), longitude.abs())
}

/// A value as a chip writes it: text in quotes, anything else as the Params
/// panel would show it.
fn value_words(value: &Value) -> String {
    match value {
        Value::String(text) => format!("‘{text}’"),
        other => param_row("", other).text,
    }
}

/// The nodes output a lens asks for: at most [`EXPLORE_NODE_LIMIT`]. The
/// Graph lens runs exactly this, then the relationships among the nodes; the
/// Table lens runs the same filter a page at a time
/// ([`super::graph::table_query`]). Show Cypher compiles it for
/// [`LensChoice::Nodes`]. Time, Vectors and Map show their own statements
/// ([`show_cypher_for`]).
pub fn lens_output(lens: Lens) -> Output {
    let nodes = Output::Nodes {
        limit: EXPLORE_NODE_LIMIT,
    };
    match lens {
        Lens::Graph => nodes,
        Lens::Table => nodes,
        Lens::Map => nodes,
        Lens::Time => nodes,
        Lens::Vectors => nodes,
        Lens::Reader => nodes,
    }
}

/// What the lens showing has chosen, as far as its statement depends on it:
/// the app reads it from the lens's own state and the core builds the
/// statement ([`show_cypher_for`]).
#[derive(Debug, Clone, PartialEq)]
pub enum LensChoice {
    /// Graph, Table, Reader, or a lens that has not settled.
    Nodes,
    /// The Vectors lens reads groups for the filtered projection.
    Vectors {
        projection: std::sync::Arc<super::projection::Projection>,
        colour: Option<String>,
    },
    /// The Map lens's point property and what sizes the dots.
    Map(MapChoice),
    /// The Time lens: its property, its grain and the year shown, `None`
    /// until the years are read.
    Time {
        point: Option<String>,
        property: TimeProperty,
        grain: TimeGrain,
        year: Option<i32>,
    },
}

/// The statement "Show Cypher" shows for `frame` while the lens showing has
/// chosen `choice`: exactly the statement that lens runs, with its
/// parameters. `None` until a label is chosen.
///
/// - [`LensChoice::Nodes`]: the frame's filter compiled for
///   [`lens_output`].
/// - [`LensChoice::Map`]: the places statement in the side panel
///   ([`MapStatements::shown`]), including the filter's conditions.
/// - [`LensChoice::Time`]: [`time::lens_statement`], over
///   [`time::lens_filter`]: the count per year with the Year grain or while no
///   year is known, else the count per day of the year shown (Day, Week and
///   Month are all regrouped from the days), and for an inferred property the
///   count per value; the shared date range is left out, as the lens does.
pub fn show_cypher_for(
    frame: &ExploreFrame,
    choice: &LensChoice,
) -> Option<Result<CompiledFilter, FilterError>> {
    let filter = frame.filter.as_ref()?;
    Some(match choice {
        LensChoice::Nodes => compile(filter, &lens_output(frame.lens)),
        LensChoice::Vectors { projection, colour } => {
            super::scatter::metadata(filter, projection, colour.as_deref())
        }
        LensChoice::Map(map) => {
            MapStatements::for_lens(filter, &map.property, &map.weight, map.shade)
                .map(|statements| statements.shown().clone())
        }
        LensChoice::Time {
            point,
            property,
            grain,
            year,
        } => {
            let (filter, read) = frame.time_source(property, point.as_deref());
            Ask::for_lens(property, *grain, *year).on_read(&filter, read.as_ref())
        }
    })
}

/// The frame's nodes statement: [`show_cypher_for`] with
/// [`LensChoice::Nodes`], the filter compiled for [`lens_output`]. `None`
/// until a label is chosen.
pub fn show_cypher(frame: &ExploreFrame) -> Option<Result<CompiledFilter, FilterError>> {
    show_cypher_for(frame, &LensChoice::Nodes)
}

/// The words "Show Cypher" shows when the filter does not compile.
pub fn filter_error_words(err: &FilterError) -> String {
    let mut words = err.to_string();
    if let Some(first) = words.get(..1) {
        let upper = first.to_ascii_uppercase();
        words.replace_range(..1, &upper);
    }
    format!("The filter does not compile: {words}.")
}

#[cfg(test)]
#[path = "frame_tests.rs"]
mod tests;
