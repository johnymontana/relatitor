//! The list owns its scroll handle for the lifetime of the window. Only the
//! visible rows build GPUI elements, even after sorting a large fleet.

use super::{Shell, context};
use crate::icons::{Icon, icon};
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::pill::{Pill, PillTone};
use crate::ui::tooltip::Tooltip;
use crate::ui::virtual_table::{Column as Header, VirtualTable};
use gpui::{AnyElement, App, Context, FontWeight, div, prelude::*, px};
use relatitor_core::catalog::format_size;
use relatitor_core::fleet::{
    Row, Status,
    table::{Column, Entry, Table},
};
use relatitor_core::result::group_thousands;

const COLUMNS: [(Column, &str, f32); 11] = [
    (Column::Name, "Context · filename", 210.),
    (Column::Ontology, "Ontology", 202.),
    (Column::Status, "Status", 144.),
    (Column::Form, "Form", 92.),
    (Column::Format, "Format", 96.),
    (Column::Size, "On disk", 96.),
    (Column::Nodes, "Nodes", 96.),
    (Column::Relationships, "Relationships", 128.),
    (Column::Checkpoint, "Last checkpoint", 136.),
    (Column::Tags, "Tags", 156.),
    (Column::Path, "Path", 320.),
];

pub fn number(n: Option<u64>) -> String {
    n.map_or_else(|| "Unknown".into(), |n| group_thousands(n as usize))
}

pub fn status(row: &Row, i: usize) -> Pill {
    let tone = match row.status {
        Status::WriterActive | Status::Unknown => PillTone::Warning,
        Status::Served { .. } => PillTone::Confirmed,
        Status::Idle if row.form == relatitor_core::session::StoreForm::MarkdownVault => {
            PillTone::Accent
        }
        Status::Idle => PillTone::Neutral,
        Status::UnbootstrappedVault => PillTone::Accent,
    };
    Pill::new(("fleet-status", i), row.status_name())
        .dot()
        .tone(tone)
}

fn cell_content(table: &Table, i: usize, col: usize, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let entry = &table.entries()[i];
    if col == 0 {
        let count = table.checked(entry);
        let total = match entry {
            Entry::Store(_) => 1,
            Entry::Group { members, .. } => members.len(),
        };
        return div()
            .debug_selector(move || format!("fleet-check-{i}"))
            .size(px(16.))
            .rounded(px(4.))
            .border_1()
            .flex()
            .items_center()
            .justify_center()
            .border_color(theme.line_strong)
            .bg(theme.deep)
            .when(count > 0, |d| {
                d.border_color(theme.accent)
                    .bg(theme.accent)
                    .text_color(theme.on_accent)
            })
            .when(count == total, |d| d.child(icon(Icon::Check).size(px(12.))))
            .when(count > 0 && count < total, |d| {
                d.child(div().w(px(8.)).h(px(2.)).bg(theme.on_accent))
            })
            .into_any_element();
    }
    let column = COLUMNS[col - 1].0;
    let index = match entry {
        Entry::Group {
            key,
            members,
            collapsed,
        } => {
            return div()
                .when(column == Column::Name, |d| {
                    d.flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .gap(px(6.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            icon(if *collapsed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            })
                            .size(px(14.)),
                        )
                        .child(
                            div()
                                .debug_selector(move || format!("fleet-group-name-{i}"))
                                .min_w_0()
                                .truncate()
                                .child(key.heading()),
                        )
                        .child(
                            SMALL
                                .apply(div())
                                .debug_selector(move || format!("fleet-group-count-{i}"))
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(5.))
                                .rounded(px(5.))
                                .bg(theme.raised)
                                .child(group_thousands(members.len())),
                        )
                })
                .into_any_element();
        }
        Entry::Store(index) => *index,
    };
    let row = &table.snapshot().rows[index];
    match column {
        Column::Name => div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .debug_selector(move || format!("fleet-context-{i}"))
                    .child(row.context_name()),
            )
            .child(
                SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .truncate()
                    .child(row.name()),
            )
            .into_any_element(),
        Column::Ontology => {
            let time = row.context.checked_at.map(|at| {
                format!(
                    "Checked {}",
                    relatitor_core::query::history::when_text(at, std::time::SystemTime::now())
                )
            });
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(div().truncate().child(row.context.group_label().to_owned()))
                .when_some(time, |d, time| {
                    d.child(
                        SMALL
                            .apply(div())
                            .text_color(theme.muted)
                            .truncate()
                            .child(time),
                    )
                })
                .into_any_element()
        }
        Column::Status => status(row, i).into_any_element(),
        Column::Path => SMALL.text(row.path.display().to_string()),
        Column::Form => SMALL.text(row.form_name()),
        Column::Format => SMALL.text(row.format().unwrap_or_else(|| "Unknown".into())),
        Column::Size => MONO.text(
            column
                .number(row)
                .map_or_else(|| "Unknown".into(), format_size),
        ),
        Column::Nodes | Column::Relationships => MONO.text(number(column.number(row))),
        Column::Checkpoint => MONO.text(
            column
                .number(row)
                .map_or_else(|| "Unknown".into(), |lsn| format!("LSN {lsn}")),
        ),
        Column::Tags => SMALL.text(row.tags.join(" · ")),
    }
}

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> VirtualTable {
    let table = &shell.fleet.table;
    let (sorted, direction) = table.sort();
    let sort = COLUMNS
        .iter()
        .position(|(key, ..)| *key == sorted)
        .map(|i| (i + 1, direction));
    let mut headers = vec![Header::new("", px(36.))];
    for (column, title, w) in COLUMNS {
        let header = Header::new(title, px(w));
        headers.push(
            if matches!(
                column,
                Column::Size | Column::Nodes | Column::Relationships | Column::Checkpoint
            ) {
                header.align_end()
            } else {
                header
            },
        );
    }
    let active=table.entries().iter().position(|entry|matches!(entry,Entry::Store(i) if table.preview()==Some(&table.snapshot().rows[*i])));
    let headers_owner = cx.entity().downgrade();
    let owner = cx.entity().downgrade();
    VirtualTable::new(
        "fleet-table",
        &shell.fleet.list,
        headers,
        move |i, col, _, cx| {
            let Some(shell) = owner.upgrade() else {
                return div().into_any_element();
            };
            let table = &shell.read(cx).fleet.table;
            let Some(entry) = table.entries().get(i) else {
                return div().into_any_element();
            };
            let revision = table.revision();
            let tooltip = match entry {
                Entry::Store(index) => {
                    let row = &table.snapshot().rows[*index];
                    match col {
                        0 => Some("Select · Shift-click for a range".to_owned()),
                        1 | 11 => Some(format!("{} · {}", row.context_name(), row.path.display())),
                        2 => Some(context::details(row)),
                        3 => Some(row.status_name()),
                        _ => None,
                    }
                }
                Entry::Group {
                    key,
                    members,
                    collapsed,
                } => {
                    let action = if col == 0 {
                        "Select"
                    } else if *collapsed {
                        "Expand"
                    } else {
                        "Collapse"
                    };
                    Some(format!(
                        "{action} {} · {} databases",
                        key.heading(),
                        members.len()
                    ))
                }
            };
            div()
                .id(("fleet-cell", i * (COLUMNS.len() + 1) + col))
                .debug_selector(move || format!("fleet-cell-{i}-{col}"))
                .w_full()
                .h(px(39.))
                .flex()
                .items_center()
                .cursor_pointer()
                .when(matches!(col, 6..=9), |d| d.justify_end())
                .when_some(tooltip, |d, t| d.tooltip(Tooltip::text(t, None)))
                .child(cell_content(table, i, col, cx))
                .on_click(move |event, _, cx| {
                    shell.update(cx, |shell, cx| {
                        let fleet = &mut shell.fleet;
                        fleet.notice = None;
                        fleet
                            .table
                            .click_at(revision, i, col == 0, event.modifiers().shift);
                        fleet.sync_list(false, cx);
                    });
                })
                .into_any_element()
        },
    )
    .rows_selected(move |index| active == Some(index))
    .sorted(sort)
    .on_header_click(move |col, _, cx| {
        headers_owner
            .update(cx, |shell, cx| {
                if col > 0 {
                    shell.fleet.table.sort_by(COLUMNS[col - 1].0);
                    shell.fleet.sync_list(true, cx);
                }
            })
            .ok();
    })
}
