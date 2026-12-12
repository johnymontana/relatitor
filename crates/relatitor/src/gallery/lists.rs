//! The gallery's virtualized lists and table (issue #132): 100,000 rows each, side
//! by side, a switch for the row count, and a button that scrolls all three for
//! two seconds and reports the frame times.
//!
//! The table's headers show a type under each name, a click on a header moves
//! the sort indicator (the sample rows are made up, so they stay in order), and
//! the handle at a header's right edge resizes the column (issue #25).

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, FocusHandle, Window, div, prelude::*, px};
use relatitor_core::result::table::SortDirection;

use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::{
    button::{Button, ButtonKind},
    segmented::{Segment, SegmentedControl},
    virtual_list::{VirtualList, VirtualListState},
    virtual_table::{Column, VirtualTable},
};

use super::Gallery;

/// How many rows the lists and the table each have at first.
pub const ROWS: usize = 100_000;
/// How many columns the table has.
pub const COLUMNS: usize = 20;
/// The height of a fixed row, in logical pixels.
const ROW_HEIGHT: f32 = 24.;
/// The height of the box the lists and the table sit in.
const BOX_HEIGHT: f32 = 420.;
/// How long "Measure scrolling" scrolls for.
const MEASURE_FOR: Duration = Duration::from_secs(2);
/// How many rows "Measure scrolling" moves each frame.
const ROWS_PER_FRAME: usize = 7;
/// The row counts the switch offers: the full list, a short one, a few, none.
const COUNTS: [usize; 4] = [ROWS, 1_000, 10, 0];

/// Words for the sample rows.
const LABELS: [&str; 5] = ["Person", "Company", "City", "Document", "Event"];
const NAMES: [&str; 7] = [
    "Ada Lovelace",
    "Grace Hopper",
    "Edsger Dijkstra",
    "Barbara Liskov",
    "Alan Turing",
    "Frances Allen",
    "Tony Hoare",
];

/// Frame times from a measured scroll, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameStats {
    pub frames: usize,
    pub p50: f32,
    pub p95: f32,
    pub max: f32,
}

impl FrameStats {
    /// The median, the 95th percentile (nearest rank) and the longest of
    /// `intervals`, or `None` if there are none.
    pub fn from_intervals(intervals: &[f32]) -> Option<Self> {
        if intervals.is_empty() {
            return None;
        }
        let mut sorted = intervals.to_vec();
        sorted.sort_by(f32::total_cmp);
        let rank = |p: f32| {
            let index = (p * sorted.len() as f32).ceil() as usize;
            sorted[index.clamp(1, sorted.len()) - 1]
        };
        Some(Self {
            frames: sorted.len(),
            p50: rank(0.5),
            p95: rank(0.95),
            max: sorted[sorted.len() - 1],
        })
    }

    /// One line for the log: `LISTS frame_ms p50=.. p95=.. max=.. frames=..`.
    pub fn line(&self) -> String {
        format!(
            "LISTS frame_ms p50={:.1} p95={:.1} max={:.1} frames={}",
            self.p50, self.p95, self.max, self.frames
        )
    }
}

/// A scroll being measured.
struct Measuring {
    started: Instant,
    last_frame: Instant,
    intervals: Vec<f32>,
    row: usize,
}

/// The lists' and the table's state.
pub struct ListsDemo {
    list: VirtualListState,
    notes: VirtualListState,
    table: VirtualListState,
    list_focus: FocusHandle,
    notes_focus: FocusHandle,
    table_focus: FocusHandle,
    /// The table's column widths, as resized.
    table_widths: Vec<f32>,
    /// Where the table's sort indicator is.
    table_sort: Option<(usize, SortDirection)>,
    /// Which of [`COUNTS`] is shown.
    count: usize,
    measuring: Option<Measuring>,
    frame_stats: Option<FrameStats>,
    /// Start measuring at the first draw: debug builds with
    /// `RELATITOR_GALLERY_MEASURE` set, so a run can be timed without a click.
    measure_on_open: bool,
}

/// Whether the environment asks for a measured scroll when the section opens.
fn measure_on_open() -> bool {
    cfg!(debug_assertions) && std::env::var_os("RELATITOR_GALLERY_MEASURE").is_some()
}

impl ListsDemo {
    pub fn new(cx: &mut Context<Gallery>) -> Self {
        Self {
            list: VirtualListState::fixed(ROWS, px(ROW_HEIGHT)),
            notes: VirtualListState::measured(ROWS),
            table: VirtualListState::fixed(ROWS, px(ROW_HEIGHT)),
            list_focus: cx.focus_handle(),
            notes_focus: cx.focus_handle(),
            table_focus: cx.focus_handle(),
            table_widths: columns().iter().map(|c| f32::from(c.width)).collect(),
            // Starts sorted, so the sort mark can be seen without a click.
            table_sort: Some((3, SortDirection::Descending)),
            count: 0,
            measuring: None,
            frame_stats: None,
            measure_on_open: measure_on_open(),
        }
    }

    fn states(&mut self) -> [&mut VirtualListState; 3] {
        [&mut self.list, &mut self.notes, &mut self.table]
    }

    /// Gives every list `COUNTS[index]` rows.
    fn set_count(&mut self, index: usize) {
        self.count = index.min(COUNTS.len() - 1);
        let count = COUNTS[self.count];
        for state in self.states() {
            state.set_count(count);
        }
    }

    /// Starts scrolling all three from the top, measuring each frame.
    fn start_measuring(&mut self) {
        let now = Instant::now();
        for state in self.states() {
            state.scroll_to(0);
        }
        self.frame_stats = None;
        self.measuring = Some(Measuring {
            started: now,
            last_frame: now,
            intervals: Vec::new(),
            row: 0,
        });
    }

    /// Called once a frame while measuring: records the time since the last
    /// frame, scrolls on, and asks for the next frame until the time is up.
    fn measure_frame(&mut self, window: &mut Window) {
        let Some(measuring) = self.measuring.as_mut() else {
            return;
        };
        let now = Instant::now();
        if measuring.row > 0 {
            let interval = now.duration_since(measuring.last_frame);
            measuring.intervals.push(interval.as_secs_f32() * 1000.);
        }
        measuring.last_frame = now;
        if now.duration_since(measuring.started) >= MEASURE_FOR {
            self.frame_stats = FrameStats::from_intervals(&measuring.intervals);
            if let Some(stats) = &self.frame_stats {
                println!("{}", stats.line());
            }
            self.measuring = None;
            return;
        }
        measuring.row += ROWS_PER_FRAME;
        let row = measuring.row;
        for state in self.states() {
            state.scroll_to(row);
        }
        window.request_animation_frame();
    }
}

/// The text of list row `ix`.
fn row_text(ix: usize) -> (String, String) {
    (
        format!("row {ix:05}"),
        format!(
            "{} · {}",
            LABELS[ix % LABELS.len()],
            NAMES[ix % NAMES.len()]
        ),
    )
}

/// The lines of measured row `ix`: one, two or three in turn.
fn note_lines(ix: usize) -> Vec<String> {
    let (number, words) = row_text(ix);
    let mut lines = vec![format!("{number} · {words}")];
    if ix % 3 >= 1 {
        lines.push(format!("{} relationships", (ix * 7) % 500));
    }
    if ix % 3 == 2 {
        lines.push("a third line: this row is taller".to_owned());
    }
    lines
}

/// The text of the table's cell at `row`, `col`.
fn cell_text(row: usize, col: usize) -> String {
    match col {
        0 => format!("{row:05}"),
        1 => LABELS[row % LABELS.len()].to_owned(),
        2 => NAMES[row % NAMES.len()].to_owned(),
        _ => format!("{}", (row * 31 + col * 17) % 10_000),
    }
}

/// The table's columns: id, label, name, then numbers, each with its type.
fn columns() -> Vec<Column> {
    (0..COLUMNS)
        .map(|col| match col {
            0 => Column::new("id", px(72.)).subtitle("STRING"),
            1 => Column::new("label", px(100.)).subtitle("STRING"),
            2 => Column::new("name", px(150.)).subtitle("STRING"),
            _ => Column::new(format!("p{col:02}"), px(88.))
                .subtitle("INTEGER")
                .align_end(),
        })
        .collect()
}

/// The columns at the widths the person dragged them to.
fn sized_columns(widths: &[f32]) -> Vec<Column> {
    columns()
        .into_iter()
        .zip(widths)
        .map(|(mut column, width)| {
            column.width = px(*width);
            column
        })
        .collect()
}

/// A number with thousands separators.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The section: a list of fixed rows, a list of measured rows and a table, the
/// row count switch, the measuring button and its result.
pub fn lists(gallery: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let demo = &mut gallery.lists;
    if std::mem::take(&mut demo.measure_on_open) {
        demo.start_measuring();
        window.request_animation_frame();
    } else {
        demo.measure_frame(window);
    }

    let muted = theme.muted;
    let line = theme.line;
    let list = VirtualList::new("lists-list", &demo.list, move |ix, _, _| {
        let (number, words) = row_text(ix);
        MONO.apply(div())
            .size_full()
            .flex()
            .items_center()
            .gap_2()
            .px(px(8.))
            .child(number)
            .child(div().text_color(muted).child(words))
            .into_any_element()
    })
    .track_focus(&demo.list_focus);
    let notes = VirtualList::new("lists-notes", &demo.notes, move |ix, _, _| {
        let mut lines = note_lines(ix).into_iter();
        div()
            .w_full()
            .flex()
            .flex_col()
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(line)
            .children(lines.next())
            .children(lines.map(|text| div().text_color(muted).child(SMALL.text(text))))
            .into_any_element()
    })
    .track_focus(&demo.notes_focus);
    let gallery_entity = cx.entity().downgrade();
    let table = VirtualTable::new(
        "lists-table",
        &demo.table,
        sized_columns(&demo.table_widths),
        |row, col, _, _| {
            MONO.apply(div())
                .child(cell_text(row, col))
                .into_any_element()
        },
    )
    .selected(Some(2))
    .sorted(demo.table_sort)
    .on_header_click({
        let gallery = gallery_entity.clone();
        move |col, _, cx| {
            gallery
                .update(cx, |gallery, cx| {
                    let demo = &mut gallery.lists;
                    demo.table_sort = Some(match demo.table_sort {
                        Some((sorted, direction)) if sorted == col => (col, direction.reversed()),
                        _ => (col, SortDirection::Ascending),
                    });
                    gallery.demo.activated(format!("header {col}"));
                    cx.notify();
                })
                .ok();
        }
    })
    .on_resize(move |col, width, _, cx| {
        gallery_entity
            .update(cx, |gallery, cx| {
                if let Some(slot) = gallery.lists.table_widths.get_mut(col) {
                    *slot = f32::from(width);
                    cx.notify();
                }
            })
            .ok();
    })
    .track_focus(&demo.table_focus);

    let frame_box = |title: &'static str, child: AnyElement| {
        div()
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(muted).child(SMALL.text(title)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(8.))
                    .bg(theme.ground)
                    .border_1()
                    .border_color(theme.line)
                    .child(child),
            )
    };
    let count = demo.list.count();
    let in_view = match demo.list.visible_range() {
        Some(range) if !range.is_empty() => format!(
            "fixed rows {} to {} in view",
            thousands(range.start + 1),
            thousands(range.end)
        ),
        _ => "no rows in view".to_owned(),
    };
    let status = match (&demo.measuring, &demo.frame_stats) {
        (Some(_), _) => "Scrolling all three for two seconds…".to_owned(),
        (None, Some(stats)) => format!(
            "Frame time over {} frames: median {:.1} ms, 95th percentile {:.1} ms, longest {:.1} ms · {in_view}",
            stats.frames, stats.p50, stats.p95, stats.max
        ),
        (None, None) => format!(
            "{} rows in each, {COLUMNS} columns in the table · {in_view}. Click one, then use the arrows, Page Up, Page Down, Home and End.",
            thousands(count)
        ),
    };
    let measure = Button::new("lists-measure", "Measure scrolling")
        .kind(ButtonKind::Default)
        .on_click(cx.listener(|gallery, _, _, cx| {
            gallery.lists.start_measuring();
            gallery.demo.activated("button Measure scrolling");
            cx.notify();
        }));
    let counts = COUNTS
        .iter()
        .fold(SegmentedControl::new("lists-count"), |control, n| {
            control.option(Segment::new(thousands(*n)))
        })
        .selected(demo.count)
        .on_select(cx.listener(|gallery, index: &usize, _, cx| {
            gallery.lists.set_count(*index);
            gallery
                .demo
                .activated(format!("rows {}", thousands(COUNTS[*index])));
            cx.notify();
        }));

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(measure)
                .child(counts)
                .child(div().text_color(muted).child(SMALL.text(status))),
        )
        .child(
            div()
                .h(px(BOX_HEIGHT))
                .flex()
                .gap_4()
                .child(
                    frame_box("Fixed rows", list.into_any_element())
                        .w(px(300.))
                        .flex_none(),
                )
                .child(
                    frame_box("Measured rows", notes.into_any_element())
                        .w(px(300.))
                        .flex_none(),
                )
                .child(
                    frame_box("Table, sticky header", table.into_any_element())
                        .flex_1()
                        .min_w_0(),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_stats_take_nearest_ranks() {
        assert_eq!(FrameStats::from_intervals(&[]), None);
        let intervals: Vec<f32> = (1..=100).rev().map(|ms| ms as f32).collect();
        let stats = FrameStats::from_intervals(&intervals).expect("stats");
        assert_eq!(stats.frames, 100);
        assert_eq!(stats.p50, 50.);
        assert_eq!(stats.p95, 95.);
        assert_eq!(stats.max, 100.);
        let one = FrameStats::from_intervals(&[8.]).expect("stats");
        assert_eq!((one.p50, one.p95, one.max), (8., 8., 8.));
        assert_eq!(
            stats.line(),
            "LISTS frame_ms p50=50.0 p95=95.0 max=100.0 frames=100"
        );
    }

    #[test]
    fn sample_rows_are_numbered_and_columns_named() {
        assert_eq!(row_text(42).0, "row 00042");
        assert_eq!(cell_text(7, 0), "00007");
        assert_eq!(note_lines(0).len(), 1);
        assert_eq!(note_lines(2).len(), 3);
        assert_eq!(thousands(100_000), "100,000");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(0), "0");
        let columns = columns();
        assert_eq!(columns.len(), COLUMNS);
        assert!(columns[3].align_end && !columns[2].align_end);
    }

    mod drawn {
        use gpui::{TestAppContext, VisualTestContext};
        use relatitor_core::settings::ThemeChoice;

        use super::super::*;
        use crate::gallery::section_index;
        use crate::{theme, ui};

        fn open(
            choice: ThemeChoice,
            cx: &mut TestAppContext,
        ) -> (gpui::Entity<Gallery>, &mut VisualTestContext) {
            cx.update(|cx| {
                theme::init_for_tests(choice, cx);
                ui::init(cx);
            });
            let (gallery, cx) =
                cx.add_window_view(|window, cx| Gallery::new(section_index("lists"), window, cx));
            cx.run_until_parked();
            (gallery, cx)
        }

        #[gpui::test]
        fn the_section_draws_in_both_themes_and_changes_its_count(cx: &mut TestAppContext) {
            let (gallery, cx) = open(ThemeChoice::Light, cx);
            let in_view = |gallery: &gpui::Entity<Gallery>, cx: &mut VisualTestContext| {
                gallery.read_with(cx, |g, _| g.lists.list.visible_range())
            };
            // 420 px less the title, of 24 px rows.
            let range = in_view(&gallery, cx).expect("fixed rows");
            assert_eq!(range.start, 0);
            assert!((15..=17).contains(&range.end), "{range:?}");

            cx.update(|_, cx| theme::set_choice(ThemeChoice::Dark, cx));
            cx.run_until_parked();
            gallery.update(cx, |gallery, cx| {
                gallery.lists.set_count(3);
                cx.notify();
            });
            cx.run_until_parked();
            assert_eq!(in_view(&gallery, cx), Some(0..0));
            gallery.update(cx, |gallery, cx| {
                assert_eq!(gallery.lists.notes.count(), 0);
                gallery.lists.set_count(1);
                cx.notify();
            });
            cx.run_until_parked();
            gallery.read_with(cx, |gallery, _| {
                assert_eq!(gallery.lists.table.count(), 1_000);
                assert_eq!(gallery.lists.notes.count(), 1_000);
            });
        }
    }
}
