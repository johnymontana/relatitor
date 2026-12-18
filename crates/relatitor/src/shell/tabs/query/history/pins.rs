//! Pinned results (issue #29): the Pin button at the end of the result tabs,
//! the pinned tabs in a row of their own under them (issue #310), and the
//! view of a pinned result.
//!
//! A pin takes the displayed [`ResultTable`] and shares its rows. It keeps
//! the successful request, sort order, selection and neighbour formatting
//! even when the latest attempt failed. Closing it releases the table.

use std::time::{Duration, SystemTime};

use gpui::{AnyElement, Context, Entity, IntoElement, div, prelude::*, px};
use relatitor_core::query::history::{clock_text, first_line, pins_to_drop};
use relatitor_core::query::{QueryRequest, ResultSummary, status_line, truncation_note};
use relatitor_core::shell::{DatabaseId, OpenDatabase, ResultSlot};

use super::super::QueryTab;
use super::super::views::table::ResultTable;
use super::{nothing_to_pin_notice, replaced_oldest_pin_notice};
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
    /// The statement, parameters and guardrails that produced these rows.
    pub request: QueryRequest,
    /// When it was pinned.
    pub pinned_at: SystemTime,
    /// When the store it ran on was loaded: the snapshot it is of. A change of
    /// safe mode reads the store again (ADR-0048), so a pin can be of an
    /// earlier snapshot than the one open.
    pub snapshot_at: SystemTime,
    /// A commit on this same writer doesn't change its opening time.
    pub before_commit: bool,
    /// How long it took.
    pub took: Duration,
    /// Its counts, for the status words.
    pub summary: ResultSummary,
    /// The displayed table owns the pinned rows and their presentation state.
    pub table: Entity<ResultTable>,
}

#[cfg(test)]
impl Pin {
    pub(in crate::shell) fn result<'a>(
        &self,
        cx: &'a gpui::App,
    ) -> &'a std::sync::Arc<relatitor_core::result::ResultSet> {
        &self.table.read(cx).result
    }
}

/// The name of a pinned tab, for its tooltip: `Pinned · 14:02`.
pub fn pin_label(pin: &Pin) -> String {
    format!("Pinned · {}", clock_text(pin.pinned_at))
}

/// The words on a pinned tab: the time it was pinned, `14:02`. The pin icon
/// before it says it is a pin, and the tooltip names it in full (issue #310).
pub fn pin_tab_label(pin: &Pin) -> String {
    clock_text(pin.pinned_at)
}

/// The longest statement line a pin's tooltip shows, in characters.
const TOOLTIP_STATEMENT_CHARS: usize = 80;

/// The tooltip of a pinned tab: its name, then the first line of its
/// statement: `Pinned · 14:02 · RETURN 1 AS n`.
pub fn pin_tooltip(pin: &Pin) -> String {
    tooltip_text(&pin_label(pin), &pin.request.statement)
}

/// `label · statement`, with the statement's first line cut with `…` past
/// [`TOOLTIP_STATEMENT_CHARS`].
pub fn tooltip_text(label: &str, statement: &str) -> String {
    let line = first_line(statement);
    let line = if line.chars().count() > TOOLTIP_STATEMENT_CHARS {
        let cut: String = line.chars().take(TOOLTIP_STATEMENT_CHARS - 1).collect();
        format!("{}…", cut.trim_end())
    } else {
        line
    };
    format!("{label} · {line}")
}

fn can_pin(db: &OpenDatabase, tab: &QueryTab) -> bool {
    tab.history.shown_pin.is_none()
        && tab.summary.is_some()
        && tab.views.table.table.is_some()
        && matches!(db.result(), ResultSlot::Ready(result) if result.output.rows().is_some())
}

/// The Pin button, at the right of the result tab row.
pub fn pin_button(db: &OpenDatabase, tab: &QueryTab, cx: &mut Context<Shell>) -> AnyElement {
    let id = db.id();
    div()
        .id("query-pin")
        .debug_selector(|| "query-pin".into())
        .flex_none()
        .tooltip(crate::ui::tooltip::Tooltip::text(
            "Pin the result into its own tab",
            None,
        ))
        .child(
            Button::new("query-pin-button", "Pin")
                .icon(Icon::Pin)
                .disabled(!can_pin(db, tab))
                .on_click(cx.listener(move |shell, _, _, cx| shell.pin_result(id, cx))),
        )
        .into_any_element()
}

/// The pinned tabs, each with a close button, in a row of their own under the
/// result tabs; `None` when nothing is pinned.
///
/// Each tab keeps its whole width and shows the time it was pinned, so five
/// pins stay readable in a narrow centre column. Should they not fit on one
/// line, the row wraps rather than cutting a label (issue #310).
pub fn pin_row(tab: &QueryTab, id: DatabaseId, cx: &mut Context<Shell>) -> Option<AnyElement> {
    if tab.history.pins.is_empty() {
        return None;
    }
    let theme = cx.theme().clone();
    let shown = tab.history.shown_pin;
    let tabs = tab.history.pins.iter().map(|pin| {
        let pin_id = pin.id;
        let selected = shown == Some(pin_id);
        let label = div()
            .id(("pin-tab", pin_id.0))
            .debug_selector(move || format!("pin-tab-{}", pin_id.0))
            .tooltip(crate::ui::tooltip::Tooltip::text(pin_tooltip(pin), None))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(4.))
            .h(px(24.))
            .border_1()
            .rounded(px(5.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .child(div().flex_none().child(icon(Icon::Pin).size(px(12.))))
            .child(
                div()
                    .debug_selector(move || format!("pin-tab-label-{}", pin_id.0))
                    .flex_none()
                    .whitespace_nowrap()
                    .child(pin_tab_label(pin)),
            )
            .on_click(cx.listener(move |shell, _, _, cx| shell.show_pin(id, pin_id, cx)))
            .child(
                div().flex_none().child(
                    Button::icon_only(
                        ("close-pin", pin_id.0),
                        Icon::Close,
                        "Close the pinned result",
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        cx.stop_propagation();
                        shell.close_pin(id, pin_id, cx)
                    })),
                ),
            );
        Interactive::Live
            .apply(
                SMALL.apply(label),
                |state: Interaction| tab_look(TabBarKind::Secondary, selected, state, &theme),
                &theme,
            )
            .into_any_element()
    });
    Some(
        div()
            .debug_selector(|| "query-pins".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .children(tabs)
            .into_any_element(),
    )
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
    let earlier = pin.before_commit || current.is_some_and(|now| now != pin.snapshot_at);
    let words = {
        let line = status_line(&pin.summary, pin.took);
        match truncation_note(&pin.summary) {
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
                        .child(first_line(&pin.request.statement)),
                )
                .child(
                    SMALL
                        .apply(div())
                        .flex()
                        .items_center()
                        .flex_wrap()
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
                                    .debug_selector(|| "pin-historical".into())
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
    /// Moves database `id`'s current rows into a pinned tab, and shows it. With
    /// [`MAX_PINS`](relatitor_core::query::history::MAX_PINS) pinned already,
    /// the oldest pin is closed first and the notice says so (issue #280).
    /// Refused with a notice when the result has no rows; then no pin closes.
    pub(in crate::shell) fn pin_result(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        let (Some(db), Some(tab)) = (
            self.route.workspace_mut().get_mut(id),
            self.query.get_mut(id),
        ) else {
            return;
        };
        if !can_pin(db, tab) {
            self.set_query_notice(id, Some(nothing_to_pin_notice()), cx);
            return;
        }
        let ResultSlot::Ready(result) = db.take_result() else {
            return;
        };
        let table = tab.views.table.table.take().expect("checked by can_pin");
        // Pins are pushed in the order they are made, so the oldest is first.
        // Dropping a pin drops its result and its table. A pin shown that is
        // closed here is replaced below by the new one. The notice names the
        // oldest of those closed.
        let drop = pins_to_drop(tab.history.pins.len()).min(tab.history.pins.len());
        let replaced = tab
            .history
            .pins
            .drain(..drop)
            .next()
            .map(|oldest| oldest.pinned_at);
        let pin_id = PinId(tab.history.next_pin);
        tab.history.next_pin += 1;
        tab.history.pins.push(Pin {
            id: pin_id,
            request: result.request,
            pinned_at: SystemTime::now(),
            snapshot_at: result.snapshot_at,
            before_commit: false,
            took: result.took,
            summary: tab.summary.take().expect("checked by can_pin"),
            table,
        });
        tab.history.shown_pin = Some(pin_id);
        tab.empty = super::super::status_line::EmptyReason::Pinned;
        tab.notice = replaced.map(replaced_oldest_pin_notice);
        // The main view is empty now: the views let go of what they drew.
        super::super::views::on_result(self, id, None, cx);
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
