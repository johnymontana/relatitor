//! Read-only fleet summary, controls and checkpoint preview.

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::catalog::{CatalogState, format_size};
use relatitor_core::fleet::{
    Row, Status,
    compare::RANGE,
    table::{Column, GroupBy},
};

use super::{Destination, Shell, Tool, context, recent_name, table};
use crate::icons::Icon;
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::key_value::KeyValueRow;
use crate::ui::pill::{Pill, PillTone};
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::tooltip::Tooltip;
use table::{number, status};

pub fn home(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let fleet = &shell.fleet;
    let folders = fleet.sources.watched_folders.len();
    let issues = fleet.table.snapshot().issues.len();
    let title = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .flex_none()
        .child(HEADING.text("Fleet"))
        .child(
            Pill::new("fleet-folders", format!("Watched folders · {folders}"))
                .icon(Icon::Folder)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.fleet.folders_open = !shell.fleet.folders_open;
                    cx.notify();
                })),
        )
        .when(issues > 0, |d| {
            d.child(
                Pill::new("fleet-issues", format!("Scan issues · {issues}"))
                    .tone(PillTone::Warning)
                    .icon(Icon::Warning)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.fleet.folders_open = true;
                        cx.notify();
                    })),
            )
        })
        .when(fleet.tool.is_none(), |d| {
            d.child(super::review::controls(shell, cx))
        })
        .child(div().flex_1())
        .child(
            Button::new("fleet-watch", "Watch folder…")
                .icon(Icon::FolderPlus)
                .disabled(!fleet.ready)
                .on_click(cx.listener(|shell, _, _, cx| shell.watch_dialog(cx))),
        )
        .child(
            Button::new("open-database", "Open…")
                .kind(ButtonKind::Primary)
                .icon(Icon::Database)
                .on_click(cx.listener(|shell, _, _, cx| shell.open_dialog(cx))),
        );
    let content = if let Some(tool) = &fleet.tool {
        match tool {
            Tool::Demo(panel) => panel.render(shell, cx),
            Tool::Review(review) => review.render(shell, cx),
            Tool::Investigation(search) => search.render(shell, cx),
            Tool::Maintenance(tab) => tab.render(shell, cx),
            Tool::Compare(tab) => tab.render(shell, cx),
            Tool::QueryAcross(tab) => tab.render(shell, cx),
            Tool::Compose(panel) => panel.render(shell, cx),
        }
    } else {
        let grid = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(10.))
            .child(summary(&fleet.table.snapshot().rows, cx))
            .child(filters(shell, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .border_1()
                    .border_color(theme.line)
                    .rounded(px(5.))
                    .bg(theme.deep)
                    .child(if fleet.list.count() > 0 {
                        table::render(shell, cx).into_any_element()
                    } else if shell.can_try_demo() {
                        shell.demo_offer(cx)
                    } else {
                        let message = if fleet.loading || fleet.scanning {
                            "Reading checkpoint metadata…"
                        } else if !fleet.table.snapshot().rows.is_empty() {
                            "No databases match these filters."
                        } else {
                            "Watch a folder, open a database or drop a folder or .rl file here."
                        };
                        div()
                            .size_full()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .items_center()
                            .justify_center()
                            .child(message)
                            .child(
                                SMALL
                                    .apply(div())
                                    .text_color(theme.muted)
                                    .child("Databases open read-only as snapshots."),
                            )
                            .into_any_element()
                    }),
            )
            .child(actions(shell, cx));
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .gap(px(14.))
            .child(grid)
            .when_some(fleet.table.preview(), |d, row| {
                d.child(preview(shell, row, cx))
            })
            .into_any_element()
    };
    div()
        .id("home")
        .debug_selector(|| "home".into())
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.ground)
        .gap(px(12.))
        .p(px(16.))
        .overflow_hidden()
        .child(title)
        .when(fleet.tool.is_none() && fleet.review.confirming(), |d| {
            d.child(super::review::confirmation(shell, cx))
        })
        .when(fleet.folders_open, |d| {
            d.child(folders_and_issues(shell, cx))
        })
        .when_some(fleet.notice.as_ref(), |d, msg| {
            d.child(
                div()
                    .debug_selector(|| "fleet-notice".into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(theme.warn)
                    .child(msg.clone())
                    .child(
                        Button::icon_only("fleet-dismiss", Icon::Close, "Dismiss").on_click(
                            cx.listener(|shell, _, _, cx| {
                                shell.fleet.notice = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
        })
        .when(!shell.recents().is_empty() && fleet.tool.is_none(), |d| {
            d.child(
                div()
                    .id("fleet-recents")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_none()
                    .overflow_x_scroll()
                    .child(SMALL.apply(div()).text_color(theme.muted).child("Recent"))
                    .children(shell.recents().iter().take(5).enumerate().map(|(i, path)| {
                        let path = path.clone();
                        div()
                            .id(("recent", i))
                            .debug_selector(move || format!("recent-{i}"))
                            .flex_none()
                            .child(
                                Pill::new(("fleet-recent", i), recent_name(&path))
                                    .icon(Icon::Database)
                                    .bounded_label(px(196.), path.display().to_string())
                                    .on_click(cx.listener(move |shell, _, _, cx| {
                                        shell.open_recent(&path, cx);
                                    })),
                            )
                    })),
            )
        })
        .child(content)
        .into_any_element()
}

fn folders_and_issues(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let folders = &shell.fleet.sources.watched_folders;
    div()
        .id("fleet-folder-list")
        .flex()
        .flex_col()
        .max_h(px(132.))
        .overflow_y_scroll()
        .p(px(8.))
        .gap(px(4.))
        .bg(theme.raised)
        .rounded(px(4.))
        .when(folders.is_empty(), |d| {
            d.child("Only recent databases are listed.")
        })
        .children(folders.iter().enumerate().map(|(i, path)| {
            let path = path.clone();
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().truncate().child(path.display().to_string()))
                .child(
                    Button::new(("fleet-unwatch", i), "Stop watching").on_click(cx.listener(
                        move |shell, _, _, cx| shell.change_folders(vec![path.clone()], true, cx),
                    )),
                )
        }))
        .children(shell.fleet.table.snapshot().issues.iter().map(|issue| {
            SMALL.apply(div()).text_color(theme.warn).child(format!(
                "{} · {}",
                issue.path.display(),
                issue.message
            ))
        }))
        .into_any_element()
}

fn summary(rows: &[Row], cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let total = |key: Column| {
        let mut count = 0;
        let sum = rows
            .iter()
            .filter_map(|row| key.number(row))
            .fold(0u64, |sum, n| {
                count += 1;
                sum.saturating_add(n)
            });
        if count == 0 && !rows.is_empty() {
            return "Unknown".to_owned();
        }
        let value = if key == Column::Size {
            format_size(sum)
        } else {
            number(Some(sum))
        };
        if count < rows.len() {
            format!("{value}+")
        } else {
            value
        }
    };
    let busy = rows
        .iter()
        .filter(|row| row.status == Status::WriterActive)
        .count();
    let tiles = [
        ("Databases", rows.len().to_string()),
        ("On disk", total(Column::Size)),
        ("Nodes", total(Column::Nodes)),
        ("Relationships", total(Column::Relationships)),
        ("Writers", busy.to_string()),
    ];
    div()
        .debug_selector(|| "fleet-summary".into())
        .flex()
        .flex_none()
        .flex_wrap()
        .gap(px(8.))
        .children(tiles.into_iter().enumerate().map(|(i, (label, value))| {
            div()
                .id(("fleet-metric", i))
                .debug_selector(move || format!("fleet-metric-{i}"))
                .flex()
                .flex_col()
                // Share spare space, but move a whole card to the next
                // line before shortening a count or its trailing plus.
                .flex_auto()
                .flex_shrink_0()
                .min_w(px(112.))
                .items_start()
                .px(px(10.))
                .py(px(7.))
                .rounded(px(5.))
                .bg(theme.raised)
                .border_1()
                .border_color(theme.line)
                .tooltip(Tooltip::text(
                    format!("{label} · {value}. A + omits unknown counts."),
                    None,
                ))
                .child(
                    SMALL
                        .apply(div())
                        .whitespace_nowrap()
                        .text_color(theme.muted)
                        .child(label),
                )
                .child(
                    HEADING
                        .apply(div())
                        .debug_selector(move || format!("fleet-total-{i}"))
                        .whitespace_nowrap()
                        .when(i == 4 && busy > 0, |d| d.text_color(theme.warn))
                        .child(value),
                )
        }))
        .into_any_element()
}

fn filters(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let fleet = &shell.fleet;
    let mut tags: BTreeSet<&str> = fleet
        .table
        .snapshot()
        .rows
        .iter()
        .flat_map(|row| row.tags.iter().map(String::as_str))
        .collect();
    tags.extend(fleet.table.tag());
    div()
        .flex()
        .flex_none()
        .gap(px(10.))
        .items_center()
        .flex_wrap()
        .child(
            div()
                .debug_selector(|| "fleet-filter".into())
                .flex_1()
                .min_w(px(160.))
                .child(fleet.filter.clone()),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(6.))
                .items_center()
                .child(SMALL.text("Group by"))
                .child(
                    SegmentedControl::new("fleet-group-by")
                        .option(Segment::new("Filename"))
                        .option(Segment::new("Ontology name"))
                        .selected(usize::from(fleet.table.grouping() == GroupBy::Ontology))
                        .on_select(cx.listener(|s, i, _, cx| {
                            s.fleet.group(
                                if *i == 0 {
                                    GroupBy::Filename
                                } else {
                                    GroupBy::Ontology
                                },
                                cx,
                            );
                        })),
                ),
        )
        .child(
            div().debug_selector(|| "fleet-check-names".into()).child(
                Button::new(
                    "fleet-check-names",
                    if fleet.checking {
                        "Checking ontology names…"
                    } else {
                        "Check ontology names…"
                    },
                )
                .disabled(fleet.checking || fleet.table.selected().is_empty())
                .on_click(cx.listener(|s, _, _, cx| s.fleet.choose(Destination::CheckNames, cx))),
            ),
        )
        .when(!tags.is_empty(), |d| {
            d.child(
                div()
                    .id("fleet-tag-filters")
                    .min_w(px(96.))
                    .flex()
                    .flex_1()
                    .gap(px(6.))
                    .overflow_x_scroll()
                    .children(tags.into_iter().enumerate().map(|(i, tag)| {
                        let active = fleet.table.tag() == Some(tag);
                        let tag = tag.to_owned();
                        div()
                            .debug_selector(move || format!("fleet-filter-tag-{i}"))
                            .flex_none()
                            .child(
                                Pill::new(("fleet-filter", i), tag.clone())
                                    .icon(Icon::Tag)
                                    .tone(if active {
                                        PillTone::Accent
                                    } else {
                                        PillTone::Neutral
                                    })
                                    .on_click(cx.listener(move |shell, _, _, cx| {
                                        shell
                                            .fleet
                                            .table
                                            .filter_tag((!active).then(|| tag.clone()));
                                        shell.fleet.sync_list(cx);
                                        shell.fleet.reveal_cursor();
                                        cx.notify();
                                    })),
                            )
                    })),
            )
        })
        .into_any_element()
}

fn actions(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let fleet = &shell.fleet;
    let n = fleet.table.selected().len();
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .id("fleet-selection-count")
                .role(gpui::Role::Status)
                .aria_label("Fleet selection")
                .aria_value(format!("{n} selected"))
                .a11y_synthetic_children(|tree| {
                    tree.parent_node().set_live(accesskit::Live::Polite)
                })
                .child(
                    Pill::new("fleet-clear", format!("{n} selected"))
                        .icon(Icon::Close)
                        .disabled(n == 0)
                        .on_click(cx.listener(|shell, _, _, cx| {
                            shell.fleet.table.clear_selection();
                            cx.notify();
                        })),
                ),
        )
        .child(
            div().debug_selector(|| "fleet-search".into()).child(
                Button::new("fleet-search", "Search contexts…")
                    .disabled(n == 0)
                    .on_click(cx.listener(|s, _, _, cx| s.fleet.search_contexts(cx))),
            ),
        )
        .child(
            div().debug_selector(|| "fleet-compare".into()).child(
                Button::new("fleet-compare", "Compare")
                    .disabled(!RANGE.contains(&n))
                    .on_click(
                        cx.listener(|shell, _, _, cx| shell.fleet.choose(Destination::Compare, cx)),
                    ),
            ),
        )
        .child(
            div().debug_selector(|| "fleet-query".into()).child(
                Button::new("fleet-query", "Query across")
                    .disabled(n == 0)
                    .on_click(cx.listener(|shell, _, _, cx| {
                        shell.fleet.choose(Destination::QueryAcross, cx)
                    })),
            ),
        )
        .child(
            div().debug_selector(|| "fleet-compose".into()).child(
                Button::new("fleet-compose", "Compose")
                    .disabled(fleet.composable().is_none())
                    .on_click(cx.listener(|s, _, _, cx| s.start_compose(cx))),
            ),
        )
        .child(
            div().debug_selector(|| "fleet-actions".into()).child(
                Button::new("fleet-actions", "Actions…")
                    .disabled(n == 0)
                    .on_click(cx.listener(|s, _, window, cx| s.maintain(None, window, cx))),
            ),
        )
        .child(div().w(px(120.)).child(fleet.tag.clone()))
        .child(
            Button::new("fleet-add-tag", "Add tag")
                .disabled(fleet.table.preview().is_none())
                .on_click(cx.listener(|shell, _, _, cx| shell.change_tag(false, cx))),
        )
        .child(
            Button::new("fleet-remove-tag", "Remove tag")
                .disabled(fleet.table.preview().is_none())
                .on_click(cx.listener(|shell, _, _, cx| shell.change_tag(true, cx))),
        )
        .into_any_element()
}

fn preview(shell: &Shell, row: &Row, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let facts = row.metadata.as_ref();
    let catalog = row.catalog();
    let loaded = shell
        .workspace()
        .find(&row.path)
        .and_then(|id| shell.workspace().get(id))
        .and_then(|db| match db.catalog() {
            CatalogState::Loaded(catalog) => Some(catalog),
            _ => None,
        });
    let vault = facts
        .filter(|m| m.store.form == relatitor_core::session::StoreForm::MarkdownVault)
        .map(|m| m.store.unbootstrapped_vault());
    let name = if row.cached_while_locked {
        "Cached checkpoint"
    } else {
        "Last checkpoint"
    };
    div()
        .id("fleet-preview")
        .debug_selector(|| "fleet-preview".into())
        .flex()
        .flex_col()
        .flex_none()
        .w(px(280.))
        .border_l_1()
        .border_color(theme.line)
        .pl(px(14.))
        .gap(px(8.))
        .overflow_y_scroll()
        .child(SectionCaption::new("Preview").end(status(row, usize::MAX)))
        .child(
            HEADING
                .apply(div().id("fleet-preview-name"))
                .flex_none()
                .overflow_x_scroll()
                .whitespace_nowrap()
                .child(row.context_name()),
        )
        .child(
            SMALL
                .apply(div().id("fleet-preview-path"))
                .debug_selector(|| "fleet-preview-path".into())
                .flex_none()
                .overflow_x_scroll()
                .text_color(theme.muted)
                .child(row.path.display().to_string()),
        )
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(
                    div().debug_selector(|| "fleet-open".into()).child(
                        Button::new(
                            "fleet-open",
                            if shell.fleet_is_open(&row.path) {
                                "Switch to database"
                            } else {
                                "Open read-only"
                            },
                        )
                        .kind(ButtonKind::Primary)
                        .on_click(cx.listener(|shell, _, _, cx| shell.open_preview(cx))),
                    ),
                )
                .child(
                    Button::new("fleet-reveal", "Reveal")
                        .icon(Icon::Folder)
                        .on_click(cx.listener(|shell, _, _, cx| shell.reveal_preview(cx))),
                ),
        )
        .when(
            row.status == Status::WriterActive && !shell.fleet_is_open(&row.path),
            |d| {
                let path = row.path.clone();
                d.child(
                    div()
                        .debug_selector(|| "fleet-connect-served".into())
                        .child(
                            Button::new(
                                "fleet-connect-served",
                                "Connect through the served endpoint",
                            )
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.remote_for_locked_path(&path, cx)),
                            ),
                        ),
                )
            },
        )
        .child(SectionCaption::new("Context name").rule())
        .child(
            SMALL
                .apply(div().id("fleet-suggestion"))
                .flex_none()
                .overflow_x_scroll()
                .text_color(theme.muted)
                .child(format!("Suggested from path · {}", row.suggested_name())),
        )
        .child(
            div()
                .debug_selector(|| "fleet-name".into())
                .flex_none()
                .child(shell.fleet.name.clone()),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(6.))
                .child(
                    div().debug_selector(|| "fleet-use-name".into()).child(
                        Button::new("fleet-use-name", "Use name")
                            .on_click(cx.listener(|s, _, _, cx| s.correct_name(false, cx))),
                    ),
                )
                .child(
                    div().debug_selector(|| "fleet-reset-name".into()).child(
                        Button::new("fleet-reset-name", "Reset")
                            .disabled(row.context.correction.is_none())
                            .on_click(cx.listener(|s, _, _, cx| s.correct_name(true, cx))),
                    ),
                ),
        )
        .child(super::review::preview(shell, row, cx))
        .child(SectionCaption::new("Ontology").rule())
        .child(
            SMALL
                .apply(div().id("fleet-ontology-details"))
                .debug_selector(|| "fleet-ontology-details".into())
                .flex_none()
                .overflow_x_scroll()
                .child(context::details(row)),
        )
        .child(KeyValueRow::new("Form", row.form_name()))
        .child(KeyValueRow::new(
            "Format",
            row.format().unwrap_or_else(|| "Unknown".into()),
        ))
        .when_some(vault, |d, unbootstrapped| {
            let state = if unbootstrapped {
                "Unbootstrapped · opens read-only in memory"
            } else {
                "Bootstrapped"
            };
            d.child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "fleet-vault-state".into())
                    .text_color(theme.muted)
                    .child(state),
            )
        })
        .when_some(facts.and_then(|m| m.store.format_version), |d, v| {
            d.child(KeyValueRow::new("Store version", format!("v{v}")))
        })
        .when_some(facts, |d, m| {
            d.child(KeyValueRow::new("On disk", format_size(m.total_bytes)))
        })
        .when(!row.tags.is_empty(), |d| {
            d.child(KeyValueRow::new("Tags", row.tags.join(" · ")))
        })
        .when(vault != Some(true), |d| {
            d.child(SectionCaption::new(name).rule())
                .child(KeyValueRow::new("Nodes", number(Column::Nodes.number(row))))
                .child(KeyValueRow::new(
                    "Relationships",
                    number(Column::Relationships.number(row)),
                ))
                .child(KeyValueRow::new(
                    "LSN",
                    number(Column::Checkpoint.number(row)),
                ))
                .when_some(facts, |d, m| {
                    d.child(KeyValueRow::new("WAL segments", m.wal_segments.to_string()))
                })
                .when(catalog.is_none(), |d| {
                    d.child(
                        SMALL
                            .apply(div())
                            .text_color(theme.muted)
                            .child("No catalog is available from this checkpoint."),
                    )
                })
        })
        .when_some(catalog, |d, catalog| {
            d.child(
                SectionCaption::new("Indexes")
                    .count(catalog.indexes.len() as u64)
                    .rule(),
            )
            .children(catalog.indexes.iter().map(|idx| {
                SMALL.text(format!(
                    "{} · {} · {} ({})",
                    idx.name,
                    idx.kind,
                    idx.labels_or_types.join(", "),
                    idx.properties.join(", ")
                ))
            }))
            .child(
                SectionCaption::new("Constraints")
                    .count(catalog.constraints.len() as u64)
                    .rule(),
            )
            .children(catalog.constraints.iter().map(|c| {
                SMALL.text(format!(
                    "{} · {} · {} ({})",
                    c.name,
                    c.kind,
                    c.label_or_type,
                    c.properties.join(", ")
                ))
            }))
        })
        .when_some(loaded, |d, catalog| {
            d.child(SectionCaption::new("Labels · open session").rule())
                .children(
                    catalog
                        .labels
                        .iter()
                        .map(|l| KeyValueRow::new(l.name.clone(), number(l.count.known()))),
                )
        })
        .when(loaded.is_none(), |d| {
            d.child(SectionCaption::new("Labels in catalog").rule())
                .children(
                    row.catalog_labels()
                        .into_iter()
                        .map(|name| SMALL.text(name.to_owned())),
                )
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child("Open to see all labels and their counts."),
                )
        })
        .into_any_element()
}
