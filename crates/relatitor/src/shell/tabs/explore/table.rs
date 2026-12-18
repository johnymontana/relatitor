//! The Explore tab's Table lens (issue #337, ADR-0020, story L1): the
//! filter's nodes a page at a time, in the result table (issue #25), each
//! property a typed column.
//!
//! The core reads a page ([`table_page`]: [`TABLE_PAGE`] nodes in engine id
//! order, and the count) in one job with the session's safe mode and the
//! default guardrails' timeout, and lays it out as a table
//! ([`node_table`]). Previous and Next move a page; the line beside them
//! says where the page is, "1–1,000 of 3,965". A filter that changes starts
//! again at the first page.
//!
//! Selection is the database's one selection: a node chip selects its node
//! (`select_result_element`), and each frame the lens highlights the rows of
//! the nodes selected anywhere ([`ResultTable::select_rows_of`]), on the
//! graph, the map or in the inspector.

use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::explore::filter::Filter;
use relatitor_core::explore::graph::{
    LensQuery, LensRows, TABLE_PAGE, has_next_page, node_table, page_words, previous_skip,
    table_page, table_query,
};
use relatitor_core::graph::style::slot_map;
use relatitor_core::session::RunOptions;
use relatitor_core::settings::{LabelColours, Lens};
use relatitor_core::shell::DatabaseId;

use super::super::query::views::table::ResultTable;
use crate::icons::Icon;
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::progress::InlineProgress;

/// Where the page shown is: its first row, how many rows it has, and how
/// many nodes match in all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageAt {
    pub skip: usize,
    pub shown: usize,
    pub total: Option<u64>,
}

/// What the Table lens keeps between frames, for one open database.
pub struct TableLens {
    runner: Entity<QueryRunner<LensRows>>,
    /// The query last started and the snapshot it ran on (the re-run rule).
    ran_for: Option<(LensQuery, SystemTime)>,
    /// The first row of the page asked for, and the filter it is for: a new
    /// filter starts again at the first page.
    skip: usize,
    skip_for: Option<Filter>,
    /// The first row of the read running.
    reading_skip: usize,
    /// The table of the last page, and where it is.
    table: Option<Entity<ResultTable>>,
    page: Option<PageAt>,
    /// The node ids last highlighted, and the colours last given.
    mirrored: Option<Vec<String>>,
    coloured_for: Option<LabelColours>,
    _subscriptions: Vec<Subscription>,
}

impl TableLens {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let runner = cx.new(|_| QueryRunner::<LensRows>::new());
        let subscriptions = vec![
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    done(shell, id, cx);
                }
            }),
        ];
        Self {
            runner,
            ran_for: None,
            skip: 0,
            skip_for: None,
            reading_skip: 0,
            table: None,
            page: None,
            mirrored: None,
            coloured_for: None,
            _subscriptions: subscriptions,
        }
    }

    /// The query the lens last started.
    pub(super) fn ran_for(&self) -> Option<&LensQuery> {
        self.ran_for.as_ref().map(|(query, _)| query)
    }

    /// Whether the lens has read, or is reading, the page asked for of
    /// `filter`.
    pub(super) fn read_for(&self, filter: &Filter) -> bool {
        let skip = if self.skip_for.as_ref() == Some(filter) {
            self.skip
        } else {
            0
        };
        table_query(filter, skip).ok().as_ref() == self.ran_for()
    }

    pub(super) fn match_count(&self, snapshot: SystemTime, cx: &gpui::App) -> Option<u64> {
        super::ready_snapshot(
            self.ran_for.as_ref()?.1,
            snapshot,
            self.runner.read(cx).state(),
        )
        .then(|| self.page()?.total)
        .flatten()
    }

    /// Whether a read is running.
    pub(super) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    /// The table of the page shown.
    pub(super) fn table(&self) -> Option<&Entity<ResultTable>> {
        self.table.as_ref()
    }

    /// Where the page shown is.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn page(&self) -> Option<PageAt> {
        self.page
    }
}

/// After the frame, while the Table lens of `id` shows: reads the page again
/// when the filter, the page or the snapshot changed, and brings the colours
/// and the highlighted rows in step with the database.
pub(super) fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some((Some(filter), snapshot)) = super::lens_input(shell, id, Lens::Table) else {
        return;
    };
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.table) else {
        return;
    };
    if lens.skip_for.as_ref() != Some(&filter) {
        lens.skip = 0;
        lens.skip_for = Some(filter.clone());
    }
    let skip = lens.skip;
    let Ok(query) = table_query(&filter, skip) else {
        return;
    };
    let key = (query, snapshot);
    if lens.ran_for.as_ref() != Some(&key) {
        let runner = lens.runner.clone();
        if runner.read(cx).is_busy() {
            runner.update(cx, |r, cx| r.stop(cx));
            return;
        }
        let defaults = shell.default_guardrails();
        let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let options = RunOptions::for_profile(&defaults);
        let query = key.0.clone();
        let started = runner.update(cx, |r, cx| {
            r.start(cx, || table_page(session, query, options))
        });
        if started.is_ok()
            && let Some(tab) = shell.explore.get_mut(id)
        {
            tab.table.ran_for = Some(key);
            tab.table.reading_skip = skip;
        }
        cx.notify();
        return;
    }
    restyle(shell, id, cx);
    sync_selection(shell, id, cx);
}

/// A page ended: it becomes the table shown.
fn done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let weak = cx.entity().downgrade();
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.table) else {
        return;
    };
    let (state, rows) = lens
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let (RunState::Finished { .. }, Some(rows)) = (state, rows) else {
        cx.notify();
        return;
    };
    let table_rows = node_table(&rows.rows);
    lens.page = Some(PageAt {
        skip: lens.reading_skip,
        shown: table_rows.rows.len(),
        total: rows.total,
    });
    lens.table = Some(cx.new(|cx| ResultTable::new(Arc::new(table_rows), id, weak, cx)));
    lens.mirrored = None;
    lens.coloured_for = None;
    restyle(shell, id, cx);
    sync_selection(shell, id, cx);
    cx.notify();
}

/// Colours the chips from the database's label colours when they changed.
fn restyle(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(colours) = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.label_colours())
        .cloned()
    else {
        return;
    };
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.table) else {
        return;
    };
    if lens.coloured_for.as_ref() == Some(&colours) {
        return;
    }
    let Some(table) = lens.table.clone() else {
        return;
    };
    let slots = Rc::new(slot_map(&colours));
    lens.coloured_for = Some(colours);
    table.update(cx, |table, cx| table.set_slots(slots, cx));
}

/// Highlights the rows of the nodes database `id` has selected, when that
/// changed.
pub(super) fn sync_selection(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let ids = super::selected_node_ids(shell, id);
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.table) else {
        return;
    };
    if lens.mirrored.as_ref() == Some(&ids) {
        return;
    }
    let Some(table) = lens.table.clone() else {
        return;
    };
    table.update(cx, |table, cx| table.select_rows_of(&ids, cx));
    lens.mirrored = Some(ids);
}

impl Shell {
    /// Shows the next page of the Table lens of `id`, or the one before.
    /// Refused, returning false, when there is none or a page is reading.
    pub(crate) fn explore_table_page(
        &mut self,
        id: DatabaseId,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(lens) = self.explore.get_mut(id).map(|tab| &mut tab.table) else {
            return false;
        };
        let Some(page) = lens.page else {
            return false;
        };
        if lens.runner.read(cx).is_busy() {
            return false;
        }
        let next = if forward {
            if !has_next_page(page.skip, page.shown, page.total) {
                return false;
            }
            page.skip + TABLE_PAGE
        } else {
            if page.skip == 0 {
                return false;
            }
            previous_skip(page.skip)
        };
        lens.skip = next;
        cx.notify();
        true
    }
}

/// The paging row under the table: Previous, where the page is, and Next.
fn pager(lens: &TableLens, page: PageAt, cx: &mut Context<Shell>, id: DatabaseId) -> AnyElement {
    let theme = cx.theme().clone();
    let busy = lens.is_busy(cx);
    let has_previous = page.skip > 0 && !busy;
    let has_next = has_next_page(page.skip, page.shown, page.total) && !busy;
    div()
        .debug_selector(|| "explore-table-pager".into())
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(6.))
        .border_t_1()
        .border_color(theme.line)
        .child(
            Button::new("explore-table-previous", "Previous")
                .icon(Icon::ChevronLeft)
                .disabled(!has_previous)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.explore_table_page(id, false, cx);
                })),
        )
        .child(
            SMALL
                .apply(div())
                .debug_selector(|| "explore-table-page".into())
                .text_color(theme.muted)
                .child(page_words(page.skip, page.shown, page.total)),
        )
        .child(
            Button::new("explore-table-next", "Next")
                .icon(Icon::ChevronRight)
                .disabled(!has_next)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.explore_table_page(id, true, cx);
                })),
        )
        .into_any_element()
}

pub(super) fn render(
    shell: &Shell,
    id: DatabaseId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    cx.defer_in(window, move |shell, _, cx| prepare(shell, id, cx));
    let Some(filter) = shell.explore_frame(id).and_then(|f| f.filter()) else {
        return super::choose_a_label(Lens::Table);
    };
    if let Err(err) = table_query(filter, 0) {
        return super::filter_failed(&err);
    }
    let Some(lens) = shell.explore.get(id).map(|tab| &tab.table) else {
        return super::choose_a_label(Lens::Table);
    };
    let state = lens.runner.read(cx).state().clone();
    let failure = super::read_failure(&state);
    let content = match (lens.table.clone(), lens.page, failure) {
        (_, _, Some(reason)) => super::lens_empty(
            "explore-table-failed",
            EmptyState::new(Icon::Warning, "The page could not be read").message(reason),
        ),
        (Some(table), Some(page), None) => div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .child(div().flex_1().min_h_0().child(table))
            .child(pager(lens, page, cx, id))
            .into_any_element(),
        _ => super::super::placeholder_element(
            div()
                .debug_selector(|| "explore-table-reading".into())
                .child(InlineProgress::new(
                    "explore-table-progress",
                    "Reading the nodes…",
                ))
                .into_any_element(),
        ),
    };
    div()
        .id("explore-table-lens")
        .debug_selector(|| "explore-table-lens".into())
        .size_full()
        .flex()
        .flex_col()
        .min_h_0()
        .child(content)
        .into_any_element()
}
