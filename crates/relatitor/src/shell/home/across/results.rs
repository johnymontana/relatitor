//! Query across result rows, group headings and failure details.

use gpui::Window;
use relatitor_core::result::{Value, table::cell_text};

use crate::typography::MONO;
use crate::ui::virtual_table::{Column, VirtualTable};

use super::*;

impl QueryTab {
    pub(super) fn table(&self, cx: &mut Context<Shell>) -> AnyElement {
        let Some(run) = &self.run else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted)
                .child("Choose databases, then run one statement.")
                .into_any_element();
        };
        let stack = run.stack();
        let columns = stack
            .columns()
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let width = if i == 0 { 220. } else { 168. };
                Column::new(name.clone(), px(width))
            })
            .collect::<Vec<_>>();
        let scope = cx.entity().downgrade();
        let headings = scope.clone();
        VirtualTable::new(
            "across-results",
            &self.results,
            columns,
            move |row, col, window, cx| {
                if let Some(shell) = scope.upgrade() {
                    return Self::cell(&shell, row, col, window, cx);
                }
                div().into_any_element()
            },
        )
        .full_width_rows(move |row, window, cx| {
            Self::heading(&headings.upgrade()?, row, window, cx)
        })
        .into_any_element()
    }

    fn heading(
        shell: &Entity<Shell>,
        row: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let tab = shell.read(cx).across()?;
        let stack = tab.run.as_ref()?.stack();
        let Entry::Group(i) = stack.entry(row, tab.grouped)? else {
            return None;
        };
        let target = &stack.targets()[i];
        let theme = cx.theme();
        let name = target.name().to_owned();
        let detail = format!("{name}\n{}", target.path.display());
        let problem = target.progress.problem();
        let status = target.progress.label();
        let expanded = !target.collapsed();
        let ring = focus_ring(theme);
        let source = div()
            .id(("across-heading", i))
            .role(gpui::Role::RowHeader)
            .aria_label(format!("{name} · {status}"))
            .focus_visible(move |s| s.shadow(ring))
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .flex_1()
            .when(
                matches!(target.progress, Progress::Done { shown: 1.., .. }),
                |d| {
                    let owner = shell.downgrade();
                    d.role(gpui::Role::Button)
                        .aria_expanded(expanded)
                        .cursor_pointer()
                        .child(
                            icon(if expanded {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            })
                            .size(px(14.)),
                        )
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if let Some(tab) = s.across_mut() {
                                    tab.toggle_group(i, cx);
                                }
                            });
                        })
                },
            )
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .max_w(px(360.))
                    .truncate()
                    .child(name.clone())
                    .debug_selector(move || format!("across-source-{row}-{name}")),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(if problem { theme.warn } else { theme.muted })
                    .child(status.clone())
                    .debug_selector(move || format!("across-outcome-{i}-{status}")),
            );
        let details = matches!(target.progress, Progress::Failed(_))
            .then(|| tab.failure_details(i, target, shell, cx));
        let heading = div()
            .debug_selector(move || format!("across-heading-{row}"))
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .bg(theme.raised)
            .border_b_1()
            .border_color(theme.line)
            .child(Tooltip::on_focus_and_hover(
                source,
                format!("across-source-{row}"),
                detail,
                24.,
                window,
                cx,
            ))
            .children(details);
        Some(heading.into_any_element())
    }

    fn failure_details(
        &self,
        index: usize,
        target: &Target,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> Popover {
        let open = self.detail == Some(index);
        let owner = shell.downgrade();
        let set_detail = move |detail, cx: &mut App| {
            let _ = owner.update(cx, |s, cx| {
                if let Some(tab) = s.across_mut() {
                    tab.detail = detail;
                    cx.notify();
                }
            });
        };
        let toggle = set_detail.clone();
        let mut popover = Popover::new(("across-failure", index), open)
            .trigger(
                Button::new(("across-details", index), "Details")
                    .aria_label(format!("Error details for {}", target.name()))
                    .icon(Icon::ChevronDown)
                    .on_click(move |_, _, cx| toggle((!open).then_some(index), cx)),
            )
            .on_dismiss(move |_, cx| set_detail(None, cx));
        if open && let Some(detail) = target.failure_detail() {
            popover = popover.content(
                popover_panel(cx.theme())
                    .w(px(360.))
                    .child(
                        div()
                            .id("across-error-message")
                            .debug_selector(move || format!("across-error-message-{index}"))
                            .whitespace_normal()
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .child(detail.clone()),
                    )
                    .child(
                        Button::new("across-copy-error", "Copy")
                            .aria_label(format!("Copy error for {}", target.name()))
                            .icon(Icon::Copy)
                            .on_click(move |_, _, cx| text_clipboard::write(detail.clone(), cx)),
                    ),
            );
        }
        popover
    }

    fn cell(
        shell: &Entity<Shell>,
        row: usize,
        col: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let Some(tab) = shell.read(cx).across() else {
            return div().into_any_element();
        };
        let Some(stack) = tab.run.as_ref().map(Across::stack) else {
            return div().into_any_element();
        };
        let Some(entry @ Entry::Row { target: i, .. }) = stack.entry(row, tab.grouped) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let target = &stack.targets()[i];
        let cell = MONO
            .apply(div())
            .id(("across-cell", row * stack.columns().len() + col))
            .debug_selector(move || format!("across-cell-{row}-{col}"));
        if col == 0 {
            let name = target.name().to_owned();
            let detail = format!("{name}\n{}", target.path.display());
            let ring = focus_ring(theme);
            let state = if tab.selected.contains(&entry) {
                Toggled::True
            } else {
                Toggled::False
            };
            let owner = shell.downgrade();
            let source = cell
                .role(gpui::Role::CheckBox)
                .aria_label(format!(
                    "Select result row {} from {name} for copying",
                    row + 1
                ))
                .aria_toggled(state)
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(checkmark(state, cx).flex_none())
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if let Some(tab) = s.across_mut() {
                            tab.toggle_row(entry, cx);
                        }
                    });
                })
                .focus_visible(move |s| s.shadow(ring))
                .min_w_0()
                .text_color(theme.text)
                .child(
                    div()
                        .truncate()
                        .child(name.clone())
                        .debug_selector(move || format!("across-source-{row}-{name}")),
                );
            return Tooltip::on_focus_and_hover(
                source,
                format!("across-source-{row}"),
                detail,
                22.,
                window,
                cx,
            )
            .into_any_element();
        }
        let Some(value) = stack.cell(entry, col) else {
            return div().into_any_element();
        };
        let (text, colour) = if matches!(value, Value::Null) {
            ("null".into(), theme.muted)
        } else {
            (cell_text(value), theme.text)
        };
        cell.text_color(colour)
            .truncate()
            .tooltip(Tooltip::text(text.clone(), None))
            .child(text)
            .into_any_element()
    }
}
