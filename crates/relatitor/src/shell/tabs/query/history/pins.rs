//! Pinned results (issue #29): the Pin button and the pinned tabs beside the
//! result tabs, and the view of a pinned result.
//!
//! A pin holds its `ResultSet` behind an `Arc` and a table entity drawn from
//! it. Nothing else holds either, so closing the pin frees the result. Pinning
//! moves the result out of the main view (`OpenDatabase::take_result`): it is
//! not copied.
//!
//! The table is the Table view's [`ResultTable`] (issue #25), made for the
//! pin's rows: sorting, selection, copy and export work in a pin as they do
//! in the Table view.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui::{AnyElement, AppContext as _, Context, Entity, IntoElement, div, prelude::*, px};
use relatitor_core::query::history::{MAX_PINS, clock_text, first_line};
use relatitor_core::query::{QueryOutput, ResultSummary, status_line, truncation_note};
use relatitor_core::result::ResultSet;
use relatitor_core::shell::{DatabaseId, ResultSlot};

use super::super::QueryTab;
use super::super::views::table::ResultTable;
use super::{nothing_to_pin_notice, too_many_pins_notice};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::Interaction;
use crate::ui::button::Button;
use crate::ui::interaction::Interactive;
use crate::ui::tab_bar::{TabBarKind, tab_look};

/// Which pin, within one database's Query tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PinId(pub u64);

/// One pinned result.
pub struct Pin {
    pub id: PinId,
    /// The statement as it was run.
    pub statement: String,
    /// When it was pinned.
    pub pinned_at: SystemTime,
    /// When the store it ran on was loaded: the snapshot it is of. A change of
    /// safe mode reads the store again (ADR-0048), so a pin can be of an
    /// earlier snapshot than the one open.
    pub snapshot_at: SystemTime,
    /// How long it took.
    pub took: Duration,
    /// Its counts, for the status words.
    pub summary: Option<ResultSummary>,
    /// The rows. Only the pin and its table hold them.
    pub result: Arc<ResultSet>,
    pub table: Entity<ResultTable>,
}

/// The label of a pinned tab: `Pinned · 14:02`.
pub fn pin_label(pin: &Pin) -> String {
    format!("Pinned · {}", clock_text(pin.pinned_at))
}

/// The pinned tabs, each with a close button, and the Pin button at the end
/// of the result tab row.
pub fn pin_bar(
    shell: &Shell,
    id: DatabaseId,
    tab: &QueryTab,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let shown = tab.history.shown_pin;
    let can_pin = matches!(
        shell.route.workspace().get(id).map(|db| db.result()),
        Some(ResultSlot::Ready(result)) if matches!(result.output, QueryOutput::Rows(_))
    );
    let full = tab.history.pins.len() >= MAX_PINS;
    let tabs = tab.history.pins.iter().map(|pin| {
        let pin_id = pin.id;
        let selected = shown == Some(pin_id);
        let label = div()
            .id(("pin-tab", pin_id.0))
            .debug_selector(move || format!("pin-tab-{}", pin_id.0))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(4.))
            .h(px(24.))
            .border_1()
            .rounded(px(5.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .child(icon(Icon::Pin).size(px(12.)))
            .child(pin_label(pin))
            .on_click(cx.listener(move |shell, _, _, cx| shell.show_pin(id, pin_id, cx)))
            .child(
                Button::icon_only(
                    ("close-pin", pin_id.0),
                    Icon::Close,
                    "Close the pinned result",
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    cx.stop_propagation();
                    shell.close_pin(id, pin_id, cx)
                })),
            );
        Interactive::Live
            .apply(
                SMALL.apply(label),
                |state: Interaction| tab_look(TabBarKind::Secondary, selected, state, &theme),
                &theme,
            )
            .into_any_element()
    });
    let tip = if full {
        "Close a pinned result first"
    } else {
        "Pin the result into its own tab"
    };
    div()
        .debug_selector(|| "query-pins".into())
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(4.))
        .children(tabs)
        .child(div().flex_1())
        .child(
            div()
                .id("query-pin")
                .debug_selector(|| "query-pin".into())
                .tooltip(crate::ui::tooltip::Tooltip::text(tip, None))
                .child(
                    Button::new("query-pin-button", "Pin")
                        .icon(Icon::Pin)
                        .disabled(!can_pin || full)
                        .on_click(cx.listener(move |shell, _, _, cx| shell.pin_result(id, cx))),
                ),
        )
        .into_any_element()
}

/// The view of a pinned result: its statement, when it was pinned and the
/// snapshot it is of, its status words, then its table.
pub fn pin_view(shell: &Shell, id: DatabaseId, pin: &Pin, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let current = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.session())
        .map(|session| session.snapshot_time());
    let snapshot = format!("snapshot of {}", clock_text(pin.snapshot_at));
    let earlier = current.is_some_and(|now| now != pin.snapshot_at);
    let summary = pin
        .summary
        .unwrap_or_else(|| ResultSummary::of(&pin.result));
    let words = {
        let line = status_line(&summary, pin.took);
        match truncation_note(&summary) {
            Some(note) => format!("{line} · {note}"),
            None => line,
        }
    };
    div()
        .id("pin-view")
        .debug_selector(|| "pin-view".into())
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(12.))
                .py(px(6.))
                .bg(theme.ground)
                .border_b_1()
                .border_color(theme.line)
                .child(
                    MONO.apply(div())
                        .truncate()
                        .child(first_line(&pin.statement)),
                )
                .child(
                    SMALL
                        .apply(div())
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(theme.muted)
                        .child(icon(Icon::Pin).size(px(12.)))
                        .child(format!("Pinned at {}", clock_text(pin.pinned_at)))
                        .child("·")
                        .child(snapshot)
                        .when(earlier, |this| {
                            this.child("·").child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(icon(Icon::Clock).size(px(12.)))
                                    .child("an earlier snapshot than the one open now"),
                            )
                        })
                        .child("·")
                        .child(words),
                ),
        )
        .child(div().flex_1().min_h_0().child(pin.table.clone()))
        .into_any_element()
}

impl Shell {
    /// Moves database `id`'s current rows into a pinned tab, and shows it. Refused
    /// with a notice at [`MAX_PINS`], or when the result has no rows.
    pub(in crate::shell) fn pin_result(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        let Some(tab) = self.query.get(id) else {
            return;
        };
        if tab.history.pins.len() >= MAX_PINS {
            self.set_query_notice(id, Some(too_many_pins_notice()), cx);
            return;
        }
        let has_rows = matches!(
            self.route.workspace().get(id).map(|db| db.result()),
            Some(ResultSlot::Ready(result)) if matches!(result.output, QueryOutput::Rows(_))
        );
        if !has_rows {
            self.set_query_notice(id, Some(nothing_to_pin_notice()), cx);
            return;
        }
        let Some(ResultSlot::Ready(result)) = self
            .route
            .workspace_mut()
            .get_mut(id)
            .map(|db| db.take_result())
        else {
            return;
        };
        let result = *result;
        let QueryOutput::Rows(rows) = result.output else {
            return;
        };
        let rows = Arc::new(rows);
        let shell = cx.entity().downgrade();
        let table = {
            let rows = rows.clone();
            cx.new(|cx| ResultTable::new(rows, id, shell, cx))
        };
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        let pin_id = PinId(tab.history.next_pin);
        tab.history.next_pin += 1;
        tab.history.pins.push(Pin {
            id: pin_id,
            statement: result.request.statement,
            pinned_at: SystemTime::now(),
            snapshot_at: result.snapshot_at,
            took: result.took,
            summary: tab.summary.take(),
            result: rows,
            table,
        });
        tab.history.shown_pin = Some(pin_id);
        tab.notice = None;
        // The main view is empty now: the views let go of what they drew.
        super::super::views::on_result(self, id, cx);
        cx.notify();
    }

    /// Shows pin `pin` of database `id` in the main view.
    fn show_pin(&mut self, id: DatabaseId, pin: PinId, cx: &mut Context<Shell>) {
        self.update_query_tab(id, cx, |tab, _| {
            if tab.history.pins.iter().any(|each| each.id == pin) {
                tab.history.shown_pin = Some(pin);
            }
        });
    }

    /// Closes pin `pin` of database `id`, dropping its result and its table.
    pub(in crate::shell) fn close_pin(
        &mut self,
        id: DatabaseId,
        pin: PinId,
        cx: &mut Context<Shell>,
    ) {
        self.update_query_tab(id, cx, |tab, _| {
            tab.history.pins.retain(|each| each.id != pin);
            if tab.history.shown_pin == Some(pin) {
                tab.history.shown_pin = None;
            }
        });
    }
}
