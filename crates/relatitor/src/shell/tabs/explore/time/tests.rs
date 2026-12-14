//! The Time lens, headless (issue #43). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests open a copy of the `typed` fixture in a temporary
//! folder. A missing fixture skips with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, px, size};
use relatitor_core::explore::PropertyKind;
use relatitor_core::explore::time::{
    MonthCount, SparkSeries, TimeGrain, Weekday, day_range, gap_words, spark_caption,
    weekday_counts,
};
use relatitor_core::result::{Date, Value};
use relatitor_core::settings::{Lens, ThemeChoice};
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, ShellLayout};

use super::bars::{bar_fill, bar_selector};
use super::gap::{callout_colours, show_words};
use super::heatmap::{band_colour, cell_colour, cell_selector, selected_selector};
use super::months::{FADED, month_fill, month_fills, month_selector};
use crate::query_runner::POLL_INTERVAL;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme::{self, ActiveTheme, Theme, with_alpha};
use crate::ui;

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

fn d(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

/// The relative luminance of a colour, as WCAG defines it.
fn luminance(c: gpui::Rgba) -> f32 {
    let channel = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// Acceptance 4: the four bands are `h1` to `h4` in both themes, the empty
/// step is `h0`, and the strong end is the one furthest from the canvas, so
/// the scale runs dark to light in the dark theme and light to dark in the
/// light one.
#[test]
fn the_scale_reverses_between_themes() {
    for theme in [Theme::dark(), Theme::light()] {
        assert_eq!(
            [0, 1, 2, 3].map(|b| band_colour(&theme, b)),
            [theme.h1, theme.h2, theme.h3, theme.h4]
        );
        assert_eq!(cell_colour(&theme, None), theme.h0);
        assert_eq!(cell_colour(&theme, Some(3)), theme.h4);
        // Each band is further from the canvas than the one before.
        let ground = luminance(theme.ground);
        let distance: Vec<f32> = (0..4)
            .map(|b| (luminance(band_colour(&theme, b)) - ground).abs())
            .collect();
        for pair in distance.windows(2) {
            assert!(pair[0] < pair[1], "{:?}: {distance:?}", theme.appearance);
        }
    }
    let lum = |theme: &Theme| [theme.h1, theme.h4].map(luminance);
    let [dark_low, dark_high] = lum(&Theme::dark());
    let [light_low, light_high] = lum(&Theme::light());
    assert!(dark_low < dark_high, "dark runs from dark to light");
    assert!(light_low > light_high, "light runs from light to dark");
}

fn open_shell(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.run_until_parked();
    (shell, cx)
}

/// A temporary folder, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_store(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::copy(from, to).expect("the file copies");
        return;
    }
    std::fs::create_dir_all(to).expect("the folder is made");
    for entry in std::fs::read_dir(from).expect("a readable folder") {
        let entry = entry.expect("a folder entry");
        copy_store(&entry.path(), &to.join(entry.file_name()));
    }
}

/// A copy of the `typed` fixture in a new temporary folder, or None, with a
/// message, when it is not built.
fn typed_copy() -> Option<(Scratch, PathBuf)> {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join("typed");
    if !from.exists() {
        let reason = "fixture `typed` has not been built; run scripts/build-fixtures.sh";
        if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
            panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
        }
        eprintln!("SKIPPED: {reason}");
        return None;
    }
    // Tests run in parallel and the clock may not tell them apart.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "relatitor-time-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let to = dir.join("typed");
    copy_store(&from, &to);
    Some((Scratch(dir), to))
}

/// Runs the app, advancing the test clock so the runners poll and redrawing
/// so the lens prepares, until `done` holds. Fails after [`PATIENCE`].
fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell, &gpui::App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        if cx.update(|_, cx| done(shell.read(cx), cx)) {
            return;
        }
        if started.elapsed() > PATIENCE {
            panic!("{what} did not happen");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn selector(text: String) -> &'static str {
    text.leak()
}

fn bounds(cx: &mut VisualTestContext, of: String) -> gpui::Bounds<gpui::Pixels> {
    let name = selector(of);
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} is not drawn"))
}

fn drawn(cx: &mut VisualTestContext, of: String) -> bool {
    cx.debug_bounds(selector(of)).is_some()
}

/// Opens the `typed` copy on the Time lens, filtered to `Event`, and waits
/// until the days of `year` and the months of the whole range are read for
/// `Event.on`.
fn open_time(
    shell: &Entity<Shell>,
    path: &Path,
    year: i32,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(DatabaseTab::Explore, cx);
        id
    });
    settle(shell, cx, "the open", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    settle(shell, cx, "the type profile", |s, _| {
        s.explore_profile_settled(id)
    });
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Event", cx);
        assert!(s.select_lens(id, Lens::Time, cx));
    });
    settle(shell, cx, "the property", |s, _| {
        s.time_lens(id).is_some_and(|l| l.state.property.is_some())
    });
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Event.on", cx)
            .expect("Event.on is a date property");
        s.set_time_year(id, year, cx);
    });
    settle(shell, cx, "the days and the months", |s, cx| {
        s.time_lens(id).is_some_and(|l| {
            !l.is_busy(cx)
                && l.state.days().is_some_and(|days| days.year == year)
                && l.state.months().is_some()
        })
    });
    id
}

fn dates_of(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<(Value, Value)> {
    shell.read_with(cx, |s, _| {
        s.explore_frame(id)
            .and_then(|f| f.filter.as_ref())
            .and_then(|f| f.dates.as_ref())
            .map(|r| {
                assert_eq!(r.property, "on");
                (r.from.clone(), r.to.clone())
            })
    })
}

/// Acceptance 1 in the app: the years with data are 2024 and 2025, the
/// latest shows first, and 2024's heatmap has no node from July to October.
#[gpui::test]
fn typed_shows_its_two_years_and_the_gap(cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_time(&shell, &path, 2024, cx);
    let (years, total, gap, previous, next) = shell.read_with(cx, |s, _| {
        let state = &s.time_lens(id).unwrap().state;
        let days = state.days().unwrap();
        let gap: u64 = days
            .by_day
            .iter()
            .filter(|(d, _)| (7..=10).contains(&d.month))
            .map(|(_, c)| c)
            .sum();
        (
            state.years().unwrap().as_ref().clone(),
            days.total(),
            gap,
            state.previous_year(),
            state.next_year(),
        )
    });
    assert_eq!(years, [(2024, 8), (2025, 12)]);
    assert_eq!((total, gap), (8, 0));
    assert_eq!((previous, next), (None, Some(2025)));
    assert!(drawn(cx, "explore-time-heatmap".into()));
    assert!(drawn(cx, "explore-time-legend".into()));
    assert!(drawn(cx, "explore-time-busiest".into()));
    assert!(drawn(cx, cell_selector(d(2024, 8, 15))));
    // The status words a start word prints.
    let words = shell.read_with(cx, |s, _| s.time_status_words(id)).unwrap();
    assert_eq!(
        words,
        "Event.on in 2024: 8 nodes; Busiest day: Mon 1 Jan 2024, 1 node"
    );
    // The next year, by the stepper's control.
    let at = bounds(cx, "explore-time-next".into()).center();
    cx.simulate_click(at, Modifiers::none());
    settle(&shell, cx, "the days of 2025", |s, cx| {
        s.time_lens(id)
            .is_some_and(|l| !l.is_busy(cx) && l.state.days().is_some_and(|d| d.year == 2025))
    });
    let total = shell.read_with(cx, |s, _| {
        s.time_lens(id).unwrap().state.days().unwrap().total()
    });
    assert_eq!(total, 12);

    // Another filter counts again: only the titles of January to June 2024
    // hold "2024-0".
    shell
        .update(cx, |s, cx| s.set_explore_text(id, "title", "2024-0", cx))
        .expect("a label is chosen");
    settle(&shell, cx, "the counts for the new filter", |s, cx| {
        s.time_lens(id).is_some_and(|l| {
            !l.is_busy(cx) && l.state.years().is_some_and(|y| y.as_slice() == [(2024, 6)])
        })
    });
}

/// Clicking a day sets the shared date filter to that day, half-open, and
/// marks the cell.
#[gpui::test]
fn clicking_a_day_sets_the_date_filter(cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_time(&shell, &path, 2024, cx);
    let day = d(2024, 3, 1);
    assert!(!drawn(cx, selected_selector(day)));
    let at = bounds(cx, cell_selector(day)).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        dates_of(&shell, id, cx),
        Some((Value::Date(day), Value::Date(d(2024, 3, 2))))
    );
    let expected = day_range("on", day, day, &PropertyKind::Date);
    assert_eq!(dates_of(&shell, id, cx), Some((expected.from, expected.to)));
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn(cx, selected_selector(day)));
    assert!(!drawn(cx, selected_selector(d(2024, 3, 2))));
    // The filter bar shows it as a chip.
    assert!(drawn(cx, "explore-chip-dates".into()));
    // Setting the date range does not count again: the basis has no dates.
    assert!(shell.read_with(cx, |s, cx| !s.time_lens(id).unwrap().is_busy(cx)));
}

/// Dragging across days selects them all.
#[gpui::test]
fn dragging_selects_a_range(cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_time(&shell, &path, 2024, cx);
    let (start, end) = (d(2024, 5, 20), d(2024, 5, 3));
    let from = bounds(cx, cell_selector(start)).center();
    let to = bounds(cx, cell_selector(end)).center();
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    // While dragging, the days are drawn selected and nothing is set yet.
    assert_eq!(dates_of(&shell, id, cx), None);
    assert!(drawn(cx, selected_selector(d(2024, 5, 10))));
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        dates_of(&shell, id, cx),
        Some((Value::Date(end), Value::Date(d(2024, 5, 21))))
    );
    assert!(shell.read_with(cx, |s, _| s.time_lens(id).unwrap().dragging().is_none()));
}

/// The heatmap and picker change order together, and reopening the lens
/// replaces a stale week start without reopening the database (#412).
fn check_week_start(theme: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(theme, cx);
    let id = open_time(&shell, &path, 2024, cx);
    // 1 January 2024 is a Monday and 7 January a Sunday.
    let (monday, sunday) = (d(2024, 1, 1), d(2024, 1, 7));
    let panel = shell.read_with(cx, |s, _| s.explore_dates(id).unwrap().panel.clone());
    panel.update(cx, |p, cx| p.move_to(monday, cx));
    let system = super::system_first_weekday();
    // Leave a different day cached before switching away.
    let starts = if system == Weekday::Sunday {
        [Weekday::Sunday, Weekday::Monday]
    } else {
        [Weekday::Monday, Weekday::Sunday]
    };
    for first in starts {
        shell.update(cx, |s, cx| s.set_time_first_weekday(id, first, cx));
        cx.run_until_parked();
        let m = bounds(cx, cell_selector(monday)).origin.y;
        let s = bounds(cx, cell_selector(sunday)).origin.y;
        assert_eq!(m < s, first == Weekday::Monday, "{first:?}");
        let grid = panel.read_with(cx, |p, _| p.grid());
        let left = if first == Weekday::Monday {
            monday
        } else {
            sunday
        };
        assert_eq!(
            grid.cells.iter().find(|c| c.date == left).unwrap().column,
            0
        );
    }
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Table, cx)));
    cx.run_until_parked();
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Time, cx)));
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.time_lens(id).unwrap().first_weekday()),
        system
    );
    assert_eq!(panel.read_with(cx, |p, _| p.state().first), system);

    // A date filter opened on a different lens also reads the setting.
    shell.update(cx, |s, cx| {
        assert!(s.select_lens(id, Lens::Table, cx));
        s.set_time_first_weekday(id, starts[1], cx);
        s.open_explore_dates(id, cx).unwrap();
    });
    cx.run_until_parked();
    let first = shell.read_with(cx, |s, cx| {
        s.explore_dates(id).unwrap().picker.read(cx).state().first
    });
    assert_eq!(first, system);
}

#[gpui::test]
fn week_start_in_dark(cx: &mut TestAppContext) {
    check_week_start(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn week_start_in_light(cx: &mut TestAppContext) {
    check_week_start(ThemeChoice::Light, cx);
}

/// The Week, Month and Year grains draw bars, and clicking a month selects
/// it.
#[gpui::test]
fn the_other_grains_draw_bars(cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_time(&shell, &path, 2024, cx);
    for (grain, chart) in [
        (TimeGrain::Week, "explore-time-bars-week"),
        (TimeGrain::Month, "explore-time-bars-month"),
        (TimeGrain::Year, "explore-time-bars-year"),
    ] {
        shell.update(cx, |s, cx| s.set_time_grain(id, grain, cx));
        cx.run_until_parked();
        assert!(drawn(cx, chart.into()), "{grain:?}");
        assert!(!drawn(cx, "explore-time-heatmap".into()));
    }
    shell.update(cx, |s, cx| s.set_time_grain(id, TimeGrain::Month, cx));
    cx.run_until_parked();
    let at = bounds(cx, bar_selector("month", 2)).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        dates_of(&shell, id, cx),
        Some((Value::Date(d(2024, 3, 1)), Value::Date(d(2024, 4, 1))))
    );
}

/// With no label chosen the lens says why and shows no counts.
#[gpui::test]
fn no_label_shows_why(cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(&path), cx);
        s.select_tab(DatabaseTab::Explore, cx);
        id
    });
    settle(&shell, cx, "the type profile", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
            && s.explore_profile_settled(id)
    });
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Time, cx)));
    for _ in 0..5 {
        cx.executor().advance_clock(POLL_INTERVAL);
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
    }
    assert!(drawn(cx, "explore-time".into()));
    assert!(drawn(cx, "explore-time-property".into()));
    assert!(!drawn(cx, "explore-time-heatmap".into()));
    assert!(shell.read_with(cx, |s, _| s.time_lens(id).unwrap().state.property.is_none()));
    // Picking a property from the picker sets the filter's label.
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Event.startsAt", cx).unwrap()
    });
    settle(&shell, cx, "the days", |s, cx| {
        s.time_lens(id)
            .is_some_and(|l| !l.is_busy(cx) && l.state.days().is_some())
    });
    let label = shell.read_with(cx, |s, _| {
        s.explore_frame(id)
            .and_then(|f| f.filter.as_ref())
            .map(|f| f.label.clone())
    });
    assert_eq!(label.as_deref(), Some("Event"));
    assert!(drawn(cx, "explore-time-heatmap".into()));
}

/// Issue #45, acceptance 1: the `typed` fixture's gap, no events from July
/// to October 2024, produces the callout; Show moves to 2024 at the Month
/// grain. The all-months chart has a bar for every month from January 2024
/// to December 2025, the year in view at full strength, and the weekday bars
/// add up to the year's count.
#[gpui::test]
fn typed_draws_the_gap_callout_the_months_and_the_weekdays(cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_time(&shell, &path, 2025, cx);
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();

    // The callout.
    let gaps = shell.read_with(cx, |s, _| s.time_gaps(id)).unwrap();
    assert_eq!(gaps.len(), 1);
    assert_eq!((gaps[0].first, gaps[0].last), ((2024, 7), (2024, 10)));
    assert_eq!(
        gap_words(&gaps[0]),
        "No nodes from Jul to Oct 2024, against 1 a month before and after"
    );
    assert_eq!(show_words(&gaps[0]), "Show Jul 2024");
    assert!(drawn(cx, "explore-time-gap".into()));
    assert!(drawn(cx, "explore-time-gap-show".into()));

    // The months: 24 bars, January 2024 to December 2025.
    assert!(drawn(cx, "explore-time-months".into()));
    let months = shell.read_with(cx, |s, _| {
        s.time_lens(id)
            .unwrap()
            .state
            .months()
            .unwrap()
            .as_ref()
            .clone()
    });
    let theme = Theme::dark();
    let fills = month_fills(&theme, &months, Some(2025));
    assert_eq!(fills.len(), 24);
    assert_eq!((fills[0].0.year, fills[0].0.month), (2024, 1));
    assert_eq!((fills[23].0.year, fills[23].0.month), (2025, 12));
    for (month, fill) in &fills {
        assert!(drawn(cx, month_selector(month)), "{month:?}");
        let expected = if month.year == 2025 {
            theme.h3
        } else {
            with_alpha(theme.h3, FADED)
        };
        assert_eq!(*fill, expected, "{month:?}");
    }
    let outside = MonthCount {
        year: 2023,
        month: 12,
        count: 0,
    };
    assert!(!drawn(cx, month_selector(&outside)));

    // The weekdays: seven bars that add up to 2025's count.
    assert!(drawn(cx, "explore-time-weekdays".into()));
    for at in 0..7 {
        assert!(drawn(cx, bar_selector("weekday", at)), "weekday {at}");
    }
    let (sum, total) = shell.read_with(cx, |s, _| {
        let lens = s.time_lens(id).unwrap();
        let days = lens.state.days().unwrap();
        let counts = weekday_counts(days, lens.first_weekday());
        (counts.iter().map(|(_, c)| c).sum::<u64>(), days.total())
    });
    assert_eq!((sum, total), (12, 12));
    // A weekday is not a period: clicking its bar selects nothing.
    let at = bounds(cx, bar_selector("weekday", 0)).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(dates_of(&shell, id, cx), None);

    // Show moves to the gap's year at the Month grain, and leaves the
    // shared filter alone.
    let at = bounds(cx, "explore-time-gap-show".into()).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    let (year, grain) = shell.read_with(cx, |s, _| {
        let state = &s.time_lens(id).unwrap().state;
        (state.year_shown(), state.grain)
    });
    assert_eq!((year, grain), (Some(2024), TimeGrain::Month));
    assert_eq!(dates_of(&shell, id, cx), None);
}

/// A timeout in the optional all-months count leaves each year's chart
/// and weekday counts in place (#438).
fn check_months_timeout(choice: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_time(&shell, &path, 2024, cx);
    shell.update(cx, |s, cx| {
        let state = &mut s.time_lens_mut(id).unwrap().state;
        let property = state.property.clone().unwrap();
        let limit = Duration::from_secs(30);
        super::take_count(
            state,
            super::Ask::Months { property },
            super::RunState::TimedOut { limit },
            None,
        );
        assert_eq!(
            state.months_failure(),
            Some("The count ran past the statement timeout (30 s).")
        );
        cx.notify();
    });
    cx.run_until_parked();
    assert!(drawn(cx, cell_selector(d(2024, 3, 4))));
    assert!(drawn(cx, "explore-time-weekdays".into()));
    assert!(drawn(cx, "explore-time-months-failure".into()));
    assert!(!drawn(cx, "explore-time-months".into()));
    assert!(!drawn(cx, "explore-time-gap".into()));

    shell.update(cx, |s, cx| s.set_time_grain(id, TimeGrain::Month, cx));
    cx.run_until_parked();
    assert!(drawn(cx, bar_selector("month", 2)));
    assert!(drawn(cx, "explore-time-months-failure".into()));
    shell.read_with(cx, |s, cx| {
        let lens = s.time_lens(id).unwrap();
        assert!(!lens.is_busy(cx));
        assert_eq!(lens.state.next_ask(), None);
    });
}

#[gpui::test]
fn months_timeout_dark(cx: &mut TestAppContext) {
    check_months_timeout(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn months_timeout_light(cx: &mut TestAppContext) {
    check_months_timeout(ThemeChoice::Light, cx);
}

/// Clicking a month of the all-months chart shows its year and selects its
/// days.
#[gpui::test]
fn clicking_a_month_shows_its_year_and_selects_it(cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_time(&shell, &path, 2025, cx);
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let march = MonthCount {
        year: 2024,
        month: 3,
        count: 1,
    };
    let at = bounds(cx, month_selector(&march)).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        dates_of(&shell, id, cx),
        Some((Value::Date(d(2024, 3, 1)), Value::Date(d(2024, 4, 1))))
    );
    let year = shell.read_with(cx, |s, _| s.time_lens(id).unwrap().state.year_shown());
    assert_eq!(year, Some(2024));
}

/// Issue #45, acceptance 2: the charts and the callout read their colours
/// from the theme's tokens, in both themes.
#[gpui::test]
fn the_new_charts_read_their_colours_from_tokens(cx: &mut TestAppContext) {
    for (choice, expected) in [
        (ThemeChoice::Dark, Theme::dark()),
        (ThemeChoice::Light, Theme::light()),
    ] {
        let active = cx.update(|cx| {
            theme::init_for_tests(choice, cx);
            cx.theme().clone()
        });
        assert_eq!(active, expected, "{choice:?}");
        assert_eq!(month_fill(&active, true), expected.h3);
        assert_eq!(month_fill(&active, false), with_alpha(expected.h3, FADED));
        assert!(month_fill(&active, false).a < expected.h3.a);
        assert_eq!(bar_fill(&active), expected.h3);
        assert_eq!(
            callout_colours(&active),
            (expected.warn, expected.raised, expected.line)
        );
    }
    assert_ne!(Theme::dark().h3, Theme::light().h3);
}

/// Loads `shown` into the Query tab of `id`, as Open in Query does, runs it,
/// and returns its rows.
fn run_in_query(
    shell: &Entity<Shell>,
    id: DatabaseId,
    shown: &relatitor_core::explore::filter::CompiledFilter,
    cx: &mut VisualTestContext,
) -> Vec<Vec<Value>> {
    use relatitor_core::shell::ResultSlot;
    shell.update(cx, |s, cx| {
        s.open_in_query(id, shown.statement.clone(), shown.params.clone(), cx);
        s.run_query(id, relatitor_core::query::RunKind::Run, cx);
    });
    settle(shell, cx, "the Query run", |s, cx| {
        !s.query.get(id).is_some_and(|q| q.is_busy(cx))
            && !matches!(
                s.workspace().get(id).map(|db| db.result()),
                None | Some(ResultSlot::Empty)
            )
    });
    shell.read_with(cx, |s, _| match s.workspace().get(id).unwrap().result() {
        ResultSlot::Ready(result) => {
            assert_eq!(result.request.statement, shown.statement);
            result.output.rows().expect("rows").rows.clone()
        }
        other => panic!("the run did not complete: {other:?}"),
    })
}

/// Issue #410: on the Time lens, Show Cypher shows the day statement of the
/// year shown, with its parameters, and Open in Query runs it with the same
/// counts as the heatmap.
#[gpui::test]
fn show_cypher_shows_the_day_statement_and_query_counts_the_same(cx: &mut TestAppContext) {
    use relatitor_core::explore::time::{day_counts, lens_filter, year_statement};
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_time(&shell, &path, 2024, cx);
    let (property, frame_filter, days) = shell.read_with(cx, |s, _| {
        let state = &s.time_lens(id).unwrap().state;
        (
            state.property.clone().unwrap(),
            s.explore_frame(id).unwrap().filter.clone(),
            state.days().unwrap().as_ref().clone(),
        )
    });
    assert_eq!(property.name(), "Event.on");
    let expected = year_statement(
        &lens_filter(frame_filter.as_ref(), &property),
        "on",
        &PropertyKind::Date,
        2024,
    )
    .unwrap();
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("it compiles");
    assert_eq!(shown, expected);
    cx.run_until_parked();
    assert!(drawn(cx, "explore-cypher-statement".into()));
    assert!(drawn(cx, "explore-cypher-params".into()));

    let rows = run_in_query(&shell, id, &shown, cx);
    let counted = day_counts(2024, &rows);
    assert_eq!(counted, days);
    assert_eq!(counted.total(), 8);
    assert_eq!(rows.len(), days.by_day.len());
}

/// With the Year grain, Show Cypher shows the years statement, and Open in
/// Query counts the same years.
#[gpui::test]
fn show_cypher_by_year_shows_the_years_statement(cx: &mut TestAppContext) {
    use relatitor_core::explore::time::{lens_filter, year_counts, years_statement};
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_time(&shell, &path, 2024, cx);
    shell.update(cx, |s, cx| s.set_time_grain(id, TimeGrain::Year, cx));
    cx.run_until_parked();
    let (property, frame_filter, years) = shell.read_with(cx, |s, _| {
        let state = &s.time_lens(id).unwrap().state;
        (
            state.property.clone().unwrap(),
            s.explore_frame(id).unwrap().filter.clone(),
            state.years().unwrap().as_ref().clone(),
        )
    });
    let expected = years_statement(&lens_filter(frame_filter.as_ref(), &property), "on").unwrap();
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("it compiles");
    assert_eq!(shown, expected);
    let rows = run_in_query(&shell, id, &shown, cx);
    assert_eq!(year_counts(&rows), years);
}

// Issue #336: inferred dates and the sparkline, on the `lens` fixture.

/// A copy of fixture `name` in a new temporary folder, or None, with a
/// message, when it is not built.
fn fixture_copy(name: &str) -> Option<(Scratch, PathBuf)> {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(name);
    if !from.exists() {
        let reason = format!("fixture `{name}` has not been built; run scripts/build-fixtures.sh");
        if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
            panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
        }
        eprintln!("SKIPPED: {reason}");
        return None;
    }
    let (dir, to) = temporary_store(name);
    copy_store(&from, &to);
    Some((dir, to))
}

fn temporary_store(name: &str) -> (Scratch, PathBuf) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "relatitor-time-{name}-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let to = dir.join(name);
    (Scratch(dir), to)
}

/// Opens `path` on the Explore tab, filtered to `label`, with the type
/// profile read and the catalog loaded.
fn open_explore_on(
    shell: &Entity<Shell>,
    path: &Path,
    label: &str,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(DatabaseTab::Explore, cx);
        id
    });
    settle(shell, cx, "the open and the type profile", |s, _| {
        s.workspace().get(id).is_some_and(|db| {
            db.state() == &OpenState::Open
                && matches!(
                    db.catalog(),
                    relatitor_core::catalog::CatalogState::Loaded(_)
                )
        }) && s.explore_profile_settled(id)
    });
    shell.update(cx, |s, cx| s.set_explore_label(id, label, cx));
    id
}

fn inferred_heatmap_and_unparsed(choice: ThemeChoice, cx: &mut TestAppContext) {
    use relatitor_core::explore::time::{INFERRED_NOTE, inferred_statement, unparsed_words};
    let Some((_dir, path)) = fixture_copy("lens") else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_explore_on(&shell, &path, "Record", cx);
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Time, cx)));
    settle(&shell, cx, "the property", |s, _| {
        s.time_lens(id).is_some_and(|l| l.state.property.is_some())
    });
    // The real date comes first; the text date is listed after it.
    let first = shell.read_with(cx, |s, _| {
        s.time_lens(id).unwrap().state.property.clone().unwrap()
    });
    assert_eq!(first.name(), "Record.on");
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Record.noted", cx)
            .expect("Record.noted is listed")
    });
    settle(&shell, cx, "the inferred counts", |s, cx| {
        s.time_lens(id)
            .is_some_and(|l| !l.is_busy(cx) && l.state.inferred().is_some())
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();

    let (property, counts, days) = shell.read_with(cx, |s, _| {
        let state = &s.time_lens(id).unwrap().state;
        (
            state.property.clone().unwrap(),
            state.inferred().unwrap().as_ref().clone(),
            state.days().unwrap().as_ref().clone(),
        )
    });
    assert!(property.is_inferred());
    assert_eq!(property.kind_words(), "TEXT · inferred");
    assert_eq!(counts.total(), 18);
    assert_eq!(counts.unparsed.count, 6);
    assert_eq!(counts.unparsed.samples.len(), 5);
    assert!(
        unparsed_words(&counts.unparsed).starts_with("6 nodes hold 6 values that were not read: ")
    );
    // The latest year with data, on the heatmap like a real date.
    assert_eq!(days.year, 2023);
    assert!(days.total() > 0);
    assert!(drawn(cx, "explore-time-heatmap".into()));
    assert!(drawn(cx, "explore-time-inferred".into()));
    assert!(drawn(cx, "explore-time-inferred-note".into()));
    assert!(drawn(cx, "explore-time-unparsed".into()));
    // No date picker: it would set a filter the engine cannot run.
    assert!(drawn(cx, "explore-time-no-picker".into()));
    assert!(!drawn(cx, "explore-time-picker".into()));
    assert!(!INFERRED_NOTE.is_empty());

    // The note's colours are tokens of the theme in use.
    let theme = cx.update(|_, cx| cx.theme().clone());
    let expected = match choice {
        ThemeChoice::Light => Theme::light(),
        _ => Theme::dark(),
    };
    assert_eq!(theme, expected);
    assert_eq!(
        super::inferred_colours(&theme),
        (expected.warn, expected.raised, expected.line)
    );

    // A click on a day sets no filter and says why.
    let (day, _) = days.by_day.iter().next().map(|(d, c)| (*d, *c)).unwrap();
    let at = bounds(cx, cell_selector(day)).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    let dates = shell.read_with(cx, |s, _| {
        s.explore_frame(id)
            .and_then(|f| f.filter.as_ref())
            .and_then(|f| f.dates.clone())
    });
    assert_eq!(dates, None);
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn(cx, "explore-time-inferred-refused".into()));
    assert!(
        shell
            .update(cx, |s, cx| s.time_select_days(id, day, day, cx))
            .is_err()
    );

    // Show Cypher shows the one statement the lens ran.
    let frame_filter = shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().filter.clone());
    let expected =
        inferred_statement(&lens_filter_of(frame_filter.as_ref(), &property), "noted").unwrap();
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("it compiles");
    assert_eq!(shown, expected);
}

fn lens_filter_of(
    frame: Option<&relatitor_core::explore::filter::Filter>,
    property: &relatitor_core::explore::time::TimeProperty,
) -> relatitor_core::explore::filter::Filter {
    relatitor_core::explore::time::lens_filter(frame, property)
}

/// Issue #336, acceptance 1: choosing the text-date property shows the
/// heatmap marked as inferred and lists the unparsed values; acceptance 2:
/// the note reads its colours from tokens. Dark theme.
#[gpui::test]
fn choosing_the_text_date_property_shows_an_inferred_heatmap_and_the_unparsed_values(
    cx: &mut TestAppContext,
) {
    inferred_heatmap_and_unparsed(ThemeChoice::Dark, cx);
}

/// The same in the light theme.
#[gpui::test]
fn choosing_the_text_date_property_shows_an_inferred_heatmap_in_light(cx: &mut TestAppContext) {
    inferred_heatmap_and_unparsed(ThemeChoice::Light, cx);
}

/// A year property shows the Year grain only, and refuses the others.
#[gpui::test]
fn a_year_property_shows_the_year_grain_only(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_explore_on(&shell, &path, "Record", cx);
    shell.update(cx, |s, cx| {
        assert!(s.select_lens(id, Lens::Time, cx));
    });
    settle(&shell, cx, "the property", |s, _| {
        s.time_lens(id).is_some_and(|l| l.state.property.is_some())
    });
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Record.year", cx)
            .expect("Record.year is listed")
    });
    settle(&shell, cx, "the years", |s, cx| {
        s.time_lens(id)
            .is_some_and(|l| !l.is_busy(cx) && l.state.inferred().is_some())
    });
    shell.update(cx, |s, cx| s.set_time_grain(id, TimeGrain::Day, cx));
    cx.run_until_parked();
    let (grain, years) = shell.read_with(cx, |s, _| {
        let state = &s.time_lens(id).unwrap().state;
        (state.grain, state.years().unwrap().as_ref().clone())
    });
    assert_eq!(grain, TimeGrain::Year);
    assert_eq!(years.iter().map(|(_, c)| c).sum::<u64>(), 24);
    assert!(drawn(cx, "explore-time-bars-year".into()));
    assert!(drawn(cx, "explore-time-year-only".into()));
    assert!(drawn(cx, "explore-time-inferred".into()));
    assert!(!drawn(cx, "explore-time-unparsed".into()));
}

fn open_city_sparkline(
    shell: &Entity<Shell>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = open_explore_on(shell, path, "City", cx);
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Table, cx)));
    settle(shell, cx, "the table", |s, cx| {
        s.explore_lens_settled(id, cx)
    });
    shell
        .update(cx, |s, cx| s.select_lens_node(id, 0, cx))
        .expect("the table has a first city");
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Time, cx)));
    id
}

fn read_sparkline(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> (SparkSeries, Vec<(Date, f64)>) {
    settle(shell, cx, "the sparkline", |s, cx| {
        let Some(lens) = s.time_lens(id) else {
            return false;
        };
        !lens.spark.is_busy(cx)
            && super::spark::wanted(s, id)
                .and_then(|wanted| wanted.key)
                .is_some_and(|key| lens.spark.points_for(&key).is_some())
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn(cx, "explore-time-spark-line".into()));
    shell.read_with(cx, |s, _| {
        let wanted = super::spark::wanted(s, id).unwrap();
        let points = s
            .time_lens(id)
            .unwrap()
            .spark
            .points_for(&wanted.key.unwrap())
            .unwrap()
            .clone()
            .expect("the sparkline is read");
        (wanted.series, points)
    })
}

fn sparkline_for_a_city(choice: ThemeChoice, cx: &mut TestAppContext) {
    use super::spark::{SPARK_HEIGHT, spark_colours};
    use relatitor_core::explore::time::spark_words;
    let Some((_dir, path)) = fixture_copy("lens") else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_city_sparkline(&shell, &path, cx);
    let (series, points) = read_sparkline(&shell, id, cx);
    assert!(!drawn(cx, "explore-time-series-picker".into()));
    assert_eq!(
        (
            series.relationship_type.as_str(),
            series.date_property.as_str(),
            series.value_property.as_str()
        ),
        ("ROAD", "opened", "km")
    );
    // Every city has at least one road.
    assert!(!points.is_empty());
    assert!(points.windows(2).all(|w| w[0].0 <= w[1].0));
    assert!(drawn(cx, "explore-time-spark".into()));
    assert!(drawn(cx, "explore-time-spark-words".into()));
    let line = bounds(cx, "explore-time-spark-line".into());
    assert_eq!(line.size.height, px(SPARK_HEIGHT));
    let words = spark_words(&points, &series);
    assert!(words.contains(" ROAD relationship"), "{words}");
    assert!(words.contains("km "), "{words}");
    let theme = cx.update(|_, cx| cx.theme().clone());
    assert_eq!(spark_colours(&theme), (theme.accent, theme.line));
}

/// Issue #336: a selected node with dated relationships draws a sparkline
/// in the Time lens's right panel, with its words. Dark theme.
#[gpui::test]
fn a_selected_node_with_dated_relationships_draws_a_sparkline(cx: &mut TestAppContext) {
    sparkline_for_a_city(ThemeChoice::Dark, cx);
}

/// The same in the light theme.
#[gpui::test]
fn a_selected_node_draws_a_sparkline_in_light(cx: &mut TestAppContext) {
    sparkline_for_a_city(ThemeChoice::Light, cx);
}

/// Issue #457: two series on the same type, one rising and one falling.
fn choose_series(choice: ThemeChoice, cx: &mut TestAppContext) {
    let (_dir, path) = temporary_store("series");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query(
                "CREATE (c:City {founded: date('2000-01-01')}), \
                 (c)-[:ROAD {opened: date('2010-01-01'), km: 10, toll: 4.5}]->(:Town), \
                 (c)-[:ROAD {opened: date('2020-01-01'), km: 20, toll: 1.5}]->(:Town)",
            )
            .unwrap();
        db.checkpoint().unwrap();
    }
    let (shell, cx) = open_shell(choice, cx);
    let id = open_city_sparkline(&shell, &path, cx);
    let km = [(d(2010, 1, 1), 10.), (d(2020, 1, 1), 20.)];
    let toll = [(d(2010, 1, 1), 4.5), (d(2020, 1, 1), 1.5)];
    for (pick, caption, expected) in [
        (None, "ROAD km over opened", km),
        (Some(1), "ROAD toll over opened", toll),
        (Some(0), "ROAD km over opened", km),
    ] {
        if let Some(at) = pick {
            let trigger = bounds(cx, "explore-time-series-picker".into());
            cx.simulate_click(trigger.center(), Modifiers::none());
            cx.run_until_parked();
            let row = bounds(cx, format!("explore-time-series-{at}"));
            cx.simulate_click(row.center(), Modifiers::none());
            cx.run_until_parked();
            assert!(!drawn(cx, "explore-time-series-0".into()));
        }
        let (series, points) = read_sparkline(&shell, id, cx);
        assert_eq!(spark_caption(&series), caption);
        assert_eq!(points, expected);
        assert!(drawn(cx, "explore-time-spark-words".into()));
    }
}

#[gpui::test]
fn choose_series_dark(cx: &mut TestAppContext) {
    choose_series(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn choose_series_light(cx: &mut TestAppContext) {
    choose_series(ThemeChoice::Light, cx);
}
