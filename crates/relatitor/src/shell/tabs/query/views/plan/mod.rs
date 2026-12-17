//! The Plan view of a result (issue #27): the operator tree on the left, the
//! engine's notifications with their remedies on the right, and the plan's
//! status words above them.
//!
//! ```text
//! ┌ plan with 2 operators · 1 notification · 3 ms ─────────────────────────┐
//! │ ProduceResults  2 item(s)                 │ ⓘ Information            │
//! │ est. 30                                   │ Cartesian product        │
//! │ └ Expand  (b:Company), (a:Person)  ⚠ Warn │ description, remedy      │
//! │   est. 30                                 │                          │
//! └───────────────────────────────────────────┴──────────────────────────┘
//! ```
//!
//! Explain plans a statement without running it; Profile runs it, so its
//! operators also carry the rows they produced, their store reads and their
//! time. A notification that names an operator marks it with the warning
//! icon, the word "Warning" and the warning colour, as the engine's own plan
//! table lists it under "Warnings"; clicking the notification highlights the
//! operator and scrolls the tree to it. A remedy that is a statement
//! ([`Notification::remedy_statement`]) can be copied into the editor or to
//! the clipboard. Nothing here ever runs a remedy.

mod notifications;
mod tree;

#[cfg(test)]
mod tests;

use gpui::{AnyElement, ClipboardItem, Context, ScrollHandle, Window, div, prelude::*, px};
use relatitor_core::query::{QueryResult, plan_line};
use relatitor_core::result::Notification;
use relatitor_core::shell::{DatabaseId, ResultSlot};

use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::empty_state::EmptyState;

/// The width of the notifications column.
const NOTIFICATIONS_WIDTH: f32 = 320.;

/// What the Plan view keeps between frames.
#[derive(Default)]
pub struct PlanView {
    /// The operator highlighted by a click on a notification or a row, by its
    /// id in the plan.
    pub highlighted: Option<usize>,
    /// The operator tree's scroll position, so a click can bring an operator
    /// into view.
    tree_scroll: ScrollHandle,
}

/// Database `id` has a new result in `db.result()`: nothing is highlighted
/// and the tree starts at the top.
pub fn on_result(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if let Some(tab) = shell.query.get_mut(id) {
        tab.views.plan = PlanView::default();
        cx.notify();
    }
}

pub fn render(
    shell: &Shell,
    id: DatabaseId,
    result: &QueryResult,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let Some(plan) = result.output.plan() else {
        return crate::shell::pages::placeholder(
            EmptyState::new(Icon::Plan, "No plan for this result")
                .message("Explain or Profile the statement to see its plan."),
        );
    };
    let Some(view) = shell.query.get(id).map(|tab| &tab.views.plan) else {
        return div().into_any_element();
    };
    let theme = cx.theme().clone();
    let notifications = result.output.notifications();
    let words = plan_line(plan, notifications.len(), result.took);
    let tree = tree::render(id, plan, notifications, view, &theme, cx);
    let notes = notifications::render(id, plan, notifications, view, &theme, cx);
    div()
        .debug_selector(|| "plan-view".into())
        .size_full()
        .flex()
        .flex_col()
        .min_h_0()
        .bg(theme.ground)
        .child(
            SMALL
                .apply(div())
                .debug_selector(|| "plan-line".into())
                .flex_none()
                .px(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(theme.line)
                .text_color(theme.muted)
                .child(words),
        )
        .child(
            div().flex().flex_1().min_h_0().child(tree).child(
                div()
                    .flex_none()
                    .w(px(NOTIFICATIONS_WIDTH))
                    .h_full()
                    .border_l_1()
                    .border_color(theme.line)
                    .child(notes),
            ),
        )
        .into_any_element()
}

/// The operators that notifications name, with the notifications naming
/// each, in the order the notifications came.
pub(super) fn marks(notifications: &[Notification]) -> Vec<(usize, Vec<&Notification>)> {
    let mut marks: Vec<(usize, Vec<&Notification>)> = Vec::new();
    for note in notifications {
        let Some(op) = note.operator_id else {
            continue;
        };
        match marks.iter_mut().find(|(id, _)| *id == op) {
            Some((_, notes)) => notes.push(note),
            None => marks.push((op, vec![note])),
        }
    }
    marks
}

/// Whether text inserted at byte `at` of `text` starts on a line of its own:
/// at the start, or just after a line break.
pub(super) fn at_line_start(text: &str, at: usize) -> bool {
    at == 0 || text.get(..at).is_some_and(|before| before.ends_with('\n'))
}

impl Shell {
    /// Highlights operator `operator` in database `id`'s Plan view and scrolls
    /// the operator tree to it. A notification's click and an operator row's
    /// click both call this.
    pub(super) fn highlight_plan_operator(
        &mut self,
        id: DatabaseId,
        operator: usize,
        cx: &mut Context<Shell>,
    ) {
        let index = match self
            .route
            .workspace()
            .get(id)
            .map(|db| db.displayed_result())
        {
            Some(ResultSlot::Ready(result)) => result
                .output
                .plan()
                .and_then(|plan| plan.rows().iter().position(|r| r.operator_id == operator)),
            _ => None,
        };
        let Some(index) = index else {
            return;
        };
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.plan.highlighted = Some(operator);
            tab.views.plan.tree_scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    /// Puts a remedy's `statement` into database `id`'s editor at the cursor,
    /// on a line of its own, as one edit that can be undone. Nothing runs.
    pub(super) fn copy_remedy_to_editor(
        &mut self,
        id: DatabaseId,
        statement: &str,
        cx: &mut Context<Shell>,
    ) {
        let Some(editor) = self.query.get(id).map(|tab| tab.editor.clone()) else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let at = editor.selection().start;
            let text = if at_line_start(editor.text(), at) {
                statement.to_owned()
            } else {
                format!("\n{statement}")
            };
            editor.insert_at_cursor(&text, cx);
        });
        cx.notify();
    }
}

/// Puts a remedy's `statement` on the clipboard.
fn copy_remedy(statement: &str, cx: &mut gpui::App) {
    cx.write_to_clipboard(ClipboardItem::new_string(statement.to_owned()));
}
