//! The date picker (issue #44, ADR-0026): a month grid with a stepper, the
//! Day, Week, Month and Range modes, and days shaded by how many nodes fall
//! on them.
//!
//! ```ignore
//! let picker = cx.new(|cx| DatePicker::new("dates", today, Weekday::Monday, cx));
//! cx.subscribe(&picker, |this, _, event: &DatePickerEvent, cx| match event {
//!     DatePickerEvent::Chosen((from, to)) => { /* from inclusive, to exclusive */ }
//!     DatePickerEvent::MonthShown(year, _) => { /* read that year's counts, then */ }
//! });
//! picker.update(cx, |p, cx| p.set_counts(Some(counts), cx));
//! ```
//!
//! The layout and every rule are in the core
//! ([`relatitor_core::explore::calendar`]): the grid of six weeks from the
//! system's week start, the band of each day, what a select chooses and the
//! half-open range it gives. This draws them and maps the keys.
//!
//! - A day with nodes is filled with its band of the amounts scale, `h1` to
//!   `h4`, as the Time lens's heatmap is (ADR-0018). Its number is drawn in
//!   `text` on `h1` and `h2`, in `on-h3` on `h3` and in `on-h4` on `h4`
//!   ([`cell_look`]).
//! - A day with no nodes has no fill, a hairline outline (`line`) and its
//!   number in `muted`, so it differs from a day with nodes in both themes,
//!   by more than colour.
//! - The days chosen take the selection treatment, the selection ring with
//!   its halo (on a day with no nodes, the ring alone, so it stays unfilled); the cursor takes the focus ring while the picker has the
//!   focus. Days of the months either side are drawn at half strength.
//!
//! Keys, in the [`CONTEXT`] key context only (ADR-0010): the arrows move the
//! cursor a day or a week, Shift and an arrow extend a range from the cursor,
//! Enter selects, Page Up and Page Down step the month. The mode segments and
//! the stepper are tab stops; Enter or Space picks them. The picker emits
//! [`DatePickerEvent::Chosen`] with a half-open range, and
//! [`DatePickerEvent::MonthShown`] when it shows another month, so its owner
//! can read that year's counts and pass them with [`DatePicker::set_counts`].
//!
//! The summary under the grid is the owner's: it draws it below the picker.

use std::sync::Arc;

use gpui::{
    App, BoxShadow, Context, EventEmitter, FocusHandle, Focusable, KeyBinding, MouseButton,
    MouseDownEvent, Rgba, Window, actions, div, point, prelude::*, px,
};
use relatitor_core::explore::calendar::{
    MonthGrid, PickMode, PickerState, busiest_count, mode_of, month_grid, month_title,
    weekday_initials,
};
use relatitor_core::explore::time::{DayCounts, Weekday, cell_words, weekday_order};
use relatitor_core::result::Date;

use crate::icons::Icon;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{BODY, CAPTION, SMALL};
use crate::ui::button::Button;
use crate::ui::interaction::focus_ring;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::tooltip::Tooltip;

actions!(
    date_picker,
    [
        /// Move the cursor to the day before.
        Left,
        /// Move the cursor to the day after.
        Right,
        /// Move the cursor a week back.
        Up,
        /// Move the cursor a week on.
        Down,
        /// Extend the range to the day before.
        ExtendLeft,
        /// Extend the range to the day after.
        ExtendRight,
        /// Extend the range a week back.
        ExtendUp,
        /// Extend the range a week on.
        ExtendDown,
        /// Select at the cursor.
        Choose,
        /// Show the month before.
        PreviousMonth,
        /// Show the month after.
        NextMonth,
    ]
);

/// The picker's key context.
pub const CONTEXT: &str = "DatePicker";

/// The picker's keys, in its context (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    vec![
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-left", ExtendLeft, context),
        KeyBinding::new("shift-right", ExtendRight, context),
        KeyBinding::new("shift-up", ExtendUp, context),
        KeyBinding::new("shift-down", ExtendDown, context),
        KeyBinding::new("enter", Choose, context),
        KeyBinding::new("pageup", PreviousMonth, context),
        KeyBinding::new("pagedown", NextMonth, context),
    ]
}

/// The width of a day's cell, in pixels.
pub const CELL_WIDTH: f32 = 34.;
/// The height of a day's cell.
pub const CELL_HEIGHT: f32 = 28.;
/// The space between cells.
pub const CELL_GAP: f32 = 3.;

/// What the picker tells its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatePickerEvent {
    /// Days were chosen: from inclusive, to exclusive.
    Chosen((Date, Date)),
    /// Another month is shown: its year and month.
    MonthShown(i32, u8),
}

/// How one day's cell is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellLook {
    /// The band's colour; `None` for a day with no nodes.
    pub fill: Option<Rgba>,
    /// The colour of the day's number.
    pub ink: Rgba,
    /// The hairline around a day with no nodes.
    pub outline: Option<Rgba>,
}

/// The colour of band `band` (0 to 3) of the amounts scale: `h1` to `h4`.
pub fn band_fill(theme: &Theme, band: u8) -> Rgba {
    match band {
        0 => theme.h1,
        1 => theme.h2,
        2 => theme.h3,
        _ => theme.h4,
    }
}

/// The ink of a day's number on band `band`: `text` on `h1` and `h2`, the
/// scale's own inks on `h3` and `h4`.
pub fn band_ink(theme: &Theme, band: u8) -> Rgba {
    match band {
        0 | 1 => theme.text,
        2 => theme.on_h3,
        _ => theme.on_h4,
    }
}

/// How a day with `band` is drawn: filled and inked by its band, or, with no
/// nodes, unfilled, outlined and muted.
pub fn cell_look(theme: &Theme, band: Option<u8>) -> CellLook {
    match band {
        Some(b) => CellLook {
            fill: Some(band_fill(theme, b)),
            ink: band_ink(theme, b),
            outline: None,
        },
        None => CellLook {
            fill: None,
            ink: theme.muted,
            outline: Some(theme.line),
        },
    }
}

/// The selection ring's halo: the yellow band in the light theme.
fn selection_halo(theme: &Theme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: theme.select_halo.into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: false,
    }]
}

/// A month grid with a stepper and modes, shaded by day counts.
pub struct DatePicker {
    /// The prefix of every id and selector, so two pickers can be drawn at
    /// once.
    name: &'static str,
    state: PickerState,
    day_only: bool,
    counts: Option<Arc<DayCounts>>,
    /// The busiest day of the counts: the top of the scale.
    max: u64,
    focus: FocusHandle,
}

impl EventEmitter<DatePickerEvent> for DatePicker {}

impl Focusable for DatePicker {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DatePicker {
    /// A picker named `name` on `cursor`'s month, weeks from `first`.
    pub fn new(name: &'static str, cursor: Date, first: Weekday, cx: &mut Context<Self>) -> Self {
        Self {
            name,
            state: PickerState::new(cursor, first),
            day_only: false,
            counts: None,
            max: 0,
            focus: cx.focus_handle(),
        }
    }

    /// Single dates, such as the inspector's property editor, cannot accept ranges.
    pub fn day_only(mut self) -> Self {
        self.day_only = true;
        self
    }

    pub fn state(&self) -> &PickerState {
        &self.state
    }

    /// The day counts that shade the grid: one year's.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn counts(&self) -> Option<&Arc<DayCounts>> {
        self.counts.as_ref()
    }

    /// Shades the grid with `counts`, scaled to their busiest day.
    pub fn set_counts(&mut self, counts: Option<Arc<DayCounts>>, cx: &mut Context<Self>) {
        let same = match (&self.counts, &counts) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.max = counts.as_deref().map_or(0, busiest_count);
        self.counts = counts;
        cx.notify();
    }

    /// Starts weeks on `first`.
    pub fn set_first(&mut self, first: Weekday, cx: &mut Context<Self>) {
        if self.state.first != first {
            self.state.first = first;
            cx.notify();
        }
    }

    pub fn set_mode(&mut self, mode: PickMode, cx: &mut Context<Self>) {
        self.state.set_mode(mode);
        cx.notify();
    }

    /// Draws `chosen`, from the shared filter, as the days chosen, in the
    /// mode that makes them, or clears them. The cursor and the month shown
    /// stay; it emits nothing. Days already drawn as chosen are left alone,
    /// so the mode in use is kept, and so is a range being chosen (an anchor
    /// is set) until it is set or dropped.
    pub fn show(&mut self, chosen: Option<(Date, Date)>, cx: &mut Context<Self>) {
        if self.state.chosen == chosen || self.state.anchor.is_some() {
            return;
        }
        self.state.chosen = chosen;
        self.state.anchor = None;
        if let Some(chosen) = chosen {
            self.state.mode = mode_of(chosen, self.state.first);
        }
        cx.notify();
    }

    /// Reveal an explicit chart selection without taking focus or emitting
    /// a second choice. The owner still needs to know about a new month.
    pub fn reveal(&mut self, chosen: (Date, Date), active: Date, cx: &mut Context<Self>) {
        self.apply(
            |s| {
                s.reveal(chosen, active);
                None
            },
            cx,
        );
    }

    /// Puts the cursor on `day` and shows its month, telling the owner when
    /// the month changed.
    pub fn move_to(&mut self, day: Date, cx: &mut Context<Self>) {
        self.apply(
            |s| {
                s.move_to(day);
                None
            },
            cx,
        );
    }

    /// The grid of the month shown.
    pub fn grid(&self) -> MonthGrid {
        let (year, month) = self.state.shown;
        month_grid(
            year,
            month,
            self.state.first,
            self.counts.as_deref(),
            self.max,
        )
    }

    /// Changes the state with `change`, then tells the owner what changed:
    /// the month shown and the days chosen.
    fn apply(
        &mut self,
        change: impl FnOnce(&mut PickerState) -> Option<(Date, Date)>,
        cx: &mut Context<Self>,
    ) {
        let shown = self.state.shown;
        let chosen = change(&mut self.state);
        if self.state.shown != shown {
            let (year, month) = self.state.shown;
            cx.emit(DatePickerEvent::MonthShown(year, month));
        }
        if let Some(chosen) = chosen {
            cx.emit(DatePickerEvent::Chosen(chosen));
        }
        cx.notify();
    }

    /// Selects at the cursor, as Enter does.
    pub fn choose(&mut self, cx: &mut Context<Self>) {
        self.apply(PickerState::select, cx);
    }

    /// Moves the cursor `days` days, as the arrows do.
    pub fn move_by(&mut self, days: i64, cx: &mut Context<Self>) {
        self.apply(
            |s| {
                s.move_by(days);
                None
            },
            cx,
        );
    }

    /// Extends the range `days` days, as Shift and an arrow do.
    pub fn extend_by(&mut self, days: i64, cx: &mut Context<Self>) {
        if self.day_only {
            self.move_by(days, cx);
            return;
        }
        self.apply(
            |s| {
                s.extend_by(days);
                None
            },
            cx,
        );
    }

    /// Shows the month `n` months on, as the stepper and Page Up and Page
    /// Down do.
    pub fn step_month(&mut self, n: i32, cx: &mut Context<Self>) {
        self.apply(
            |s| {
                s.step_month(n);
                None
            },
            cx,
        );
    }

    /// Selects `day`, as a click on it does.
    pub fn click(&mut self, day: Date, cx: &mut Context<Self>) {
        self.apply(|s| s.click(day), cx);
    }

    /// The debug selector of a day's cell: `<name>-day-2024-03-01`.
    pub fn day_selector(name: &str, day: Date) -> String {
        format!("{name}-day-{day}")
    }

    /// The selector of the mark inside a day with no nodes:
    /// `<name>-empty-2024-03-01`.
    pub fn empty_selector(name: &str, day: Date) -> String {
        format!("{name}-empty-{day}")
    }

    /// The selector of the mark inside a chosen day:
    /// `<name>-chosen-2024-03-01`.
    pub fn chosen_selector(name: &str, day: Date) -> String {
        format!("{name}-chosen-{day}")
    }

    /// The selector of the mark inside the cursor's day:
    /// `<name>-cursor-2024-03-01`.
    pub fn cursor_selector(name: &str, day: Date) -> String {
        format!("{name}-cursor-{day}")
    }

    /// Whether `day` is drawn as chosen: inside the days chosen, or the
    /// anchor of a range being chosen.
    fn is_chosen(&self, day: Date) -> bool {
        self.state.anchor == Some(day)
            || self
                .state
                .chosen
                .is_some_and(|(from, to)| from <= day && day < to)
    }

    fn header(&self, theme: &Theme, cx: &mut Context<Self>) -> gpui::AnyElement {
        let name = self.name;
        let (year, month) = self.state.shown;
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .debug_selector(move || format!("{name}-previous"))
                    .child(
                        Button::icon_only(
                            format!("{name}-previous"),
                            Icon::ChevronLeft,
                            "Previous month",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.step_month(-1, cx))),
                    ),
            )
            .child(
                BODY.apply(div())
                    .debug_selector(move || format!("{name}-month"))
                    .text_color(theme.text)
                    .child(month_title(year, month)),
            )
            .child(
                div().debug_selector(move || format!("{name}-next")).child(
                    Button::icon_only(format!("{name}-next"), Icon::ChevronRight, "Next month")
                        .on_click(cx.listener(|this, _, _, cx| this.step_month(1, cx))),
                ),
            )
            .into_any_element()
    }

    fn modes(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let name = self.name;
        let control = PickMode::ALL.into_iter().fold(
            SegmentedControl::new(format!("{name}-mode")),
            |control, mode| control.option(Segment::new(mode.title())),
        );
        div()
            .debug_selector(move || format!("{name}-mode"))
            .child(
                control
                    .selected(self.state.mode.index())
                    .on_select(cx.listener(|this, at: &usize, _, cx| {
                        if let Some(mode) = PickMode::ALL.get(*at).copied() {
                            this.set_mode(mode, cx);
                        }
                    })),
            )
            .into_any_element()
    }

    fn day(
        &self,
        cell: relatitor_core::explore::calendar::GridCell,
        focused: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let name = self.name;
        let day = cell.date;
        let look = cell_look(theme, cell.band);
        let chosen = self.is_chosen(day);
        let cursor = focused && self.state.cursor == day;
        let index = usize::from(cell.row) * 7 + usize::from(cell.column);
        let selector = Self::day_selector(name, day);
        let mut shadows = Vec::new();
        // The halo is drawn outside a filled day only: under a day with no
        // fill it would show through as a fill of its own.
        if chosen && look.fill.is_some() {
            shadows.extend(selection_halo(theme));
        }
        if cursor {
            shadows.extend(focus_ring(theme));
        }
        let tooltip = cell_words(&relatitor_core::explore::time::HeatCell {
            date: day,
            row: cell.row,
            column: cell.column,
            count: cell.count,
            band: cell.band,
        });
        SMALL
            .apply(div())
            .id((name, index))
            .relative()
            .debug_selector(move || selector.clone())
            .w(px(CELL_WIDTH))
            .h(px(CELL_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .text_color(look.ink)
            .when_some(look.fill, |this, fill| this.bg(fill))
            .when_some(look.outline, |this, line| {
                this.border_1().border_color(line)
            })
            .when(cell.band.is_some_and(|b| b >= 2), |this| {
                this.font_weight(gpui::FontWeight::SEMIBOLD)
            })
            .when(!cell.in_month, |this| this.opacity(0.5))
            .when(chosen, |this| this.border_2().border_color(theme.select))
            .when(!shadows.is_empty(), |this| this.shadow(shadows))
            .child(day.day.to_string())
            .when(cell.band.is_none(), |this| {
                let mark = Self::empty_selector(name, day);
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .debug_selector(move || mark),
                )
            })
            .when(chosen, |this| {
                let mark = Self::chosen_selector(name, day);
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .debug_selector(move || mark),
                )
            })
            .when(cursor, |this| {
                let mark = Self::cursor_selector(name, day);
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .debug_selector(move || mark),
                )
            })
            .tooltip(Tooltip::text(tooltip, None))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.click(day, cx)))
            .into_any_element()
    }
}

impl Render for DatePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let name = self.name;
        let focused = self.focus.is_focused(window);
        let grid = self.grid();
        let initials = weekday_order(self.state.first).map(weekday_initials);
        let header = self.header(&theme, cx);
        let modes = self.modes(cx);
        let mut weeks: Vec<gpui::AnyElement> = Vec::new();
        for week in grid.cells.chunks(7) {
            let mut days = Vec::with_capacity(7);
            for cell in week {
                days.push(self.day(*cell, focused, &theme, cx));
            }
            weeks.push(
                div()
                    .flex()
                    .gap(px(CELL_GAP))
                    .children(days)
                    .into_any_element(),
            );
        }
        div()
            .id(name)
            .debug_selector(move || name.into())
            .track_focus(&self.focus.clone().tab_stop(true).tab_index(0))
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &Left, _, cx| this.move_by(-1, cx)))
            .on_action(cx.listener(|this, _: &Right, _, cx| this.move_by(1, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.move_by(-7, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.move_by(7, cx)))
            .on_action(cx.listener(|this, _: &ExtendLeft, _, cx| this.extend_by(-1, cx)))
            .on_action(cx.listener(|this, _: &ExtendRight, _, cx| this.extend_by(1, cx)))
            .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.extend_by(-7, cx)))
            .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.extend_by(7, cx)))
            .on_action(cx.listener(|this, _: &Choose, _, cx| this.choose(cx)))
            .on_action(cx.listener(|this, _: &PreviousMonth, _, cx| this.step_month(-1, cx)))
            .on_action(cx.listener(|this, _: &NextMonth, _, cx| this.step_month(1, cx)))
            .flex()
            .flex_col()
            .gap(px(8.))
            .w(px(7. * CELL_WIDTH + 6. * CELL_GAP))
            .child(header)
            .when(!self.day_only, |this| this.child(modes))
            .child(
                CAPTION
                    .apply(div())
                    .flex()
                    .gap(px(CELL_GAP))
                    .text_color(theme.muted)
                    .children(initials.into_iter().map(|initials| {
                        div()
                            .w(px(CELL_WIDTH))
                            .flex()
                            .justify_center()
                            .child(initials)
                    })),
            )
            .child(
                div()
                    .debug_selector(move || format!("{name}-grid"))
                    .flex()
                    .flex_col()
                    .gap(px(CELL_GAP))
                    .children(weeks),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use relatitor_core::settings::ThemeChoice;

    use crate::theme;

    fn d(year: i64, month: u8, day: u8) -> Date {
        Date { year, month, day }
    }

    fn counts() -> Arc<DayCounts> {
        Arc::new(DayCounts {
            year: 2024,
            by_day: [(d(2024, 3, 1), 1), (d(2024, 3, 5), 4), (d(2024, 3, 9), 8)]
                .into_iter()
                .collect(),
        })
    }

    /// A window holding one picker, with its keys bound, on 13 March 2024.
    struct Host {
        picker: Entity<DatePicker>,
        events: Vec<DatePickerEvent>,
        _subscription: gpui::Subscription,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.picker.clone())
        }
    }

    fn open(
        choice: ThemeChoice,
        cx: &mut TestAppContext,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        cx.update(|cx| {
            theme::init_for_tests(choice, cx);
            crate::ui::init(cx);
        });
        let (host, cx) = cx.add_window_view(|_, cx| {
            let picker =
                cx.new(|cx| DatePicker::new("picker", d(2024, 3, 13), Weekday::Monday, cx));
            let subscription = cx.subscribe(&picker, |host: &mut Host, _, event, _| {
                host.events.push(*event);
            });
            Host {
                picker,
                events: Vec::new(),
                _subscription: subscription,
            }
        });
        let picker = host.read_with(cx, |h, _| h.picker.clone());
        picker.update(cx, |p, cx| p.set_counts(Some(counts()), cx));
        cx.update(|window, cx| {
            let focus = picker.read(cx).focus.clone();
            window.focus(&focus, cx);
        });
        cx.run_until_parked();
        (host, cx)
    }

    fn cursor(host: &Entity<Host>, cx: &mut VisualTestContext) -> Date {
        host.read_with(cx, |h, cx| h.picker.read(cx).state().cursor)
    }

    fn events(host: &Entity<Host>, cx: &mut VisualTestContext) -> Vec<DatePickerEvent> {
        host.update(cx, |h, _| std::mem::take(&mut h.events))
    }

    #[test]
    fn plain_keys_are_bound_only_in_the_pickers_context() {
        let bindings = key_bindings();
        assert_eq!(bindings.len(), 11);
        for binding in &bindings {
            let context = binding
                .predicate()
                .map(|p| p.to_string())
                .unwrap_or_default();
            assert_eq!(context, CONTEXT);
        }
    }

    #[test]
    fn days_without_nodes_look_different_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            let empty = cell_look(&theme, None);
            assert_eq!(empty.fill, None);
            assert_eq!(empty.outline, Some(theme.line));
            assert_eq!(empty.ink, theme.muted);
            for band in 0..4 {
                let full = cell_look(&theme, Some(band));
                assert!(full.fill.is_some(), "{:?}", theme.appearance);
                assert_eq!(full.outline, None);
                assert_ne!(full.fill, Some(theme.h0));
                assert_ne!(full.ink, theme.muted);
            }
            assert_eq!(cell_look(&theme, Some(3)).fill, Some(theme.h4));
            assert_eq!(cell_look(&theme, Some(2)).ink, theme.on_h3);
            assert_eq!(cell_look(&theme, Some(0)).ink, theme.text);
        }
    }

    #[gpui::test]
    fn the_keys_move_choose_and_extend_with_half_open_ranges(cx: &mut TestAppContext) {
        let (host, cx) = open(ThemeChoice::Dark, cx);
        cx.simulate_keystrokes("right");
        assert_eq!(cursor(&host, cx), d(2024, 3, 14));
        cx.simulate_keystrokes("down");
        assert_eq!(cursor(&host, cx), d(2024, 3, 21));
        cx.simulate_keystrokes("up up left");
        assert_eq!(cursor(&host, cx), d(2024, 3, 6));
        assert!(events(&host, cx).is_empty());
        cx.simulate_keystrokes("enter");
        assert_eq!(
            events(&host, cx),
            [DatePickerEvent::Chosen((d(2024, 3, 6), d(2024, 3, 7)))]
        );
        // Shift extends, then Enter sets the range.
        cx.simulate_keystrokes("shift-right shift-right shift-down");
        let state = host.read_with(cx, |h, cx| h.picker.read(cx).state().clone());
        assert_eq!(state.mode, PickMode::Range);
        assert_eq!(state.range(), Some((d(2024, 3, 6), d(2024, 3, 16))));
        assert!(events(&host, cx).is_empty());
        cx.simulate_keystrokes("enter");
        assert_eq!(
            events(&host, cx),
            [DatePickerEvent::Chosen((d(2024, 3, 6), d(2024, 3, 16)))]
        );
        // Page Down shows the next month and says so.
        cx.simulate_keystrokes("pagedown");
        assert_eq!(events(&host, cx), [DatePickerEvent::MonthShown(2024, 4)]);
        assert!(cx.debug_bounds("picker-day-2024-04-30").is_some());
        // Crossing the year end by the arrows.
        cx.simulate_keystrokes("pageup pageup pageup");
        assert_eq!(
            host.read_with(cx, |h, cx| h.picker.read(cx).state().shown),
            (2024, 1)
        );
        events(&host, cx);
        let day = cursor(&host, cx);
        for _ in 0..day.day {
            cx.simulate_keystrokes("left");
        }
        assert_eq!(cursor(&host, cx), d(2023, 12, 31));
        assert_eq!(events(&host, cx), [DatePickerEvent::MonthShown(2023, 12)]);
    }

    #[gpui::test]
    fn the_month_and_week_modes_choose_whole_periods(cx: &mut TestAppContext) {
        let (host, cx) = open(ThemeChoice::Light, cx);
        let picker = host.read_with(cx, |h, _| h.picker.clone());
        picker.update(cx, |p, cx| p.set_mode(PickMode::Week, cx));
        cx.simulate_keystrokes("enter");
        assert_eq!(
            events(&host, cx),
            [DatePickerEvent::Chosen((d(2024, 3, 11), d(2024, 3, 18)))]
        );
        picker.update(cx, |p, cx| p.set_mode(PickMode::Month, cx));
        cx.simulate_keystrokes("enter");
        assert_eq!(
            events(&host, cx),
            [DatePickerEvent::Chosen((d(2024, 3, 1), d(2024, 4, 1)))]
        );
        cx.run_until_parked();
        assert!(cx.debug_bounds("picker-chosen-2024-03-31").is_some());
        assert!(cx.debug_bounds("picker-chosen-2024-04-01").is_none());
    }

    #[gpui::test]
    fn days_without_nodes_are_drawn_unfilled_and_a_click_chooses(cx: &mut TestAppContext) {
        let (host, cx) = open(ThemeChoice::Dark, cx);
        // 1, 5 and 9 March hold nodes; the other days are drawn empty.
        for day in [1, 5, 9] {
            let empty = DatePicker::empty_selector("picker", d(2024, 3, day));
            assert!(cx.debug_bounds(Box::leak(empty.into_boxed_str())).is_none());
        }
        for day in [2, 13, 31] {
            let empty = DatePicker::empty_selector("picker", d(2024, 3, day));
            assert!(cx.debug_bounds(Box::leak(empty.into_boxed_str())).is_some());
        }
        // The cursor shows while the picker has the focus.
        assert!(cx.debug_bounds("picker-cursor-2024-03-13").is_some());
        let at = cx
            .debug_bounds("picker-day-2024-03-05")
            .expect("the day is drawn")
            .center();
        cx.simulate_click(at, gpui::Modifiers::none());
        assert_eq!(
            events(&host, cx),
            [DatePickerEvent::Chosen((d(2024, 3, 5), d(2024, 3, 6)))]
        );
        // The mode segments and the stepper answer the pointer.
        let next = cx.debug_bounds("picker-next").unwrap().center();
        cx.simulate_click(next, gpui::Modifiers::none());
        assert_eq!(events(&host, cx), [DatePickerEvent::MonthShown(2024, 4)]);
        assert!(cx.debug_bounds("picker-mode").is_some());
    }
}
