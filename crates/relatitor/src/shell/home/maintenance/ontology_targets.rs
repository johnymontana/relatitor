//! Review one frozen destination at a time. Only the diff scrolls beneath
//! the two file paths, so even identical context names can be distinguished.

use gpui::{AnyElement, Context, KeyDownEvent, ScrollHandle, div, prelude::*, px};
use relatitor_core::{
    fleet::{Row, context::source_label, maintenance::Entry},
    ontology::Review,
};
use std::path::PathBuf;

use super::Review as MaintenanceReview;
use super::{NextOntologyRemoval, Shell, State, ToggleOntologyDiff};
use crate::{
    shell::home::recent_name,
    theme::{ActiveTheme, Theme},
    typography::{HEADING, MONO},
    ui::{
        button::Button,
        interaction::{Interaction, focus_ring},
        list_row::row_look,
        section_caption::SectionCaption,
        tooltip::Tooltip,
    },
};

pub(super) struct Targets {
    source: PathBuf,
    focus: gpui::FocusHandle,
    selected: usize,
    list: ScrollHandle,
    rows: Vec<Target>,
}

struct Target {
    row: Row,
    entry: Entry,
    diff: Vec<DiffRow>,
    position: Position,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Added,
    Changed,
    Removed,
}

struct DiffRow {
    group: Group,
    index: usize,
    rank: usize,
    count: usize,
}

fn diff_rows(review: &Review) -> Vec<DiffRow> {
    let groups = review.groups();
    [
        (Group::Added, &groups.added),
        (Group::Changed, &groups.changed),
        (Group::Removed, &groups.removed),
    ]
    .into_iter()
    .flat_map(|(group, indices)| {
        indices
            .iter()
            .enumerate()
            .map(move |(rank, &index)| DiffRow {
                group,
                index,
                rank,
                count: indices.len(),
            })
    })
    .collect()
}

#[derive(Default)]
struct Position {
    changes: ScrollHandle,
    lines: ScrollHandle,
    show_lines: bool,
    removal: Option<usize>,
}

fn counts(review: &Review) -> String {
    let g = review.groups();
    format!(
        "+ {} added · ~ {} changed · − {} removed",
        g.added.len(),
        g.changed.len(),
        g.removed.len()
    )
}

fn current(shell: &mut Shell) -> Option<&mut Targets> {
    match &mut shell.batch()?.state {
        State::Review(MaintenanceReview::Ontology(targets)) => Some(targets),
        _ => None,
    }
}

fn toggle(shell: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(targets) = current(shell) {
        let position = &mut targets.rows[targets.selected].position;
        position.show_lines = !position.show_lines;
        cx.notify();
    }
}

fn next_removal(shell: &mut Shell, cx: &mut Context<Shell>) {
    let Some(targets) = current(shell) else {
        return;
    };
    let target = &mut targets.rows[targets.selected];
    if target.position.next_removal(&target.diff) {
        cx.notify();
    }
}

fn target_row(
    index: usize,
    row: &Row,
    entry: &Entry,
    selected: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> gpui::Stateful<gpui::Div> {
    let name = source_label(index, &row.context_name());
    let path = row.path.display().to_string();
    let status = entry.review().map_or_else(
        || format!("Skip · {}", entry.skip_reason().unwrap_or_default()),
        |review| format!("Save · {}", counts(review)),
    );
    let detail = format!("{name}\n{path}\n{status}");
    let hover = row_look(selected, Interaction::Hover, theme);
    let pressed = row_look(selected, Interaction::Pressed, theme);
    let item = div()
        .id(("ontology-target", index))
        .role(gpui::Role::ListBoxOption)
        .aria_selected(selected)
        .aria_label(detail.clone())
        .tooltip(Tooltip::text(detail, None))
        .cursor_pointer()
        .hover(move |style| hover.refine(style))
        .active(move |style| pressed.refine(style))
        .rounded(px(4.))
        .p_2()
        .child(div().truncate().child(name))
        .child(
            div()
                .truncate()
                .text_color(theme.muted)
                .text_ellipsis_middle()
                .child(recent_name(&row.path)),
        )
        .child(
            div()
                .truncate()
                .text_color(if entry.review().is_some() {
                    theme.ok
                } else {
                    theme.warn
                })
                .child(status),
        )
        .on_click(cx.listener(move |shell, _, _, cx| {
            if let Some(targets) = current(shell) {
                targets.select(index, cx);
            }
        }));
    row_look(selected, Interaction::Rest, theme).paint(item, theme)
}

impl Targets {
    pub(super) fn new(
        source: PathBuf,
        rows: Vec<Row>,
        entries: Vec<Entry>,
        focus: gpui::FocusHandle,
    ) -> Self {
        let rows = rows
            .into_iter()
            .zip(entries)
            .map(|(row, entry)| {
                let diff = entry.review().map_or_else(Vec::new, diff_rows);
                Target {
                    row,
                    entry,
                    diff,
                    position: Position::default(),
                }
            })
            .collect();
        Self {
            source,
            focus,
            selected: 0,
            list: ScrollHandle::new(),
            rows,
        }
    }

    pub(super) fn ready(&self) -> usize {
        self.rows
            .iter()
            .filter(|target| target.entry.review().is_some())
            .count()
    }

    pub(super) fn confirmation(&self) -> String {
        let paths: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, target)| target.entry.review().is_some())
            .map(|(i, target)| source_label(i, &target.entry.path().to_string_lossy()))
            .collect();
        if paths.is_empty() {
            return "No ontology documents to save".into();
        }
        format!("Confirm copy ontology to {} only", paths.join(", "))
    }

    pub(super) fn take(&mut self) -> (Vec<Row>, Vec<Entry>) {
        std::mem::take(&mut self.rows)
            .into_iter()
            .map(|target| (target.row, target.entry))
            .unzip()
    }

    fn select(&mut self, index: usize, cx: &mut Context<Shell>) {
        self.selected = index;
        self.list.scroll_to_item(index);
        cx.notify();
    }

    fn navigate(&mut self, event: &KeyDownEvent, cx: &mut Context<Shell>) {
        if event.keystroke.modifiers != gpui::Modifiers::none() {
            return;
        }
        let last = self.rows.len() - 1;
        let key = event.keystroke.key.as_str();
        match key {
            "up" => self.select(self.selected.saturating_sub(1), cx),
            "down" => self.select((self.selected + 1).min(last), cx),
            "home" => self.select(0, cx),
            "end" => self.select(last, cx),
            "pageup" | "pagedown" => {
                let current = &self.rows[self.selected].position;
                let scroll = if current.show_lines {
                    &current.lines
                } else {
                    &current.changes
                };
                let page = scroll.bounds().size.height * 0.9;
                let mut offset = scroll.offset();
                offset.y += if key == "pageup" { page } else { -page };
                scroll.set_offset(offset);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn render(&self, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let ring = focus_ring(&theme);
        let list = div()
            .id("ontology-targets")
            .role(gpui::Role::ListBox)
            .aria_label("Ontology destinations")
            .track_focus(&self.focus)
            .focus_visible(move |style| style.shadow(ring))
            .w(px(340.))
            .max_w(gpui::relative(0.4))
            .min_h_0()
            .p_1()
            .border_r_1()
            .border_color(theme.line)
            .overflow_y_scroll()
            .track_scroll(&self.list)
            .children(self.rows.iter().enumerate().map(|(index, target)| {
                target_row(
                    index,
                    &target.row,
                    &target.entry,
                    index == self.selected,
                    &theme,
                    cx,
                )
            }));

        let i = self.selected;
        let target = &self.rows[i];
        let row = &target.row;
        let entry = &target.entry;
        let name = source_label(i, &row.context_name());
        let path = row.path.display().to_string();
        let source = self.source.display().to_string();
        let mut detail = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_3()
            .gap_2()
            .child(
                div()
                    .id("ontology-source")
                    .debug_selector(|| "ontology-source".into())
                    .truncate()
                    .flex_none()
                    .text_color(theme.muted)
                    .tooltip(Tooltip::text(source.clone(), None))
                    .text_ellipsis_middle()
                    .child(format!("Source · {source}")),
            )
            .child(
                HEADING
                    .apply(div())
                    .id("ontology-destination")
                    .debug_selector(move || format!("ontology-destination-{i}"))
                    .truncate()
                    .flex_none()
                    .tooltip(Tooltip::text(name.clone(), None))
                    .child(name),
            )
            .child(
                div()
                    .id("ontology-path")
                    .debug_selector(|| "ontology-path".into())
                    .truncate()
                    .flex_none()
                    .tooltip(Tooltip::text(path.clone(), None))
                    .text_ellipsis_middle()
                    .child(format!("Destination · {path}")),
            );
        if let Some(review) = entry.review() {
            detail = detail.child(target.position.diff(review, &target.diff, &theme, cx));
        } else if let Some(reason) = entry.skip_reason() {
            detail = detail.child(
                div()
                    .text_color(theme.warn)
                    .child(format!("Skip · {reason}")),
            );
        }

        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .rounded(px(5.))
            .border_1()
            .border_color(theme.line)
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                if let Some(targets) = current(shell) {
                    let previous = targets.selected;
                    targets.navigate(event, cx);
                    // A skipped target has no toolbar to retain keyboard focus.
                    if previous != targets.selected
                        && targets.rows[targets.selected]
                            .entry
                            .review()
                            .is_none_or(|r| r.groups().removed.is_empty())
                    {
                        window.focus(&targets.focus, cx);
                    }
                }
            }))
            .when_some(entry.review(), |d, review| {
                d.on_action(cx.listener(|shell, _: &ToggleOntologyDiff, _, cx| toggle(shell, cx)))
                    .when(!review.groups().removed.is_empty(), |d| {
                        d.on_action(cx.listener(|shell, _: &NextOntologyRemoval, _, cx| {
                            next_removal(shell, cx)
                        }))
                    })
            })
            .child(list)
            .child(detail)
            .into_any_element()
    }
}

impl Position {
    fn next_removal(&mut self, rows: &[DiffRow]) -> bool {
        let Some(first) = rows.iter().position(|row| row.group == Group::Removed) else {
            return false;
        };
        let next = self
            .removal
            .and_then(|active| (active + 1..rows.len()).find(|&i| rows[i].group == Group::Removed))
            .unwrap_or(first);
        self.show_lines = false;
        self.removal = Some(next);
        self.changes.scroll_to_top_of_item(next);
        true
    }

    fn diff(
        &self,
        review: &Review,
        rows: &[DiffRow],
        theme: &Theme,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let switch = if self.show_lines {
            "Show changes"
        } else {
            "Show line diff"
        };
        let toolbar = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "ontology-counts".into())
                    .child(counts(review)),
            )
            .child(div().flex_1())
            .child(
                Button::new("ontology-lines", switch)
                    .on_click(cx.listener(|shell, _, _, cx| toggle(shell, cx))),
            )
            .child(
                Button::new("ontology-removal", "Next removal")
                    .disabled(!rows.iter().any(|row| row.group == Group::Removed))
                    .on_click(cx.listener(|shell, _, _, cx| next_removal(shell, cx))),
            );
        let body = div()
            .id("ontology-changes")
            .debug_selector(|| "ontology-changes".into())
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(theme.deep)
            .overflow_y_scroll();
        let content = if self.show_lines {
            body.track_scroll(&self.lines).child(
                MONO.apply(div())
                    .p_3()
                    .debug_selector(|| "ontology-yaml".into())
                    .child(review.text_diff().to_owned()),
            )
        } else {
            let mut body = body.track_scroll(&self.changes);
            for (id, row) in rows.iter().enumerate() {
                let (title, marker, color) = match row.group {
                    Group::Added => ("Additions", "+", theme.ok),
                    Group::Changed => ("Changes", "~", theme.note),
                    Group::Removed => ("Removals", "−", theme.danger),
                };
                let change = div()
                    .flex()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .when(self.removal == Some(id), |d| {
                        d.bg(theme.raised_2)
                            .child(format!("{}/{}", row.rank + 1, row.count))
                            .debug_selector(|| "ontology-current-removal".into())
                    })
                    .child(MONO.apply(div()).text_color(color).child(marker))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(review.changes()[row.index].clone()),
                    );
                body = body.child(
                    div()
                        .when(row.rank == 0, |d| {
                            d.child(SectionCaption::new(title).count(row.count as u64))
                        })
                        .child(change),
                );
            }
            body
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .min_h_0()
            .flex_1()
            .child(toolbar)
            .child(content)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
