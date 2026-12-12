//! The notifications beside the operator tree: one card each, with its
//! severity, title, description and remedy. A remedy that is a statement can
//! be copied into the editor or to the clipboard; it is never run.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use relatitor_core::result::{Notification, Plan, Severity};
use relatitor_core::shell::DatabaseId;

use super::{PlanView, copy_remedy};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::section_caption::SectionCaption;

/// The icon and the word for a severity: a status colour always comes with
/// both.
pub fn severity_look(severity: Severity) -> (Icon, &'static str) {
    match severity {
        Severity::Warning => (Icon::Warning, "Warning"),
        Severity::Information => (Icon::Info, "Information"),
    }
}

pub fn render(
    id: DatabaseId,
    plan: &Plan,
    notifications: &[Notification],
    view: &PlanView,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let cards = notifications
        .iter()
        .enumerate()
        .map(|(at, note)| card(id, at, note, plan, view, theme, cx));
    div()
        .id("plan-notifications")
        .debug_selector(|| "plan-notifications".into())
        .size_full()
        .overflow_y_scroll()
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(SectionCaption::new("Notifications").count(notifications.len() as u64))
        .when(notifications.is_empty(), |this| {
            this.child(
                SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .child("The engine had nothing to say about this plan."),
            )
        })
        .children(cards)
        .into_any_element()
}

fn card(
    id: DatabaseId,
    at: usize,
    note: &Notification,
    plan: &Plan,
    view: &PlanView,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let (severity_icon, severity_word) = severity_look(note.severity);
    let severity_colour = if note.is_warning() {
        theme.warn
    } else {
        theme.muted
    };
    let operator = note
        .operator_id
        .and_then(|op| plan.operator(op).map(|o| (op, o.name.clone())));
    let selected = operator.is_some() && view.highlighted == note.operator_id;
    let statement = note.remedy_statement().map(str::to_owned);
    div()
        .id(("plan-notification", at))
        .debug_selector(move || format!("plan-notification-{at}"))
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(10.))
        .rounded(px(6.))
        .border_1()
        .map(|this| {
            if selected {
                this.bg(theme.select_wash).border_color(theme.accent)
            } else {
                this.bg(theme.raised).border_color(theme.line)
            }
        })
        .when_some(operator.as_ref().map(|(op, _)| *op), |this, op| {
            this.cursor_pointer().on_click(
                cx.listener(move |shell, _, _, cx| shell.highlight_plan_operator(id, op, cx)),
            )
        })
        .child(
            SMALL
                .apply(div())
                .flex()
                .items_center()
                .gap(px(4.))
                .text_color(severity_colour)
                .font_weight(FontWeight::MEDIUM)
                .child(icon(severity_icon).size(px(13.)))
                .child(severity_word),
        )
        .child(
            BODY.apply(div())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(note.title.clone()),
        )
        .child(
            SMALL
                .apply(div())
                .text_color(theme.text)
                .child(note.description.clone()),
        )
        .when_some(operator, |this, (op, name)| {
            this.child(
                SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .child(format!("On {name} (operator {op})")),
            )
        })
        .when_some(note.remedy.clone(), |this, remedy| {
            this.child(remedy_block(id, at, remedy, statement, theme, cx))
        })
        .into_any_element()
}

/// The remedy: a statement in the mono face with Copy to editor and Copy, or
/// advice in words.
fn remedy_block(
    id: DatabaseId,
    at: usize,
    remedy: String,
    statement: Option<String>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let caption = SMALL
        .apply(div())
        .pt(px(4.))
        .text_color(theme.muted)
        .font_weight(FontWeight::MEDIUM)
        .child("Remedy");
    let Some(statement) = statement else {
        return div()
            .flex()
            .flex_col()
            .child(caption)
            .child(SMALL.apply(div()).text_color(theme.text).child(remedy))
            .into_any_element();
    };
    let shell = cx.entity().downgrade();
    let to_editor = statement.clone();
    let to_clipboard = statement.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(caption)
        .child(
            MONO.apply(div())
                .debug_selector(move || format!("plan-remedy-{at}"))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(4.))
                .bg(theme.deep)
                .text_color(theme.text)
                .child(statement),
        )
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(
                    Button::new(("plan-copy-to-editor", at), "Copy to editor")
                        .icon(Icon::Edit)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let statement = to_editor.clone();
                            shell
                                .update(cx, |shell, cx| {
                                    shell.copy_remedy_to_editor(id, &statement, cx)
                                })
                                .ok();
                        }),
                )
                .child(
                    Button::new(("plan-copy", at), "Copy")
                        .icon(Icon::Copy)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            copy_remedy(&to_clipboard, cx);
                        }),
                ),
        )
        .into_any_element()
}
