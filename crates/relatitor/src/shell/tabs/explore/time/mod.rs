//! The Time lens (issue #43, ADR-0026; `docs/design/screens.md`, "J. Time
//! lens"): a label's nodes counted per day of a date property, drawn as a
//! year heatmap ([`heatmap`]), or as bars per week, month or year ([`bars`]).
//! Above the chart, a callout names a period that is thin compared with its
//! neighbours ([`gap`]); under it, every month of the whole range
//! ([`months`]) and the counts by weekday of the year in view (issue #45).
//!
//! - The lens bar holds the year stepper, the property picker (every date
//!   and date-time property the profiler found, the filter's label first)
//!   and the grain: Day, Week, Month, Year.
//! - The counts come from the core ([`relatitor_core::explore::time`]): the
//!   years with data, then the days of the year shown, then the months of
//!   the whole range, each one statement from the filter compiler, run on
//!   the lens's own [`QueryRunner`] with the session's safe mode and the
//!   default guardrails' timeout. Weeks, the months of a year and the
//!   weekdays are regrouped from the days in the core, by the week start the
//!   system says ([`weekday`]). The gaps are found in the core from the
//!   months, by a stated rule.
//! - The counts are cached per property and year for one basis: the
//!   session's snapshot and the frame's filter without its date range. When
//!   either changes the lens stops what it runs and reads again.
//! - Clicking a day, or dragging across several, sets the shared date filter
//!   (`frame.filter.dates`), which the filter bar shows as a chip and the
//!   other lenses honour. The lens draws that range as the selection and
//!   does not narrow its own counts by it.
//!
//! Show Cypher on this lens shows the count statement it runs, from the core
//! (`frame::show_cypher_for`, issue #410): the days of the year shown, or
//! the years with the Year grain or before the years are read, with their
//! parameters; Open in Query runs it.
//!
//! Inferred dates (issue #336): the picker also lists each label's text
//! dates and integer years ([`lens_properties`]), after its real dates. For
//! one of those the lens reads every value once, counted per value in the
//! engine ([`relatitor_core::explore::time::inferred_statement`]), and the
//! core reads the days from them; the charts are the same. The lens bar says
//! "Inferred", a note says the dates cannot be filtered in the engine, and a
//! callout lists the values that were not read. Days cannot be selected and
//! the right panel offers no date picker, since both set a filter the engine
//! runs. A year property shows the Year grain only. In the right panel, a
//! sparkline draws a relationship property over time for the selected node
//! ([`spark`]).

mod bars;
mod gap;
mod heatmap;
mod months;
mod spark;
mod weekday;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::explore::ProfileState;
use relatitor_core::explore::TypeProfile;
use relatitor_core::explore::calendar::span;
use relatitor_core::explore::filter::CompiledFilter;
use relatitor_core::explore::frame::filter_error_words;
use relatitor_core::explore::time::{
    Ask, Basis, Gap, INFERRED_CUT, INFERRED_NO_PICKER, INFERRED_NO_SELECTION, INFERRED_NOTE,
    MonthCount, TimeGrain, TimeLensState, TimeProperty, Weekday, YEAR_ONLY, busiest_words,
    count_words, gap_words, gaps, grain_offered, lens_filter, lens_properties, selected_days,
    unparsed_words,
};
use relatitor_core::result::{Date, ResultSet};
use relatitor_core::shell::{DatabaseId, OpenState};

pub use weekday::system_first_weekday;

use super::state::profile_run_options;
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState, run_statement};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{BODY, HEADING, MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::list_row::ListRow;
use crate::ui::pill::{Pill, PillTone};
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};

/// What the property picker says before a property is chosen.
pub const CHOOSE_PROPERTY: &str = "Choose a date property";

/// The Time lens of one database's Explore tab.
pub struct TimeLens {
    pub(crate) state: TimeLensState,
    runner: Entity<QueryRunner<ResultSet>>,
    /// What the runner is reading: the count, its statement and the basis it
    /// was asked for.
    running: Option<(Ask, CompiledFilter, Basis)>,
    /// The week start, read from the system once.
    first: Option<Weekday>,
    /// A drag across days: where it started and where it is now.
    drag: Option<(Date, Date)>,
    picker_open: bool,
    /// A click or a drag on the days of an inferred property was refused:
    /// the note says why.
    refused: bool,
    /// The sparkline of the selected node (issue #336).
    pub(crate) spark: spark::Spark,
    _subscriptions: Vec<Subscription>,
}

impl TimeLens {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let runner = cx.new(|_| QueryRunner::<ResultSet>::new());
        let subscriptions = vec![
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    count_done(shell, id, cx);
                }
            }),
        ];
        Self {
            state: TimeLensState::new(),
            runner,
            running: None,
            first: None,
            drag: None,
            picker_open: false,
            refused: false,
            spark: spark::Spark::new(id, cx),
            _subscriptions: subscriptions,
        }
    }

    /// The week start the lens uses: the system's, once read; Monday before.
    pub(crate) fn first_weekday(&self) -> Weekday {
        self.first.unwrap_or(Weekday::Monday)
    }

    /// The days a drag covers so far, first and last.
    pub(crate) fn dragging(&self) -> Option<(Date, Date)> {
        self.drag.map(|(a, b)| if a <= b { (a, b) } else { (b, a) })
    }

    /// Whether a count is being read.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }
}

/// The type profile of `id`, when one has been read.
fn profile_of(shell: &Shell, id: DatabaseId) -> Option<std::sync::Arc<TypeProfile>> {
    match shell.route().workspace().get(id)?.explore().profile_state() {
        ProfileState::Loaded(_, profile) => Some(profile.clone()),
        _ => None,
    }
}

/// Before a Time or Map brush frame: reads the week start
/// once, settles the property for the filter's label, keeps or drops the
/// counts for the basis, and starts the next count the lens needs. A count
/// still running for something else is stopped first.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let profile = profile_of(shell, id);
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let Some(session) = db.session() else {
        return;
    };
    let frame = &db.explore().frame;
    let brush = frame.lens == relatitor_core::settings::Lens::Map;
    let frame_filter = frame.filter.clone();
    let snapshot = session.snapshot_time();
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let lens = &mut tab.time;
    if lens.first.is_none() {
        lens.first = Some(system_first_weekday());
    }
    let Some(profile) = profile else {
        return;
    };
    // A brush path can lead to a different label. Keep the place label
    // and use the date selected on that path for every count.
    if let Some(path) = frame_filter.as_ref().and_then(|f| f.date_path.as_ref()) {
        lens.state.set_property(path.date.clone());
    } else {
        let label = frame_filter.as_ref().map(|f| f.label.as_str());
        let properties = lens_properties(&profile, label);
        let keep = lens
            .state
            .property
            .as_ref()
            .is_some_and(|p| Some(p.label.as_str()) == label && properties.contains(p));
        if !keep {
            match properties
                .into_iter()
                .find(|p| Some(p.label.as_str()) == label)
            {
                Some(p) => lens.state.set_property(p),
                None => lens.state.property = None,
            }
        }
    }
    let Some(property) = lens.state.property.clone() else {
        return;
    };
    // The engine cannot filter an inferred date: a range on it, which only a
    // start word or a stray pick can set, is dropped.
    if property.is_inferred()
        && frame_filter
            .as_ref()
            .and_then(|f| f.dates.as_ref())
            .is_some_and(|r| r.property == property.property)
    {
        lens.refused = true;
        if let Some(f) = shell
            .route
            .workspace_mut()
            .get_mut(id)
            .and_then(|db| db.explore_mut().frame.filter.as_mut())
        {
            f.dates = None;
        }
        cx.notify();
        return;
    }
    let basis = Basis {
        snapshot,
        filter: lens_filter(frame_filter.as_ref(), &property),
    };
    if lens.state.rebase(basis.clone()) {
        cx.notify();
    }
    // Map shares this runner and cache but only needs the monthly counts.
    let next = if brush {
        lens.state.months_ask()
    } else {
        lens.state.next_ask()
    };
    let wanted = next.and_then(|ask| match ask.statement(&basis.filter) {
        Ok(compiled) => Some((ask, compiled, basis.clone())),
        Err(err) => {
            lens.state.fail(ask, filter_error_words(&err));
            cx.notify();
            None
        }
    });
    let runner = lens.runner.clone();
    if runner.read(cx).is_busy() {
        if lens.running != wanted {
            runner.update(cx, |r, cx| r.stop(cx));
        }
        return;
    }
    let Some((ask, compiled, basis)) = wanted else {
        return;
    };
    let Some(session) = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
    else {
        return;
    };
    let options = profile_run_options(&defaults);
    let statement = compiled.statement.clone();
    let params = compiled.params.clone();
    let started = runner.update(cx, |r, cx| {
        run_statement(r, session, statement, params, options, cx)
    });
    if started.is_ok()
        && let Some(tab) = shell.explore.get_mut(id)
    {
        tab.time.running = Some((ask, compiled, basis));
        cx.notify();
    }
}

/// A count ended: keep its rows, or why it failed, when it is still for the
/// lens's basis. A stopped count is asked for again by the next frame.
fn count_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let lens = &mut tab.time;
    let (state, result) = lens
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let Some((ask, _, basis)) = lens.running.take() else {
        return;
    };
    if lens.state.basis() != Some(&basis) {
        cx.notify();
        return;
    }
    take_count(&mut lens.state, ask, state, result);
    cx.notify();
}

/// Keep the result or failure with the count that produced it.
fn take_count(counts: &mut TimeLensState, ask: Ask, state: RunState, result: Option<ResultSet>) {
    match (state, result) {
        (RunState::Finished { .. }, Some(rows)) => counts.store(&ask, &rows.rows),
        (RunState::Failed(err), _) => counts.fail(ask, err.to_string()),
        (RunState::TimedOut { limit }, _) => counts.fail(
            ask,
            format!(
                "The count ran past the statement timeout ({} s).",
                limit.as_secs()
            ),
        ),
        _ => {}
    }
}

/// The Time lens of database `id`.
pub(super) fn render(
    shell: &Shell,
    id: DatabaseId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    cx.defer_in(window, move |shell, _, cx| {
        spark::ensure(shell, id, cx);
        ensure(shell, id, cx);
    });
    let theme = cx.theme().clone();
    let (Some(db), Some(tab)) = (shell.route().workspace().get(id), shell.explore.get(id)) else {
        return progress("Checking the data…");
    };
    let Some(profile) = profile_of(shell, id) else {
        return progress("Checking the data…");
    };
    let lens = &tab.time;
    let filter = db.explore().frame.filter.as_ref();
    let label = filter.map(|f| f.label.clone());
    let properties = lens_properties(&profile, label.as_deref());
    let selected = match (filter.and_then(|f| f.dates.as_ref()), &lens.state.property) {
        (Some(range), Some(p)) if filter.is_some_and(|f| f.uses_date(p)) => {
            selected_days(range, &p.property)
        }
        _ => None,
    };
    let selected = lens.dragging().or(selected);

    let bar = lens_bar(id, lens, &properties, &theme, cx);
    let body = match (&label, &lens.state.property) {
        (None, _) => EmptyState::new(Icon::Calendar, "Choose a label")
            .message(
                "The Time lens counts one label's nodes by a date. Choose a label in the \
                 filter bar, or a date property above.",
            )
            .into_any_element(),
        (Some(label), None) => {
            EmptyState::new(Icon::Calendar, format!("{label} has no date property"))
                .message(
                    "The Time lens needs a DATE or ZONED DATETIME property, a date stored as \
                     text or an integer year. Choose another label's date property above.",
                )
                .into_any_element()
        }
        (Some(_), Some(_)) => match lens.state.failure() {
            Some(why) => EmptyState::new(Icon::Warning, "The counts could not be read")
                .message(why.to_owned())
                .into_any_element(),
            None => time_body(id, lens, selected, &theme, cx),
        },
    };

    div()
        .id("explore-time")
        .debug_selector(|| "explore-time".into())
        .size_full()
        .flex()
        .flex_col()
        .child(bar)
        .child(
            // The body, and on the right the date picker (issue #44).
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("explore-time-body")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        // Sideways too: beside the panel a year can be wider
                        // than the body.
                        .overflow_scroll()
                        .p(px(16.))
                        .child(body),
                )
                .child(right_panel(shell, id, &theme, cx)),
        )
        .into_any_element()
}

/// The right panel: the date picker (issue #44), or for an inferred
/// property why there is none, and under it the sparkline (issue #336).
fn right_panel(
    shell: &Shell,
    id: DatabaseId,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let property = shell
        .time_lens(id)
        .and_then(|lens| lens.state.property.clone());
    let filter = shell.explore_frame(id).and_then(|f| f.filter.as_ref());
    let showing = property
        .as_ref()
        .is_some_and(|p| filter.is_some_and(|f| f.uses_date(p)));
    let spark = spark::spark_section(shell, id, theme);
    let inferred = property.as_ref().is_some_and(|p| p.is_inferred());
    if showing && !inferred && spark.is_none() {
        return super::dates::time_panel(shell, id, cx);
    }
    if !showing && spark.is_none() {
        return div().into_any_element();
    }
    let top: Option<AnyElement> = match (showing, inferred) {
        (true, false) => Some(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(super::dates::time_panel(shell, id, cx))
                .into_any_element(),
        ),
        (true, true) => Some(
            div()
                .debug_selector(|| "explore-time-no-picker".into())
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(SectionCaption::new("Date picker"))
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child(INFERRED_NO_PICKER),
                )
                .into_any_element(),
        ),
        _ => None,
    };
    let picker_shown = showing && !inferred;
    div()
        .id("explore-time-right")
        .flex_none()
        .w(px(300.))
        .h_full()
        .flex()
        .flex_col()
        .when(!picker_shown, |this| {
            this.gap(px(16.))
                .p(px(16.))
                .border_l_1()
                .border_color(theme.line)
                .overflow_y_scroll()
        })
        .children(top)
        .children(spark.map(|spark| {
            div()
                .when(picker_shown, |this| {
                    this.flex_none()
                        .p(px(16.))
                        .border_l_1()
                        .border_t_1()
                        .border_color(theme.line)
                })
                .child(spark)
        }))
        .into_any_element()
}

/// Above the chart of an inferred property: the note, what was cut, and the
/// values not read (issue #336). The note carries the info icon and the
/// warning colour, never colour alone.
fn inferred_callout(lens: &TimeLens, theme: &Theme) -> Option<AnyElement> {
    let property = lens.state.property.as_ref().filter(|p| p.is_inferred())?;
    let counts = lens.state.inferred();
    let (ink, ground, border) = inferred_colours(theme);
    let line = |selector: &'static str, words: String| {
        SMALL
            .apply(div())
            .debug_selector(move || selector.into())
            .text_color(theme.text)
            .child(words)
    };
    let refused = lens.refused.then(|| {
        line(
            "explore-time-inferred-refused",
            INFERRED_NO_SELECTION.to_owned(),
        )
    });
    let cut = counts
        .filter(|c| c.cut)
        .map(|_| line("explore-time-inferred-cut", INFERRED_CUT.to_owned()));
    let year = property
        .is_year()
        .then(|| line("explore-time-year-only", YEAR_ONLY.to_owned()));
    let unparsed = counts.filter(|c| c.unparsed.count > 0).map(|c| {
        div()
            .debug_selector(|| "explore-time-unparsed".into())
            .flex()
            .items_start()
            .gap(px(8.))
            .child(
                div()
                    .text_color(ink)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(
                SMALL
                    .apply(div())
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.text)
                    .child(unparsed_words(&c.unparsed)),
            )
    });
    Some(
        div()
            .debug_selector(|| "explore-time-inferred-note".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .mb(px(12.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(ground)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(div().text_color(ink).child(icon(Icon::Info).size(px(14.))))
                    .child(
                        BODY.apply(div())
                            .flex_1()
                            .min_w_0()
                            .text_color(theme.text)
                            .child(INFERRED_NOTE),
                    ),
            )
            .children(refused)
            .children(year)
            .children(cut)
            .children(unparsed)
            .into_any_element(),
    )
}

/// The inferred note's colours: its icons, its ground and its border.
pub fn inferred_colours(theme: &Theme) -> (gpui::Rgba, gpui::Rgba, gpui::Rgba) {
    (theme.warn, theme.raised, theme.line)
}

fn progress(words: &'static str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(InlineProgress::new("explore-time-progress", words))
        .into_any_element()
}

/// The gaps callout, the chart of the grain shown, and under it the months
/// of the whole range and the counts by weekday, each once its counts are
/// read.
fn time_body(
    id: DatabaseId,
    lens: &TimeLens,
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let callout = lens
        .state
        .months()
        .and_then(|months| gap::gap_callout(id, &gaps(months), theme, cx));
    let grain = grain_body(id, lens, selected, theme, cx);
    let months = match lens.state.months_failure() {
        Some(why) => Some(
            SMALL
                .apply(div())
                .debug_selector(|| "explore-time-months-failure".into())
                .flex()
                .gap(px(6.))
                .child(
                    div()
                        .text_color(theme.warn)
                        .child(icon(Icon::Warning).size(px(14.))),
                )
                .child(format!("Monthly counts and gaps are unavailable. {why}"))
                .into_any_element(),
        ),
        None => lens
            .state
            .months()
            .filter(|m| !m.is_empty())
            .map(|months| months::months_chart(id, months, lens.state.year_shown(), theme, cx)),
    };
    let weekdays = match (lens.state.grain, lens.state.days()) {
        (TimeGrain::Year, _) | (_, None) => None,
        (_, Some(days)) => Some(
            div()
                .debug_selector(|| "explore-time-weekdays".into())
                .child(section(
                    format!("By weekday in {}", days.year),
                    bars::weekday_bars(id, days, lens.first_weekday(), theme, cx),
                )),
        ),
    };
    div()
        .flex()
        .flex_col()
        .children(inferred_callout(lens, theme))
        .children(callout)
        .child(grain)
        .children(months.map(|chart| section("All months", chart)))
        .children(weekdays)
        .into_any_element()
}

/// A chart under the grain's, with its caption.
fn section(caption: impl Into<gpui::SharedString>, chart: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .mt(px(20.))
        .child(SectionCaption::new(caption))
        .child(chart)
        .into_any_element()
}

/// The heatmap or the bars for the grain shown, once its counts are read.
fn grain_body(
    id: DatabaseId,
    lens: &TimeLens,
    selected: Option<(Date, Date)>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let first = lens.first_weekday();
    match lens.state.grain {
        TimeGrain::Year => match lens.state.years() {
            Some(years) => bars::year_bars(id, years, selected, theme, cx),
            None => progress("Counting…"),
        },
        grain => match lens.state.days() {
            Some(days) => match grain {
                TimeGrain::Day => heatmap::heatmap(id, days, first, selected, theme, cx),
                TimeGrain::Week => bars::week_bars(id, days, first, selected, theme, cx),
                _ => bars::month_bars(id, days, selected, theme, cx),
            },
            None if lens.state.years().is_some_and(|y| y.is_empty()) => {
                let message = if lens.state.inferred().is_some() {
                    "None of the nodes the filter keeps has a value that reads as a date."
                } else {
                    "None of the nodes the filter keeps has a value for it."
                };
                EmptyState::new(Icon::Calendar, "No node has this property")
                    .message(message)
                    .into_any_element()
            }
            // An inferred property's years are read at once; a year with no
            // days kept (a span over the year cap) is empty.
            None if lens.state.inferred().is_some() => {
                EmptyState::new(Icon::Calendar, "No node in this year")
                    .message("None of the values read falls in the year shown.")
                    .into_any_element()
            }
            None => progress("Counting…"),
        },
    }
}

/// The lens bar: the year stepper, the property picker, the count of the
/// year shown and the grain.
fn lens_bar(
    id: DatabaseId,
    lens: &TimeLens,
    properties: &[TimeProperty],
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let year = lens.state.year_shown();
    let previous = lens.state.previous_year();
    let next = lens.state.next_year();
    let total = match lens.state.grain {
        TimeGrain::Year => lens
            .state
            .years()
            .map(|y| format!("{} in all", count_words(y.iter().map(|(_, c)| c).sum()))),
        _ => lens
            .state
            .days()
            .map(|d| format!("{} in {}", count_words(d.total()), d.year)),
    };
    let stepper = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .debug_selector(|| "explore-time-previous".into())
                .child(
                    Button::icon_only("explore-time-previous", Icon::ChevronLeft, "Previous year")
                        .disabled(previous.is_none() || lens.state.grain == TimeGrain::Year)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            if let Some(year) = previous {
                                shell.set_time_year(id, year, cx);
                            }
                        })),
                ),
        )
        .child(
            HEADING
                .apply(div())
                .debug_selector(|| "explore-time-year".into())
                .min_w(px(44.))
                .flex()
                .justify_center()
                .child(year.map_or_else(|| "–".to_owned(), |y| y.to_string())),
        )
        .child(
            div().debug_selector(|| "explore-time-next".into()).child(
                Button::icon_only("explore-time-next", Icon::ChevronRight, "Next year")
                    .disabled(next.is_none() || lens.state.grain == TimeGrain::Year)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(year) = next {
                            shell.set_time_year(id, year, cx);
                        }
                    })),
            ),
        );
    let kind = lens.state.property.as_ref().map(|p| p.kind.clone());
    let offered = |grain: TimeGrain| kind.as_ref().is_none_or(|k| grain_offered(k, grain));
    let grain = TimeGrain::ALL
        .into_iter()
        .fold(SegmentedControl::new("explore-time-grain"), |control, g| {
            control.option(Segment::new(g.title()).disabled(!offered(g)))
        })
        .selected(lens.state.grain.index())
        .on_select(cx.listener(move |shell, at: &usize, _, cx| {
            if let Some(grain) = TimeGrain::ALL.get(*at).copied() {
                shell.set_time_grain(id, grain, cx);
            }
        }));
    // An inferred property is marked in words with an icon, in the warning
    // colour, never by colour alone.
    let inferred = lens
        .state
        .property
        .as_ref()
        .filter(|p| p.is_inferred())
        .map(|_| {
            div()
                .debug_selector(|| "explore-time-inferred".into())
                .child(
                    Pill::new("explore-time-inferred", "Inferred")
                        .icon(Icon::Info)
                        .tone(PillTone::Warning),
                )
        });
    div()
        .debug_selector(|| "explore-time-bar".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .py(px(8.))
        .border_b_1()
        .border_color(theme.line)
        .child(stepper)
        .child(property_picker(id, lens, properties, theme, cx))
        .children(inferred)
        .child(div().flex_1())
        .children(total.map(|words| {
            MONO.apply(div())
                .debug_selector(|| "explore-time-total".into())
                .text_color(theme.muted)
                .child(words)
        }))
        .child(
            div()
                .debug_selector(|| "explore-time-grain".into())
                .child(grain),
        )
        .into_any_element()
}

/// The property pill and, while open, every date property the profiler
/// found, the filter's label first.
fn property_picker(
    id: DatabaseId,
    lens: &TimeLens,
    properties: &[TimeProperty],
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let chosen = lens.state.property.as_ref();
    let text = chosen.map_or_else(
        || CHOOSE_PROPERTY.to_owned(),
        |p| format!("{} · {}", p.name(), p.kind_words()),
    );
    let rows: Vec<AnyElement> = properties
        .iter()
        .enumerate()
        .map(|(at, p)| {
            let pick = p.clone();
            let name = if p.is_inferred() {
                format!("{} · {}", p.name(), p.kind_words())
            } else {
                p.name()
            };
            ListRow::new(("explore-time-property", at), name)
                .icon(Icon::Calendar)
                .selected(chosen == Some(p))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.set_time_property(id, pick.clone(), cx);
                }))
                .into_any_element()
        })
        .collect();
    let empty = properties.is_empty().then(|| {
        SMALL
            .apply(div())
            .text_color(theme.muted)
            .child("No label has a date, a date stored as text or a year.")
    });
    let entity = cx.entity().downgrade();
    div()
        .debug_selector(|| "explore-time-property".into())
        .child(
            Popover::new("explore-time-property", lens.picker_open)
                .trigger(
                    Pill::new("explore-time-property-pill", text)
                        .icon(Icon::Calendar)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.toggle_time_picker(id, cx);
                        })),
                )
                .content(
                    popover_panel(theme)
                        .id("explore-time-property-list")
                        .debug_selector(|| "explore-time-property-list".into())
                        .w(px(280.))
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .gap(px(4.))
                        .child(SectionCaption::new("Date property"))
                        .children(rows)
                        .children(empty),
                )
                .on_dismiss(move |_, cx| {
                    entity
                        .update(cx, |shell, cx| shell.close_time_picker(id, cx))
                        .ok();
                }),
        )
        .into_any_element()
}

/// A small legend swatch.
fn swatch(colour: gpui::Rgba) -> impl IntoElement {
    div().size(px(11.)).rounded(px(2.)).bg(colour)
}

/// The legend of the amounts scale, from fewer to more.
fn legend(theme: &Theme, extra: impl IntoElement) -> AnyElement {
    MONO.apply(div())
        .debug_selector(|| "explore-time-legend".into())
        .flex()
        .items_center()
        .gap(px(4.))
        .mt(px(8.))
        .text_color(theme.muted)
        .child("fewer")
        .child(swatch(theme.h0))
        .children((0..4).map(|band| swatch(heatmap::band_colour(theme, band))))
        .child("more")
        .child(div().ml(px(12.)).child(extra))
        .into_any_element()
}

/// What the Time lens does, for its controls, the start words and the tests.
impl Shell {
    /// The Time lens of `id`, once its Explore tab exists.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn time_lens(&self, id: DatabaseId) -> Option<&TimeLens> {
        self.explore.get(id).map(|tab| &tab.time)
    }

    fn time_lens_mut(&mut self, id: DatabaseId) -> Option<&mut TimeLens> {
        self.explore.get_mut(id).map(|tab| &mut tab.time)
    }

    /// A real date on the brush's path keeps the place label. Otherwise
    /// the label follows the property as it does with the label pill.
    pub(crate) fn set_time_property(
        &mut self,
        id: DatabaseId,
        property: TimeProperty,
        cx: &mut Context<Self>,
    ) {
        // Another real date on the same path keeps the place and all
        // non-date conditions. An unrelated label starts a new filter.
        let filter = self.explore_frame_mut(id).and_then(|f| f.filter.as_mut());
        if let Some(f) = filter
            && let Some(path) = &mut f.date_path
            && !property.is_inferred()
            && path.date.label == property.label
        {
            if path.date != property {
                path.date = property.clone();
                f.dates = None;
            }
        } else {
            self.set_explore_label(id, &property.label, cx);
            if let Some(f) = self.explore_frame_mut(id).and_then(|f| f.filter.as_mut())
                && f.date_path.take().is_some()
            {
                f.dates = None;
            }
        }
        if let Some(lens) = self.time_lens_mut(id) {
            lens.state.set_property(property);
            lens.picker_open = false;
            lens.refused = false;
        }
        cx.notify();
    }

    /// Shows the property named `Label.property`, from the type profile.
    pub(crate) fn set_time_property_named(
        &mut self,
        id: DatabaseId,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let profile = profile_of(self, id).ok_or("the data has not been checked yet")?;
        let property = lens_properties(&profile, None)
            .into_iter()
            .find(|p| p.name() == name)
            .ok_or("no label has that date property")?;
        self.set_time_property(id, property, cx);
        Ok(())
    }

    /// What the Time lens shows, in words, once its counts are read: the
    /// year, its count and the busiest day, or why the counts failed.
    pub(crate) fn time_status_words(&self, id: DatabaseId) -> Option<String> {
        let lens = self.time_lens(id)?;
        if let Some(why) = lens.state.failure() {
            return Some(why.to_owned());
        }
        let days = lens.state.days()?;
        let property = lens.state.property.as_ref()?;
        Some(format!(
            "{} in {}: {}; {}",
            property.name(),
            days.year,
            count_words(days.total()),
            busiest_words(days)
        ))
    }

    /// Shows `year`.
    pub(crate) fn set_time_year(&mut self, id: DatabaseId, year: i32, cx: &mut Context<Self>) {
        if let Some(lens) = self.time_lens_mut(id) {
            lens.state.year = Some(year);
        }
        cx.notify();
    }

    /// Groups by `grain`.
    pub(crate) fn set_time_grain(
        &mut self,
        id: DatabaseId,
        grain: TimeGrain,
        cx: &mut Context<Self>,
    ) {
        if let Some(lens) = self.time_lens_mut(id) {
            // Integer years have no day: only the Year grain.
            let offered = lens
                .state
                .property
                .as_ref()
                .is_none_or(|p| grain_offered(&p.kind, grain));
            if offered {
                lens.state.grain = grain;
            }
        }
        cx.notify();
    }

    /// Uses `first` as the week start instead of the system's, for the tests.
    #[cfg(test)]
    pub(crate) fn set_time_first_weekday(
        &mut self,
        id: DatabaseId,
        first: Weekday,
        cx: &mut Context<Self>,
    ) {
        if let Some(lens) = self.time_lens_mut(id) {
            lens.first = Some(first);
        }
        cx.notify();
    }

    /// Selects the days `from` to `to` (in either order): sets the shared
    /// date filter on the property shown to that half-open range.
    pub(crate) fn time_select_days(
        &mut self,
        id: DatabaseId,
        from: Date,
        to: Date,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let property = self
            .time_lens(id)
            .and_then(|lens| lens.state.property.clone())
            .ok_or("the Time lens shows no date property")?;
        if property.is_inferred() {
            // The engine cannot filter an inferred date: the note says so.
            if let Some(lens) = self.time_lens_mut(id) {
                lens.refused = true;
            }
            cx.notify();
            return Err("inferred dates cannot be filtered in the engine");
        }
        self.select_date_range(id, &property, span(from, to), cx)
    }

    /// A press on a day starts a drag there.
    /// On an inferred property nothing is dragged: the note says why.
    pub(crate) fn time_begin_drag(&mut self, id: DatabaseId, day: Date, cx: &mut Context<Self>) {
        if let Some(lens) = self.time_lens_mut(id) {
            if lens
                .state
                .property
                .as_ref()
                .is_some_and(|p| p.is_inferred())
            {
                lens.refused = true;
            } else {
                lens.drag = Some((day, day));
            }
        }
        cx.notify();
    }

    /// The pointer moved over a day while pressed.
    pub(crate) fn time_extend_drag(&mut self, id: DatabaseId, day: Date, cx: &mut Context<Self>) {
        if let Some(lens) = self.time_lens_mut(id)
            && let Some((_, end)) = &mut lens.drag
            && *end != day
        {
            *end = day;
            cx.notify();
        }
    }

    /// The press ended: the days dragged across, or the one pressed, become
    /// the shared date filter.
    pub(crate) fn time_finish_drag(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some((from, to)) = self.time_lens_mut(id).and_then(|lens| lens.drag.take()) else {
            return;
        };
        if let Err(why) = self.time_select_days(id, from, to, cx) {
            log::warn!("explore: the days were not selected: {why}");
        }
        cx.notify();
    }

    pub(crate) fn toggle_time_picker(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(lens) = self.time_lens_mut(id) {
            lens.picker_open = !lens.picker_open;
        }
        cx.notify();
    }

    pub(crate) fn close_time_picker(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(lens) = self.time_lens_mut(id) {
            lens.picker_open = false;
        }
        cx.notify();
    }

    /// The thin periods of the property shown, longest first, once its
    /// months are read; `None` before.
    pub(crate) fn time_gaps(&self, id: DatabaseId) -> Option<Vec<Gap>> {
        Some(gaps(self.time_lens(id)?.state.months()?))
    }

    /// What the callout's Show does: shows the first gap's year at the
    /// Month grain, leaving the shared filter as it is (provisional).
    /// Returns the callout's words, or `None` when there is no gap.
    pub(crate) fn time_show_gap(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let gap = self.time_gaps(id)?.into_iter().next()?;
        self.set_time_year(id, gap.first.0, cx);
        self.set_time_grain(id, TimeGrain::Month, cx);
        Some(gap_words(&gap))
    }

    /// What a click on a month of the all-months chart does: shows its year
    /// and selects its days.
    pub(crate) fn time_show_month(
        &mut self,
        id: DatabaseId,
        month: MonthCount,
        cx: &mut Context<Self>,
    ) {
        self.set_time_year(id, month.year, cx);
        if let Err(why) = self.time_select_days(id, month.first_day(), month.last_day(), cx) {
            log::warn!("explore: the month was not selected: {why}");
        }
    }
}

#[cfg(test)]
mod tests;
