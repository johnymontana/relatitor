//! The History section of the Query sidebar: search, Clear (asked twice), and
//! one row per statement, newest first. A click loads the statement and the
//! parameter values it kept into the editor; nothing runs.

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};
use relatitor_core::result::group_thousands;
use relatitor_core::settings::HistoryOutcome;
use relatitor_core::shell::OpenState;

use super::{HistoryRow, ROW_HEIGHT};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};
use crate::ui::Interaction;
use crate::ui::button::{Button, ButtonKind};
use crate::ui::interaction::Interactive;
use crate::ui::list_row::row_look;
use crate::ui::section_caption::SectionCaption;
use crate::ui::virtual_list::VirtualList;

/// How the outcome of an entry that did not succeed is marked: an icon and a
/// word in a status colour, never the colour alone. `None` for success, which
/// needs no mark.
pub fn outcome_mark(outcome: &HistoryOutcome) -> Option<Icon> {
    match outcome {
        HistoryOutcome::Succeeded => None,
        HistoryOutcome::Failed { .. } => Some(Icon::Warning),
        HistoryOutcome::Cancelled => Some(Icon::Stop),
        HistoryOutcome::TimedOut => Some(Icon::Clock),
    }
}

/// The words of the Clear confirmation: `Clear 123 entries?`.
pub fn confirm_words(count: usize) -> String {
    let noun = if count == 1 { "entry" } else { "entries" };
    format!("Clear {} {noun}?", group_thousands(count))
}

fn muted_line(text: impl Into<String>, theme: &Theme) -> AnyElement {
    SMALL
        .apply(div())
        .px(px(12.))
        .pb(px(4.))
        .text_color(theme.muted)
        .child(text.into())
        .into_any_element()
}

/// The History section for the database showing.
pub(in crate::shell) fn sidebar_section(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let caption = SectionCaption::new("History");
    let Some(db) = shell
        .route
        .workspace()
        .active()
        .filter(|db| db.state() == &OpenState::Open)
    else {
        return div()
            .flex()
            .flex_col()
            .child(caption)
            .child(muted_line("Open a database to see its history.", &theme))
            .into_any_element();
    };
    let id = db.id();
    let Some(tab) = shell.query.get(id) else {
        return div()
            .flex()
            .flex_col()
            .child(caption)
            .child(muted_line(
                "Statements run in Query are listed here.",
                &theme,
            ))
            .into_any_element();
    };
    let history = &tab.history;
    let total = history.entries.len();
    let caption = caption.count(total as u64).end(
        Button::icon_only("history-clear", Icon::Trash, "Clear the history")
            .disabled(total == 0)
            .on_click(cx.listener(move |shell, _, _, cx| shell.ask_to_clear_history(id, cx))),
    );
    let confirm =
        history.confirming_clear().then(|| {
            div()
                .debug_selector(|| "history-confirm-clear".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .pb(px(6.))
                .child(SMALL.apply(div()).flex_1().child(confirm_words(total)))
                .child(
                    Button::new("history-clear-confirm", "Clear")
                        .kind(ButtonKind::Danger)
                        .on_click(cx.listener(move |shell, _, _, cx| shell.clear_history(id, cx))),
                )
                .child(Button::new("history-clear-cancel", "Cancel").on_click(
                    cx.listener(move |shell, _, _, cx| shell.cancel_clear_history(id, cx)),
                ))
        });
    let body = if !history.loaded {
        muted_line("Reading the history…", &theme)
    } else if total == 0 {
        muted_line("Statements run in Query are listed here.", &theme)
    } else if history.rows.is_empty() {
        muted_line("No statement matches the search.", &theme)
    } else {
        let rows = history.rows.clone();
        let shell_entity = cx.entity().downgrade();
        div()
            .debug_selector(|| "history-list".into())
            .h(px(ROW_HEIGHT * rows.len().min(12) as f32))
            .min_h(px(ROW_HEIGHT))
            .child(VirtualList::new(
                "history-list",
                &history.list,
                move |ix, _, cx| {
                    let Some(row) = rows.get(ix) else {
                        return div().into_any_element();
                    };
                    let index = row.index;
                    let shell_entity = shell_entity.clone();
                    history_row(row, &cx.theme().clone(), move |cx| {
                        shell_entity
                            .update(cx, |shell, cx| shell.open_history_entry(id, index, cx))
                            .ok();
                    })
                },
            ))
            .into_any_element()
    };
    div()
        .debug_selector(|| "history-section".into())
        .flex()
        .flex_col()
        .child(caption)
        .when_some(confirm, |this, confirm| this.child(confirm))
        .child(div().px(px(8.)).pb(px(6.)).child(history.search.clone()))
        .child(body)
        .into_any_element()
}

/// One row: the statement's first line in Fira Code, then when it ran, how
/// long, and what came back or how it ended.
fn history_row(
    row: &HistoryRow,
    theme: &Theme,
    on_click: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let mark = outcome_mark(&row.outcome);
    let status = match row.outcome {
        HistoryOutcome::Failed { .. } => theme.danger,
        HistoryOutcome::TimedOut | HistoryOutcome::Cancelled => theme.warn,
        HistoryOutcome::Succeeded => theme.muted,
    };
    let element = div()
        .id(("history-row", row.index))
        .debug_selector({
            let index = row.index;
            move || format!("history-row-{index}")
        })
        .flex()
        .flex_col()
        .justify_center()
        .h(px(ROW_HEIGHT - 2.))
        .mx(px(4.))
        .px(px(8.))
        .rounded(px(4.))
        .border_1()
        .child(
            MONO.apply(div())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(row.line.clone()),
        )
        .child(
            SMALL
                .apply(div())
                .flex()
                .items_center()
                .gap(px(4.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(theme.muted)
                .child(row.when.clone())
                .child("·")
                .when_some(mark, |this, mark| {
                    this.child(
                        div()
                            .flex_none()
                            .text_color(status)
                            .child(icon(mark).size(px(12.))),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .text_ellipsis()
                        .when(mark.is_some(), |this| this.text_color(status))
                        .child(row.words.clone()),
                ),
        );
    Interactive::Live
        .apply(
            element,
            |state: Interaction| row_look(false, state, theme),
            theme,
        )
        .on_click(move |_, _, cx| on_click(cx))
        .into_any_element()
}
