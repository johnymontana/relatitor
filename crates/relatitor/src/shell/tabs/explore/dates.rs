//! The date picker in the Explore tab (issue #44, ADR-0026): the filter
//! bar's date control and its popover, and the Time lens's right panel. Both
//! are the one [`DatePicker`] component, shaded by the Time lens's day
//! counts, and both set the shared date filter, so the same chip shows on
//! every lens.
//!
//! - The filter bar's control is a pill after the label pill: the range
//!   chosen in words, or "Any date". It works on the shared range's property
//!   when that is a date property of the filter's label, else on the label's
//!   first date property; with none it is disabled and says why.
//! - Its popover reads the day counts of the year it shows with the Time
//!   lens's own statements and cache ([`TimeLensState`] and
//!   [`Ask`](relatitor_core::explore::time::Ask)), on its own runner, with
//!   the session's safe mode and the default timeout (ADR-0048). Stepping
//!   into another year reads that year.
//! - In the Time lens the panel uses the lens's property and the counts of
//!   the year the lens shows; stepping the panel into another year steps the
//!   lens (provisional: the picker follows the lens's year).
//! - Choosing days sets a half-open range on the current date path.
//! - Under the grid, the summary: the range in words, how many nodes it
//!   holds (the sum of the day counts, so it matches the shading), and the
//!   top values of a property the person picks, counted by one bounded
//!   statement ([`Basis::summary_statement`](relatitor_core::explore::time::Basis::summary_statement)).

mod summary;

use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable, Subscription, Window, div, prelude::*,
    px,
};
use relatitor_core::explore::calendar::{self, chosen_of, range_words};
use relatitor_core::explore::filter::Filter;
use relatitor_core::explore::frame::CHECKING;
use relatitor_core::explore::time::{DayCounts, TimeLensState, TimeProperty, time_properties};
use relatitor_core::explore::{ProfileState, TypeProfile};
use relatitor_core::query::param_row;
use relatitor_core::result::{Date, Value};
use relatitor_core::session::RunOptions;
use relatitor_core::settings::Lens;
use relatitor_core::shell::{DatabaseId, OpenState};

use super::date_counts::{CountReader, Demand};
use super::state::ExplorePopover;
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{CAPTION, MONO, SMALL};
use crate::ui::date_picker::{DatePicker, DatePickerEvent};
use crate::ui::section_caption::SectionCaption;
use crate::ui::tooltip::Tooltip;

/// What the date control says when no range is set.
pub const ANY_DATE: &str = "Any date";
/// Why the date control is disabled before a label is chosen.
pub const NO_LABEL: &str = "Choose a label to filter by date.";
/// The name, and the prefix of every selector, of the filter bar's picker.
pub const POPOVER_PICKER: &str = "explore-dates-picker";
/// The name, and the prefix of every selector, of the Time lens's picker.
pub const PANEL_PICKER: &str = "explore-time-picker";

/// Where a picker is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    /// The filter bar's popover.
    Popover,
    /// The Time lens's right panel.
    Panel,
}

impl Surface {
    fn prefix(self) -> &'static str {
        match self {
            Self::Popover => POPOVER_PICKER,
            Self::Panel => PANEL_PICKER,
        }
    }
}

/// The date pickers of one database's Explore tab and what they read.
pub struct DatesPopover {
    /// The filter bar's picker.
    pub(crate) picker: Entity<DatePicker>,
    /// The Time lens's picker.
    pub(crate) panel: Entity<DatePicker>,
    /// The popover's day counts: the Time lens's state, reused to read and
    /// cache a year's counts.
    counts: TimeLensState,
    read: CountReader,
    summary: summary::Summary,
    /// The popover's picker has been put on the range or the data since it
    /// opened.
    placed: bool,
    /// The lens year the panel was last put on.
    panel_year: Option<i32>,
    _subscriptions: Vec<Subscription>,
}

impl DatesPopover {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let today = calendar::today();
        let first = super::time::system_first_weekday();
        let picker = cx.new(|cx| DatePicker::new(POPOVER_PICKER, today, first, cx));
        let panel = cx.new(|cx| DatePicker::new(PANEL_PICKER, today, first, cx));
        let subscriptions = vec![
            cx.subscribe(&picker, move |shell, _, event: &DatePickerEvent, cx| {
                picker_event(shell, id, Surface::Popover, *event, cx);
            }),
            cx.subscribe(&panel, move |shell, _, event: &DatePickerEvent, cx| {
                picker_event(shell, id, Surface::Panel, *event, cx);
            }),
        ];
        Self {
            picker,
            panel,
            counts: TimeLensState::new(),
            read: CountReader::new(id, |tab| (&mut tab.dates.read, &mut tab.dates.counts), cx),
            summary: summary::Summary::new(id, cx),
            placed: false,
            panel_year: None,
            _subscriptions: subscriptions,
        }
    }

    /// The popover's day counts.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn counts(&self) -> &TimeLensState {
        &self.counts
    }

    /// Whether a count or the summary is being read.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.read.is_busy(cx) || self.summary.is_busy(cx)
    }
}

/// What the filter bar draws for the date control.
pub struct DateControl {
    /// The range in words, or [`ANY_DATE`].
    pub words: String,
    /// Why the control is disabled.
    pub disabled: Option<String>,
    /// Whether the popover is open.
    pub open: bool,
    /// The popover's body, while it is open.
    pub body: Option<AnyElement>,
}

fn profile_of(shell: &Shell, id: DatabaseId) -> Option<Arc<TypeProfile>> {
    match shell.route().workspace().get(id)?.explore().profile_state() {
        ProfileState::Loaded(_, profile) => Some(profile.clone()),
        _ => None,
    }
}

fn frame_filter(shell: &Shell, id: DatabaseId) -> Option<&Filter> {
    shell.explore_frame(id)?.filter()
}

/// The brush's property when a path is selected, otherwise the range's
/// property on the filter label or that label's first real date.
pub(crate) fn control_property(shell: &Shell, id: DatabaseId) -> Result<TimeProperty, String> {
    let filter = frame_filter(shell, id).ok_or_else(|| NO_LABEL.to_owned())?;
    let profile = profile_of(shell, id).ok_or_else(|| CHECKING.to_owned())?;
    if let Some(path) = shell.explore_frame(id).and_then(|frame| frame.date_path()) {
        return Ok(path.date);
    }
    time_properties(&profile, Some(&filter.label))
        .into_iter()
        .find(|p| p.label == filter.label)
        .ok_or_else(|| format!("No date property on {}", filter.label))
}

/// The property a surface works on: the control's for the popover, the
/// lens's for the panel.
fn surface_property(shell: &Shell, id: DatabaseId, surface: Surface) -> Option<TimeProperty> {
    match surface {
        Surface::Popover => control_property(shell, id).ok(),
        Surface::Panel => shell
            .explore
            .get(id)
            .and_then(|tab| tab.time.state.property().cloned()),
    }
}

/// The days of the shared range, half-open, when it is on `property` and the
/// filter is on its label.
fn chosen_on(shell: &Shell, id: DatabaseId, property: &TimeProperty) -> Option<(Date, Date)> {
    let frame = shell
        .explore_frame(id)
        .filter(|frame| frame.uses_date(property))?;
    chosen_of(frame.filter()?.dates.as_ref()?, &property.property)
}

/// The day counts a surface shades with.
fn surface_days(shell: &Shell, id: DatabaseId, surface: Surface) -> Option<Arc<DayCounts>> {
    let tab = shell.explore.get(id)?;
    match surface {
        Surface::Popover => tab.dates.counts.days().cloned(),
        Surface::Panel => tab.time.state.days().cloned(),
    }
}

/// The filter bar's date control for `id`, with its popover's body while it
/// is open. Starts what the pickers need after the frame.
pub(super) fn date_control(
    shell: &Shell,
    id: DatabaseId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> DateControl {
    let open = shell
        .explore
        .get(id)
        .is_some_and(|tab| tab.popover == Some(ExplorePopover::Dates));
    let time = shell
        .explore_frame(id)
        .is_some_and(|f| f.lens == Lens::Time);
    // GPUI drops this state when we switch tabs or databases, so returning
    // to a calendar also picks up a change in the system's week start.
    let previous = window
        .use_keyed_state(("explore-calendars", id.get()), cx, |_, _| (false, false))
        .update(cx, |last, _| std::mem::replace(last, (open, time)));
    cx.defer_in(window, move |shell, window, cx| {
        ensure(shell, id, previous, window, cx)
    });
    match control_property(shell, id) {
        Ok(property) => {
            let words =
                chosen_on(shell, id, &property).map_or_else(|| ANY_DATE.to_owned(), range_words);
            let body = open.then(|| popover_body(shell, id, &property, cx));
            DateControl {
                words,
                disabled: None,
                open,
                body,
            }
        }
        Err(why) => DateControl {
            words: ANY_DATE.to_owned(),
            disabled: Some(why),
            open: false,
            body: None,
        },
    }
}

/// The picker describes the filter. Show Cypher describes the actual query,
/// which on Time can count a whole year independently of that selection.
pub(super) fn exclusive_end(to: &Value, theme: &Theme) -> AnyElement {
    let text = format!("Exclusive end ($to) · {}", param_row("to", to).text);
    SMALL
        .apply(div())
        .id("explore-exclusive-end")
        .role(gpui::Role::Status)
        .aria_label(text.clone())
        .text_color(theme.muted)
        .child(text.clone())
        .debug_selector(move || text)
        .into_any_element()
}

/// The popover's body: the property, the picker and the summary.
fn popover_body(
    shell: &Shell,
    id: DatabaseId,
    property: &TimeProperty,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(tab) = shell.explore.get(id) else {
        return div().into_any_element();
    };
    let failure = tab.dates.counts.failure().map(|why| {
        SMALL
            .apply(div())
            .flex()
            .gap(px(6.))
            .child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(format!("The counts could not be read: {why}"))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex_none()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    MONO.apply(div())
                        .id("explore-dates-property")
                        .debug_selector(|| "explore-dates-property".into())
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis_middle()
                        .tooltip(Tooltip::text(property.name(), None))
                        .child(property.name()),
                )
                .child(
                    div()
                        .debug_selector(|| "explore-dates-kind".into())
                        .text_color(theme.muted)
                        .child(CAPTION.text(property.kind_words())),
                ),
        )
        .when_some(
            frame_filter(shell, id).and_then(|f| f.dates.as_ref()),
            |this, range| this.child(exclusive_end(&range.to(), &theme)),
        )
        .child(tab.dates.picker.clone())
        .children(failure)
        .child(summary::render(shell, id, Surface::Popover, &theme, cx))
        .into_any_element()
}

/// The Time lens's right panel: the picker on the lens's property and year,
/// and the summary. The right panel decides when the picker applies.
pub(super) fn time_panel(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(tab) = shell.explore.get(id) else {
        return div().into_any_element();
    };
    div()
        .id("explore-time-panel")
        .debug_selector(|| "explore-time-panel".into())
        .flex_none()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(16.))
        .child(SectionCaption::new("Date picker"))
        .child(tab.dates.panel.clone())
        .child(summary::render(shell, id, Surface::Panel, &theme, cx))
        .into_any_element()
}

/// Before the next frame: when the popover opens, puts the focus in its
/// picker; reads the popover's day counts; keeps both pickers on their
/// counts, the range and the year; and reads the summary of the surface
/// showing.
fn ensure(
    shell: &mut Shell,
    id: DatabaseId,
    (was_open, was_time): (bool, bool),
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let lens = db.explore().frame.lens;
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let open = tab.popover == Some(ExplorePopover::Dates);
    let opened = open && !was_open;
    if opened || (lens == Lens::Time && !was_time) {
        tab.time.refresh_weekday(cx);
    }
    if opened {
        tab.dates.placed = false;
        tab.dates.summary.close_menu();
        let focus = tab.dates.picker.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }
    if open {
        ensure_counts(shell, id, cx);
        sync_popover(shell, id, cx);
    }
    if lens == Lens::Time {
        sync_panel(shell, id, cx);
    }
    let surface = if open {
        Some(Surface::Popover)
    } else if lens == Lens::Time {
        Some(Surface::Panel)
    } else {
        None
    };
    if let Some(surface) = surface {
        summary::ensure(shell, id, surface, cx);
    }
}

/// Reads the popover's day counts: the years with data, then the days of
/// the year shown, over the frame's filter without its range. A count still
/// running for something else is stopped first.
fn ensure_counts(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Ok(property) = control_property(shell, id) else {
        return;
    };
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let Some(session) = db.session() else {
        return;
    };
    let point = super::state::date_point(shell, id);
    let basis = db
        .explore()
        .frame
        .time_basis(session.snapshot_time(), &property, point.as_deref());
    let options = RunOptions::for_profile(&defaults);
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let dates = &mut tab.dates;
    if dates.counts.property() != Some(&property) {
        dates.counts.set_property(property);
        dates.placed = false;
    }
    dates.read.ensure(
        &mut dates.counts,
        basis,
        Demand::Charts,
        session,
        options,
        cx,
    );
}

/// Keeps the popover's picker on its counts and the shared range, and, once
/// after it opens, puts it on the range or on the last day with data.
fn sync_popover(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let property = control_property(shell, id).ok();
    let chosen = property.as_ref().and_then(|p| chosen_on(shell, id, p));
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let first = tab.time.first_weekday();
    let dates = &mut tab.dates;
    let days = dates.counts.days().cloned();
    let picker = dates.picker.clone();
    picker.update(cx, |p, cx| {
        p.set_first(first, cx);
        p.set_counts(days.clone(), cx);
        p.show(chosen, cx);
    });
    if dates.placed {
        return;
    }
    let target = match (chosen, &days) {
        (Some((from, _)), _) => Some(from),
        (None, Some(days)) => Some(last_day_of(days)),
        (None, None) if dates.counts.years().is_some_and(|y| y.is_empty()) => None,
        (None, None) => return,
    };
    dates.placed = true;
    if let Some(day) = target {
        if let Ok(year) = i32::try_from(day.year) {
            dates.counts.year = Some(year);
        }
        picker.update(cx, |p, cx| p.move_to(day, cx));
    }
}

/// The last day with data in `days`, or 1 January of its year.
fn last_day_of(days: &DayCounts) -> Date {
    days.by_day.keys().next_back().copied().unwrap_or(Date {
        year: i64::from(days.year),
        month: 1,
        day: 1,
    })
}

/// Keeps the Time lens's picker on the lens's counts, its year and the
/// shared range.
fn sync_panel(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let property = surface_property(shell, id, Surface::Panel);
    let chosen = property.as_ref().and_then(|p| chosen_on(shell, id, p));
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let first = tab.time.first_weekday();
    let days = tab.time.state.days().cloned();
    let year = tab.time.state.year_shown();
    let panel = tab.dates.panel.clone();
    panel.update(cx, |p, cx| {
        p.set_first(first, cx);
        p.set_counts(days.clone(), cx);
        p.show(chosen, cx);
    });
    // When the lens shows another year, the panel follows once its counts
    // are read.
    let Some(year) = year else {
        return;
    };
    if tab.dates.panel_year == Some(year) {
        return;
    }
    let Some(days) = days.filter(|d| d.year == year) else {
        return;
    };
    tab.dates.panel_year = Some(year);
    let day = match chosen {
        Some((from, _)) if from.year == i64::from(year) => from,
        _ => last_day_of(&days),
    };
    if panel.read(cx).state().shown.0 != year {
        panel.update(cx, |p, cx| p.move_to(day, cx));
    }
}

/// A picker chose days, or showed another month.
fn picker_event(
    shell: &mut Shell,
    id: DatabaseId,
    surface: Surface,
    event: DatePickerEvent,
    cx: &mut Context<Shell>,
) {
    match event {
        DatePickerEvent::Chosen(chosen) => {
            if let Err(why) = shell.set_explore_dates(id, surface, chosen, cx) {
                log::warn!("explore: the days were not chosen: {why}");
            }
        }
        DatePickerEvent::MonthShown(year, _) => match surface {
            Surface::Popover => {
                if let Some(tab) = shell.explore.get_mut(id) {
                    tab.dates.counts.year = Some(year);
                }
                cx.notify();
            }
            Surface::Panel => {
                let shown = shell
                    .explore
                    .get(id)
                    .and_then(|tab| tab.time.state.year_shown());
                if let Some(tab) = shell.explore.get_mut(id) {
                    tab.dates.panel_year = Some(year);
                }
                if shown != Some(year) {
                    shell.set_time_year(id, year, cx);
                }
            }
        },
    }
}

/// What the date pickers do, for their controls, the start words and the
/// tests.
impl Shell {
    /// The date pickers of `id`, once its Explore tab exists.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn explore_dates(&self, id: DatabaseId) -> Option<&DatesPopover> {
        self.explore.get(id).map(|tab| &tab.dates)
    }

    /// Sets the shared date filter to the days `chosen` (half-open) on the
    /// property of `surface`.
    pub(crate) fn set_explore_dates(
        &mut self,
        id: DatabaseId,
        surface: Surface,
        chosen: (Date, Date),
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let property =
            surface_property(self, id, surface).ok_or("the picker has no date property")?;
        self.select_date_range(id, &property, chosen, None, cx)
    }

    /// Charts also supply the active day, lost when sorting the endpoints
    /// into a half-open range. The picker already moved its own cursor.
    pub(super) fn select_date_range(
        &mut self,
        id: DatabaseId,
        property: &TimeProperty,
        chosen: (Date, Date),
        active: Option<Date>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if property.is_inferred() {
            return Err("inferred dates cannot be filtered in the engine");
        }
        let frame = self.explore_frame_mut(id).ok_or("the database is closed")?;
        if !frame.select_dates(property, chosen) {
            return Err("the filter is not on the property's label");
        }
        let reveal = active.filter(|_| frame.lens == Lens::Time);
        let brush = frame.has_brush();
        if let Some(tab) = self.explore.get_mut(id) {
            if let Some(day) = reveal {
                tab.dates
                    .panel
                    .update(cx, |p, cx| p.reveal(chosen, day, cx));
            } else if brush {
                // A brush or popover choice may be outside the year now in view.
                tab.time.state.year = i32::try_from(chosen.0.year).ok();
                tab.dates.panel.update(cx, |p, cx| p.move_to(chosen.0, cx));
            }
        }
        cx.notify();
        Ok(())
    }

    /// Opens the filter bar's date popover of `id`, or says why it cannot.
    pub(crate) fn open_explore_dates(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        control_property(self, id)?;
        let tab = self
            .explore
            .get_mut(id)
            .ok_or("the Explore tab is not open")?;
        tab.popover = Some(ExplorePopover::Dates);
        cx.notify();
        Ok(())
    }

    /// Chooses in a picker as the keyboard does: `mode`, then the cursor on
    /// `from` and Enter; in Range mode, then the cursor on `to` and Enter.
    /// The Time lens's panel when the lens shows, else the filter bar's
    /// popover, opened first.
    pub(crate) fn date_pick(
        &mut self,
        id: DatabaseId,
        mode: calendar::PickMode,
        from: Date,
        to: Date,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let lens = self
            .explore_frame(id)
            .map(|f| f.lens)
            .ok_or("no database is open")?;
        let picker = if lens == Lens::Time {
            surface_property(self, id, Surface::Panel)
                .ok_or("the Time lens shows no date property")?;
            self.explore.get(id).map(|tab| tab.dates.panel.clone())
        } else {
            self.open_explore_dates(id, cx)?;
            self.explore.get(id).map(|tab| tab.dates.picker.clone())
        }
        .ok_or("the Explore tab is not open")?;
        picker.update(cx, |p, cx| {
            p.set_mode(mode, cx);
            p.move_to(from, cx);
            p.choose(cx);
            if mode == calendar::PickMode::Range {
                p.move_to(to, cx);
                p.choose(cx);
            }
        });
        Ok(())
    }

    /// The shared date range of `id` in words, when one is set.
    pub(crate) fn explore_dates_words(&self, id: DatabaseId) -> Option<String> {
        let range = frame_filter(self, id)?.dates.as_ref()?;
        chosen_of(range, range.property()).map(range_words)
    }
}
