//! Reviewing history and saving share one confirmation screen.

use gpui::{AnyElement, ClipboardItem, Context, div, prelude::*, px};
use relatitor_core::{
    ontology::{Problem, Revision, RevisionComparison},
    settings::MAX_ONTOLOGY_VERSIONS,
    shell::DatabaseId,
};

use super::{Page, Panel, Shell};
use crate::{
    theme::{ActiveTheme, Theme},
    typography::{MONO, SMALL},
    ui::{
        button::{Button, ButtonKind},
        interaction::{Interaction, focus_ring},
        list_row::row_look,
        progress::InlineProgress,
        section_caption::SectionCaption,
        tooltip::Tooltip,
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
    write_restriction: Option<&str>,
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
            .debug_selector(|| "ontology-readonly".into())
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
            .debug_selector(|| "ontology-history-error".into())
            .child(header("Could not complete the request").child(back("Back")))
            .child(div().id("ontology-history-error-message").role(gpui::Role::Alert)
                .aria_label(message.clone()).p_3().text_color(theme.danger).child(message.clone())),
        Page::Recovery { message, original } => {
            let source = original.clone();
            body.child(header("Previous document")
                .child(Button::new("ontology-copy-previous", "Copy previous YAML")
                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(source.clone()))))
                .child(back("Done")))
                .child(div().p_3().text_color(theme.warn).child(message.clone()))
                .child(code(original.clone()))
        }
        Page::Versions(versions) => {
            let body = body
                .debug_selector(|| "ontology-versions".into())
                .child(header("Ontology history").child(back("Back to studio")))
                .child(note(format!("Last {MAX_ONTOLOGY_VERSIONS} versions on this device, newest first. Changes are relative to the stored ontology.")));
            if versions.entries.is_empty() {
                return body.child(div().p_3().child("No earlier versions for this database.")).into_any_element();
            }
            let current = versions.selected();
            let list = revision_list(id, &versions.entries, versions.selected.as_deref(), &panel.scroll, cx);
            let preview = match current {
                Some(entry) => div().flex_1().min_w_0().min_h_0().flex().flex_col()
                    .children(comparison_problem(&entry.comparison, &theme))
                    .child(code(entry.document.clone()))
                    .into_any_element(),
                None => div().p_3().flex_1().child("That version is no longer in history. Select another version.").into_any_element(),
            };
            body.child(div().flex().min_h_0().flex_1().child(list).child(preview))
                .child(div().p_3().flex().justify_end().child(div().debug_selector(|| "ontology-compare".into())
                    .child(Button::new("ontology-compare", "Compare with current…")
                        .disabled(current.is_none_or(|entry| !matches!(entry.comparison, RevisionComparison::Available { .. })))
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
            let warning = if let Some(reason) = write_restriction {
                reason
            } else if unchanged {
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
                            .kind(ButtonKind::Primary).disabled(unchanged || write_restriction.is_some())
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

fn comparison_problem(
    comparison: &RevisionComparison,
    theme: &Theme,
) -> Option<gpui::Stateful<gpui::Div>> {
    let (archive, current): (Option<&[Problem]>, Option<&[Problem]>) =
        match comparison {
            RevisionComparison::Available {
                current_absent: true,
                ..
            } => {
                return Some(div().id("ontology-comparison-no-current")
                .debug_selector(|| "ontology-comparison-no-current".into())
                .px_3().py_2().text_color(theme.muted)
                .child("There is no stored ontology. Compare shows what this version would add."));
            }
            RevisionComparison::Available { .. } => return None,
            RevisionComparison::InvalidArchive {
                problems,
                current_problems,
            } => (Some(problems), current_problems.as_deref()),
            RevisionComparison::InvalidCurrent(problems) => (None, Some(problems)),
        };
    let message = |title: &'static str, problems: &[Problem]| {
        div().child(title).children(
            problems
                .iter()
                .map(|problem| div().child(problem.message.clone())),
        )
    };
    Some(
        SMALL
            .apply(div())
            .id("ontology-comparison-unavailable")
            .debug_selector(|| "ontology-comparison-unavailable".into())
            .max_h(px(140.))
            .overflow_y_scroll()
            .px_3()
            .py_2()
            .text_color(theme.warn)
            .when_some(archive, |d, problems| {
                d.child(message("Archived YAML is invalid.", problems))
            })
            .when_some(current, |d, problems| {
                d.child(message("The stored ontology is invalid.", problems))
            }),
    )
}

fn revision_list(
    id: DatabaseId,
    entries: &[Revision],
    selected: Option<&str>,
    scroll: &gpui::ScrollHandle,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let ring = focus_ring(&theme);
    div()
        .id("ontology-history-list")
        .debug_selector(|| "ontology-history-list".into())
        .w(px(316.))
        .max_w(gpui::relative(0.55))
        .min_h_0()
        .p_1()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .role(gpui::Role::ListBox)
        .aria_label("Ontology versions, newest first")
        .tab_index(0)
        .focus_visible(move |style| style.shadow(ring))
        .on_key_down(
            cx.listener(move |shell, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.modifiers != gpui::Modifiers::none() {
                    return;
                }
                shell.navigate_revisions(id, &event.keystroke.key, cx);
            }),
        )
        .children(entries.iter().enumerate().map(|(index, entry)| {
            let key = entry.id.clone();
            revision_row(entry, index, Some(key.as_str()) == selected, &theme)
                .on_click(cx.listener(move |shell, _, _, cx| shell.select_revision(id, &key, cx)))
        }))
        .into_any_element()
}

fn revision_row(
    entry: &Revision,
    index: usize,
    selected: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let (name, version) = match &entry.metadata {
        Some(metadata) => (
            metadata.name.as_deref().unwrap_or("Unnamed ontology"),
            metadata.version.as_deref().unwrap_or("No version"),
        ),
        None => ("Unreadable ontology", "Unknown version"),
    };
    let (summary, available) = match &entry.comparison {
        RevisionComparison::Available { summary, .. } => (summary.as_str(), true),
        RevisionComparison::InvalidArchive { .. } => ("Archived YAML is invalid", false),
        RevisionComparison::InvalidCurrent(_) => ("Stored ontology is invalid", false),
    };
    let label = format!("{} · {name} · {version} · {summary}", entry.archived);
    let hover = row_look(selected, Interaction::Hover, theme);
    let pressed = row_look(selected, Interaction::Pressed, theme);
    let row = div()
        .id(gpui::SharedString::from(entry.id.clone()))
        .debug_selector(move || format!("ontology-version-{index}"))
        .role(gpui::Role::ListBoxOption)
        .aria_selected(selected)
        .aria_label(label.clone())
        .tooltip(Tooltip::text(label, None))
        .cursor_pointer()
        .hover(move |style| hover.refine(style))
        .active(move |style| pressed.refine(style))
        .rounded(px(4.))
        .px_2()
        .py_2()
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child(entry.archived.clone()),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .debug_selector(move || format!("ontology-version-name-{index}"))
                        .child(name.to_owned()),
                )
                .child(
                    div()
                        .max_w(gpui::relative(0.4))
                        .truncate()
                        .debug_selector(move || format!("ontology-version-number-{index}"))
                        .child(version.to_owned()),
                ),
        )
        .child(
            SMALL
                .apply(div())
                .truncate()
                .debug_selector(move || format!("ontology-version-summary-{index}"))
                .when(!available, |s| s.text_color(theme.warn))
                .child(summary.to_owned()),
        );
    row_look(selected, Interaction::Rest, theme).paint(row, theme)
}
