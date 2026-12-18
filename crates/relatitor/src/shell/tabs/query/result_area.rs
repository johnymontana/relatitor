//! Select the result body and compose its tabs, pins and provenance strip.
use super::{QueryTab, ResultView, ToggleResultStatement, history, status_line, views};
use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::ui::empty_state::EmptyState;
use crate::ui::tab_bar::{Tab, TabBar, TabBarKind};
use gpui::{AnyElement, Context, Window, div, prelude::*, px};
use relatitor_core::shell::{DatabaseTab, OpenDatabase, ResultSlot};

pub(super) fn render(
    shell: &Shell,
    db: &OpenDatabase,
    tab: &QueryTab,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let id = db.id();
    let theme = cx.theme().clone();
    let shell_entity = cx.entity().downgrade();
    // A pinned result showing takes the main view; no result tab is selected.
    let pinned = tab.history.shown();
    let selected = match pinned {
        Some(_) => usize::MAX,
        None => ResultView::ALL
            .iter()
            .position(|view| *view == tab.view)
            .unwrap_or(0),
    };
    let tab_bar = ResultView::ALL
        .iter()
        .fold(
            TabBar::new("result-tabs", TabBarKind::Secondary),
            |bar, view| bar.tab(Tab::new(view.title()).icon(view.icon())),
        )
        .selected(selected)
        .on_select(move |index, _, cx| {
            if let Some(view) = ResultView::ALL.get(*index).copied() {
                shell_entity
                    .update(cx, |shell, cx| shell.show_result_view(id, view, cx))
                    .ok();
            }
        });
    // Pin sits at the right of the result tabs; the pinned tabs have a row of
    // their own under them, so their times stay readable (issue #310).
    let result_tabs = div()
        .debug_selector(|| "query-result-row".into())
        .flex()
        .items_center()
        .gap(px(8.))
        .child(tab_bar)
        .child(div().flex_1())
        .child(history::pin_button(db, tab, cx));
    let pin_row = history::pin_row(tab, id, cx);
    let strip = status_line::last_result(db, tab, cx);
    let result = match (pinned, db.result(), db.query_failure()) {
        (Some(pin), _, _) => history::pin_view(shell, id, pin, cx),
        (None, ResultSlot::Ready(result), _) => {
            views::render(tab.view, shell, id, result, window, cx)
        }
        (None, ResultSlot::Empty, Some(failure)) => {
            super::super::graph_or(shell, DatabaseTab::Query, || {
                crate::shell::pages::placeholder(
                    EmptyState::new(
                        Icon::Warning,
                        format!("{} did not complete", failure.request.kind.title()),
                    )
                    .message(if tab.editor.read(cx).syntax_error().is_none() {
                        "The notice above the result says why."
                    } else {
                        "Check the statement in the editor and run it again."
                    }),
                )
            })
        }
        (None, ResultSlot::Empty, None) if tab.runner.read(cx).is_busy() => {
            super::super::graph_or(shell, DatabaseTab::Query, || {
                crate::shell::pages::placeholder(
                    EmptyState::new(Icon::Clock, RUNNING_TITLE).message(running_hint()),
                )
            })
        }
        (None, ResultSlot::Empty, None) if shell.edits.stage(id).is_some() => {
            views::graph::render(shell, id, window, cx)
        }
        (None, ResultSlot::Empty, None) => {
            super::super::graph_or(shell, DatabaseTab::Query, || {
                crate::shell::pages::placeholder(
                    EmptyState::new(Icon::Code, "Run a statement to see its result")
                        .message(run_hint()),
                )
            })
        }
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(
            div()
                .flex_none()
                .px(px(12.))
                .pt(px(6.))
                .bg(theme.ground)
                .child(result_tabs)
                .when_some(pin_row, |this, row| this.child(div().pt(px(4.)).child(row))),
        )
        .when_some(strip, |this, strip| {
            this.on_action(cx.listener(move |shell, _: &ToggleResultStatement, _, cx| {
                shell.toggle_result_statement(id, cx)
            }))
            .child(strip)
        })
        .child(div().flex_1().min_h_0().child(result))
        .into_any_element()
}

/// The words under the empty result, with Run's keys from the action registry.
fn run_hint() -> String {
    let keys = crate::shell::registry()
        .shortcut_label("query.run")
        .map(|keys| format!(" with {keys}"))
        .unwrap_or_default();
    format!("Run{keys} in the editor, or the Run button. Explain plans it without running it.")
}

/// What the result area says while the first statement runs, in place of
/// the hint to run one (issue #39).
pub(super) const RUNNING_TITLE: &str = "Running the statement";

/// The words under [`RUNNING_TITLE`], with Stop's keys from the action
/// registry when it has some.
pub(super) fn running_hint() -> String {
    let keys = crate::shell::registry()
        .shortcut_label("query.stop")
        .map(|keys| format!(" ({keys})"))
        .unwrap_or_default();
    format!("Its result shows here when it ends. Stop{keys} ends it.")
}
