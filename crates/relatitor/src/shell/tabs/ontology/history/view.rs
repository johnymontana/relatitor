//! Reviewing history and saving share one confirmation screen.

use std::time::SystemTime;

use gpui::{AnyElement, ClipboardItem, Context, div, prelude::*, px};
use relatitor_core::{
    query::history::when_text, settings::MAX_ONTOLOGY_VERSIONS, shell::DatabaseId,
};

use super::{Page, Panel, Shell, Slot};
use crate::{
    theme::ActiveTheme,
    typography::{MONO, SMALL},
    ui::{
        button::{Button, ButtonKind},
        list_row::ListRow,
        progress::InlineProgress,
        section_caption::SectionCaption,
    },
};

pub(in crate::shell::tabs::ontology) fn button(
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> AnyElement {
    div()
        .debug_selector(|| "ontology-history".into())
        .child(
            Button::new("ontology-history", "History")
                .on_click(cx.listener(move |shell, _, _, cx| shell.show_ontology_history(id, cx))),
        )
        .into_any_element()
}

pub(in crate::shell::tabs::ontology) fn render(
    panel: &Panel,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let body = div().size_full().flex().flex_col().min_w_0().min_h_0();
    let header = |title: &'static str| {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(theme.line)
            .child(div().flex_1().child(title))
    };
    let back = |label: &'static str| {
        div().debug_selector(|| "ontology-dismiss".into()).child(
            Button::new("ontology-dismiss", label)
                .on_click(cx.listener(move |shell, _, _, cx| shell.dismiss_ontology_panel(id, cx))),
        )
    };
    let code = |text: String| {
        MONO.apply(div())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_3()
            .id("ontology-readonly")
            .overflow_y_scroll()
            .bg(theme.deep)
            .text_color(theme.text)
            .child(text)
    };
    let note = |text: String| {
        SMALL
            .apply(div())
            .text_color(theme.muted)
            .px_3()
            .py_2()
            .child(text)
    };

    match &panel.page {
        Page::Loading => body.child(InlineProgress::new("ontology-wait", "Preparing ontology…")),
        Page::Error(message) => body
            .child(header("Could not complete the request").child(back("Back")))
            .child(div().p_3().text_color(theme.danger).child(message.clone())),
        Page::Recovery { message, original } => {
            let source = original.clone();
            body.child(header("Previous document")
                .child(Button::new("ontology-copy-previous", "Copy previous YAML")
                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(source.clone()))))
                .child(back("Done")))
                .child(div().p_3().text_color(theme.warn).child(message.clone()))
                .child(code(original.clone()))
        }
        Page::Versions { entries, selected } => {
            let now = SystemTime::now();
            let body = body
                .debug_selector(|| "ontology-versions".into())
                .child(header("Ontology history").child(back("Back to studio")))
                .child(note(format!("The last {MAX_ONTOLOGY_VERSIONS} previous versions are kept on this device, newest first.")));
            let Some(current) = entries.get(*selected) else {
                return body.child(div().p_3().child("No earlier versions for this database.")).into_any_element();
            };
            let list = div().w(px(196.)).min_h_0().id("ontology-history-list").overflow_y_scroll()
                .children(entries.iter().enumerate().map(|(index, version)| {
                    let label = format!("{} · {}", index + 1, when_text(version.at, now));
                    ListRow::new(("ontology-version", index), label).selected(index == *selected)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            if let Some(Slot::Panel(Panel { page: Page::Versions { selected, .. }, .. })) = shell.ontology.0.get_mut(&id) {
                                *selected = index;
                                cx.notify();
                            }
                        }))
                }));
            body.child(div().flex().min_h_0().flex_1()
                    .child(list)
                    .child(code(current.document.clone())))
                .child(div().p_3().flex().justify_end().child(div().debug_selector(|| "ontology-compare".into())
                    .child(Button::new("ontology-compare", "Compare with current…")
                        .on_click(cx.listener(move |shell, _, _, cx| shell.review_restore(id, cx))))))
        }
        Page::Compare { review, restoring } => {
            let first = review.original().is_none();
            let title = match (&panel.proposal, first, restoring) {
                (Some(_), true, _) => "Review first ontology",
                (Some(_), _, _) => "Review clarification types",
                (_, _, true) => "Review restore",
                _ => "Review changes",
            };
            let confirm = if panel.proposal.is_some() { "Save ontology only" } else if *restoring { "Confirm restore" } else { "Confirm save" };
            let unchanged = review.changes().is_empty();
            let warning = if unchanged {
                "The stored model would be unchanged. Relate normalizes YAML and omits comments."
            } else if panel.proposal.is_some() {
                "Graph constraints stay unchanged. Relate normalizes YAML and omits comments. Review the clarification separately in Fleet."
            } else if *restoring && panel.studio.as_ref().is_some_and(|s| s.unsaved(cx)) {
                "Restoring replaces your unsaved draft. The current stored version will be kept on this device."
            } else {
                "This writes only the ontology document and leaves the graph type unchanged. Relate normalizes YAML and omits comments."
            };
            body.debug_selector(|| "ontology-review".into())
                .child(header(title)
                    .child(back("Cancel"))
                    .child(div().debug_selector(|| "ontology-confirm".into())
                        .child(Button::new("ontology-confirm", confirm)
                            .kind(ButtonKind::Primary).disabled(unchanged)
                            .on_click(cx.listener(move |shell, _, _, cx| shell.confirm_ontology(id, cx))))))
                .when_some(panel.proposal.as_ref(), |body, proposal| {
                    body.child(div().px_3().pt_2().debug_selector(|| "clarification-types".into())
                        .when(first, |summary| summary.child(div().debug_selector(|| "clarification-first-ontology".into())
                            .text_color(theme.warn).child("This database has no stored ontology.")))
                        .child(div().child(proposal.draft.task.origin().path().display().to_string()))
                        .child(proposal.summary()))
                })
                .child(note(warning.into()))
                .child(SectionCaption::new("Types and properties").count(review.changes().len() as u64))
                .child(div().max_h(px(146.)).px_3().py_2().id("ontology-summary").overflow_y_scroll()
                    .children(review.changes().iter().map(|line| div().child(line.clone()))))
                .child(SectionCaption::new("YAML · − current · + proposed"))
                .child(code(review.text_diff().into()))
        }
    }.into_any_element()
}
