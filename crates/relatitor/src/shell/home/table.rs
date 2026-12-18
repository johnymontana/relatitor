//! The list owns its scroll handle for the lifetime of the window. Only the
//! visible rows build GPUI elements, even after sorting a large fleet.

use super::{Shell, context};
use crate::icons::{Icon, icon};
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::pill::{Pill, PillTone};
use crate::ui::tooltip::Tooltip;
use crate::ui::virtual_list::{self, page_rows};
use crate::ui::virtual_table::{Column as Header, VirtualTable};
use gpui::{
    AnyElement, App, Context, FontWeight, Role, SharedString, Toggled, Window, actions, div,
    prelude::*, px,
};
use relatitor_core::catalog::format_size;
use relatitor_core::fleet::{
    Row, Status,
    context::version_label,
    table::{Column, Entry, Table},
};
use relatitor_core::result::group_thousands;

pub(super) const ROW_HEIGHT: f32 = 40.;
pub(in crate::shell) const CONTEXT: &str = "FleetTable";

actions!(fleet, [ToggleTarget, ActivateEntry]);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(
        ActionEntry::new::<ToggleTarget>(
            "fleet.toggle_target",
            "Toggle the focused database or group",
            ActionScope::Fleet,
            MapsTo::AppOnly,
        )
        .shortcut("space", Some(CONTEXT), "Space"),
    )?;
    r.register(
        ActionEntry::new::<ActivateEntry>(
            "fleet.activate_entry",
            "Preview a database or toggle a group’s expansion",
            ActionScope::Fleet,
            MapsTo::AppOnly,
        )
        .shortcut("enter", Some(CONTEXT), "Enter"),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GridColumn {
    Select,
    Data(Column),
}

use GridColumn::{Data, Select};

const COLUMNS: &[(GridColumn, &str, f32)] = &[
    (Select, "", 36.),
    (Data(Column::Name), "Context · filename", 210.),
    (Data(Column::Ontology), "Ontology", 202.),
    (Data(Column::Status), "Status", 144.),
    (Data(Column::Form), "Form", 92.),
    (Data(Column::Format), "Format", 96.),
    (Data(Column::Size), "On disk", 96.),
    (Data(Column::Nodes), "Nodes", 96.),
    (Data(Column::Relationships), "Relationships", 128.),
    (Data(Column::Checkpoint), "Last checkpoint", 136.),
    (Data(Column::Tags), "Tags", 156.),
    (Data(Column::Path), "Path", 320.),
];

impl GridColumn {
    pub(super) fn align_end(self) -> bool {
        matches!(
            self,
            Data(Column::Size | Column::Nodes | Column::Relationships | Column::Checkpoint)
        )
    }

    pub(super) fn tooltip(self, table: &Table, entry: &Entry) -> Option<String> {
        match entry {
            Entry::Store(index) => {
                let row = &table.snapshot().rows[*index];
                match self {
                    Select => Some("Select · Shift-click for a range".to_owned()),
                    Data(Column::Name | Column::Path) => {
                        Some(format!("{} · {}", row.context_name(), row.path.display()))
                    }
                    Data(Column::Ontology) => Some(context::details(row)),
                    Data(Column::Status) => Some(row.status_name()),
                    _ => None,
                }
            }
            Entry::Group { collapsed, .. } => {
                let action = match self {
                    Select => "Select",
                    Data(_) if *collapsed => "Expand",
                    Data(_) => "Collapse",
                };
                Some(format!("{action} {}", label(table, entry)))
            }
        }
    }
}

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

pub(super) fn checkmark(state: Toggled, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    div()
        .size(px(16.))
        .rounded(px(4.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .border_color(theme.line_strong)
        .bg(theme.deep)
        .when(state != Toggled::False, |d| {
            d.border_color(theme.accent)
                .bg(theme.accent)
                .text_color(theme.on_accent)
        })
        .when(state == Toggled::True, |d| {
            d.child(icon(Icon::Check).size(px(12.)))
        })
        .when(state == Toggled::Mixed, |d| {
            d.child(div().w(px(8.)).h(px(2.)).bg(theme.on_accent))
        })
}

fn cell_content(table: &Table, i: usize, column: Column, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let entry = &table.entries()[i];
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
            let facts = &row.context;
            let stale = facts.has_stale_hint();
            let time = facts.checked_at.map(|at| {
                let when =
                    relatitor_core::query::history::when_text(at, std::time::SystemTime::now());
                if stale {
                    format!("Stale · checked {when}")
                } else {
                    format!("Checked {when}")
                }
            });
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(facts.group_label().to_owned()),
                        )
                        .when_some(facts.last.as_ref().filter(|_| !stale), |d, doc| {
                            let version = version_label(doc);
                            d.child(
                                SMALL
                                    .apply(div())
                                    .flex_none()
                                    .max_w(px(96.))
                                    .truncate()
                                    .text_color(theme.muted)
                                    .child(version.clone())
                                    .debug_selector(move || format!("fleet-version-{i}-{version}")),
                            )
                        }),
                )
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

fn label(table: &Table, entry: &Entry) -> String {
    match entry {
        Entry::Store(index) => {
            let row = &table.snapshot().rows[*index];
            format!("{} · {}", row.context_name(), row.name())
        }
        Entry::Group { key, members, .. } => {
            format!("{} · {} databases", key.heading(), members.len())
        }
    }
}

fn cell_body(
    cell: gpui::Stateful<gpui::Div>,
    table: &Table,
    i: usize,
    column: GridColumn,
    active: bool,
    cx: &App,
    activate: &(impl Fn(bool, &mut Window, &mut App) + Clone + 'static),
) -> gpui::Stateful<gpui::Div> {
    let entry = &table.entries()[i];
    let cell = match column {
        Select => checkbox(cell, table, i, active, cx),
        Data(Column::Name) => {
            let name = label(table, entry);
            let button = cell
                .role(Role::Button)
                .child(cell_content(table, i, Column::Name, cx));
            match entry {
                Entry::Group { collapsed, .. } => {
                    let verb = if *collapsed { "Expand" } else { "Collapse" };
                    button
                        .aria_label(format!("{verb} {name}"))
                        .aria_expanded(!collapsed)
                }
                Entry::Store(index) => button.aria_label(format!("Preview {name}")).when(
                    table.preview() == Some(&table.snapshot().rows[*index]),
                    |b| b.aria_value("Current preview"),
                ),
            }
        }
        Data(column) => return cell.child(cell_content(table, i, column, cx)),
    };
    let cell = if let Entry::Store(i) = entry {
        let row = &table.snapshot().rows[*i];
        let path = row.path.display();
        cell.aria_description(if row.context.checked_at.is_some() {
            format!("{path} · {}", context::details(row))
        } else {
            path.to_string()
        })
    } else {
        cell
    };
    // Activate the source entry even if a partially clipped cell's centre
    // is outside the viewport.
    let press = activate.clone();
    cell.on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
        press(false, w, cx)
    })
}

fn checkbox(
    cell: gpui::Stateful<gpui::Div>,
    table: &Table,
    i: usize,
    active: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let entry = &table.entries()[i];
    let count = table.checked(entry);
    let mut name = format!("Select {}", label(table, entry));
    let mixed = matches!(entry, Entry::Group { members, .. } if count > 0 && count < members.len());
    let state = if mixed {
        Toggled::Mixed
    } else if count == 0 {
        Toggled::False
    } else {
        Toggled::True
    };
    if let Entry::Group { collapsed, .. } = entry {
        // AccessKit macOS exposes mixed as true. Speak the exact
        // group state too, including when the children are hidden.
        let state = if *collapsed { "collapsed" } else { "expanded" };
        let mixed = if mixed { "mixed · " } else { "" };
        name.push_str(&format!(" · {state} · {mixed}{count} checked"));
    }
    cell.role(Role::CheckBox)
        .aria_label(name)
        .aria_toggled(state)
        .when(active, |d| d.aria_active_descendant())
        .child(checkmark(state, cx).debug_selector(move || format!("fleet-check-{i}")))
}

fn navigate<A: gpui::Action>(
    index: usize,
    cx: &Context<Shell>,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    cx.listener(move |shell, _, _, cx| {
        shell.fleet.table.move_to(index);
        shell.fleet.sync_list(true, cx);
        cx.stop_propagation();
    })
}

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    render_columns(shell, cx, COLUMNS)
}

pub(super) fn render_columns(
    shell: &Shell,
    cx: &mut Context<Shell>,
    columns: &'static [(GridColumn, &str, f32)],
) -> impl IntoElement + use<> {
    let table = &shell.fleet.table;
    let (sorted, direction) = table.sort();
    let sort = columns
        .iter()
        .position(|(key, ..)| *key == Data(sorted))
        .map(|i| (i, direction));
    let headers: Vec<_> = columns
        .iter()
        .map(|&(column, title, width)| {
            let header = Header::new(title, px(width));
            if column.align_end() {
                header.align_end()
            } else {
                header
            }
        })
        .collect();
    let active = table.entries().iter().position(
        |entry| matches!(entry,Entry::Store(i) if table.preview()==Some(&table.snapshot().rows[*i])),
    );
    let cursor = table.cursor().unwrap_or_default();
    let last = table.entries().len().saturating_sub(1);
    let page = page_rows(shell.fleet.list.viewport_height(), ROW_HEIGHT);
    let headers_owner = cx.entity().downgrade();
    let rows_owner = cx.entity().downgrade();
    let owner = cx.entity().downgrade();
    let grid = VirtualTable::new(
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
            let column = columns[col].0;
            let tooltip = column.tooltip(table, entry);
            let activate = move |shift: bool, window: &mut Window, cx: &mut App| {
                shell.update(cx, |shell, cx| {
                    let fleet = &mut shell.fleet;
                    window.focus(&fleet.list_focus, cx);
                    fleet.notice = None;
                    fleet.table.click_at(revision, i, column == Select, shift);
                    fleet.sync_list(true, cx);
                });
            };
            div()
                .id(("fleet-cell", col))
                .debug_selector(move || format!("fleet-cell-{i}-{col}"))
                .w_full()
                .h(px(ROW_HEIGHT - 1.))
                .flex()
                .items_center()
                .cursor_pointer()
                .when(column.align_end(), |d| d.justify_end())
                .when_some(tooltip, |d, t| d.tooltip(Tooltip::text(t, None)))
                .map(|cell| cell_body(cell, table, i, column, i == cursor, cx, &activate))
                .on_click(move |event, w, cx| activate(event.modifiers().shift, w, cx))
                .into_any_element()
        },
    )
    .track_focus(&shell.fleet.list_focus)
    .accessible_rows("Fleet databases", move |i, body, window, cx| {
        let Some(shell) = rows_owner.upgrade() else {
            return body.into_any_element();
        };
        let fleet = &shell.read(cx).fleet;
        let table = &fleet.table;
        let entry = &table.entries()[i];
        let id = SharedString::from(format!("fleet-{:?}", table.entry_key(entry)));
        body.id(id.clone())
            .accessibility_id(id)
            .role(Role::Row)
            .aria_row_index(i)
            .aria_label(label(table, entry))
            .when(i == cursor && fleet.list_focus.is_focused(window), |d| {
                d.debug_selector(|| "fleet-cursor".into())
                    .border_t_1()
                    .border_color(cx.theme().accent)
            })
            .into_any_element()
    })
    .rows_selected(move |index| active == Some(index))
    .sorted(sort)
    .on_header_click(move |col, _, cx| {
        headers_owner
            .update(cx, |shell, cx| {
                if let Data(column) = columns[col].0 {
                    shell.fleet.table.sort_by(column);
                    shell.fleet.sync_list(true, cx);
                }
            })
            .ok();
    });
    div()
        .size_full()
        .key_context(CONTEXT)
        .capture_action(navigate::<virtual_list::ScrollUp>(
            cursor.saturating_sub(1),
            cx,
        ))
        .capture_action(navigate::<virtual_list::ScrollDown>(
            (cursor + 1).min(last),
            cx,
        ))
        .capture_action(navigate::<virtual_list::PageUp>(
            cursor.saturating_sub(page),
            cx,
        ))
        .capture_action(navigate::<virtual_list::PageDown>(
            (cursor + page).min(last),
            cx,
        ))
        .capture_action(navigate::<virtual_list::ScrollToTop>(0, cx))
        .capture_action(navigate::<virtual_list::ScrollToBottom>(last, cx))
        .on_action(cx.listener(|s, _: &ToggleTarget, _, cx| {
            if let Some(index) = s.fleet.table.cursor() {
                s.fleet.table.click(index, true, false);
                s.fleet.sync_list(true, cx);
            }
        }))
        .on_action(cx.listener(|s, _: &ActivateEntry, _, cx| {
            if let Some(index) = s.fleet.table.cursor() {
                s.fleet.table.click(index, false, false);
                s.fleet.sync_list(true, cx);
            }
        }))
        .child(grid)
}
