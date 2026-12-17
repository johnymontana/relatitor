//! Mappings, pair matrix and the exact statements read from each snapshot.

use super::super::compare::{identity, writer_controls};
use super::{
    ContentTab, Group, Mode, Report, Row, SessionError, Shell, Tool, current, current_mut, queries,
    retry, run, stop,
};
use crate::icons::Icon;
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, MONO, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::pill::{Pill, PillTone};
use crate::ui::tooltip::Tooltip;
use crate::ui::virtual_table::{Column, VirtualTable};
use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::fleet::content::{self, Coverage, NORMALIZATION};
use relatitor_core::shell::OpenDatabase;

impl ContentTab {
    pub(in crate::shell::home) fn render(
        &self,
        targets: &[Row],
        writers: &[Option<&OpenDatabase>],
        retrying: bool,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let busy = self.cancel.is_some();
        let heading = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .items_center()
            .child(
                div().debug_selector(|| "content-back".into()).child(
                    Button::new("content-back", "Schemas")
                        .icon(Icon::ChevronLeft)
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(Tool::Compare(tab)) = &mut s.fleet.tool {
                                tab.content = None;
                                cx.notify();
                            }
                        })),
                ),
            )
            .child(HEADING.text("Compare contents"))
            .children(Mode::ALL.into_iter().enumerate().map(|(i, mode)| {
                let active = mode == self.mode;
                div()
                    .debug_selector(move || format!("content-mode-{i}"))
                    .child(
                        Pill::new(("content-mode", i), mode.title())
                            .disabled(busy || retrying)
                            .tone(if active {
                                PillTone::Accent
                            } else {
                                PillTone::Neutral
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if !active && let Some(tab) = current_mut(s) {
                                    tab.setup(mode, cx);
                                }
                            })),
                    )
            }))
            .child(div().flex_1())
            .when(self.report.is_some(), |d| {
                d.child(div().debug_selector(|| "content-fields".into()).child(
                    Button::new("content-fields", "Change fields").on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(tab) = current_mut(s) {
                                tab.setup(tab.mode, cx);
                            }
                        },
                    )),
                ))
                .child(
                    div().debug_selector(|| "content-queries".into()).child(
                        Button::new(
                            "content-queries",
                            if self.show_queries {
                                "Show results"
                            } else {
                                "Show queries"
                            },
                        )
                        .on_click(cx.listener(|s, _, _, cx| queries(s, cx))),
                    ),
                )
            })
            .when(busy, |d| {
                d.child(
                    Button::new("content-stop", "Stop")
                        .on_click(cx.listener(|s, _, _, cx| stop(s, cx))),
                )
            })
            .when(!busy && !retrying && self.report.is_none(), |d| {
                d.child(
                    div().debug_selector(|| "content-run".into()).child(
                        Button::new("content-run", "Compare")
                            .kind(ButtonKind::Primary)
                            .disabled(!self.can_compare(cx))
                            .on_click(cx.listener(|s, _, _, cx| run(s, cx))),
                    ),
                )
            });
        let body = if let Some(report) = &self.report {
            if self.show_queries {
                query_view(report, writers, cx)
            } else {
                self.results(report, writers, cx)
            }
        } else if retrying {
            SMALL.text("Checking the schema again…").into_any_element()
        } else if busy {
            SMALL
                .text("Reading the selected fields in read-only snapshots…")
                .into_any_element()
        } else {
            self.inputs(targets, writers, cx)
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(10.))
            .child(heading)
            .child(
                SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .child(self.mode.rule()),
            )
            .when(self.mode != Mode::Values, |d| {
                d.child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child(NORMALIZATION),
                )
            })
            .when_some(self.error.as_ref(), |d, msg| {
                d.child(SMALL.apply(div()).text_color(theme.warn).child(msg.clone()))
            })
            .child(body)
            .into_any_element()
    }

    fn inputs(
        &self,
        targets: &[Row],
        writers: &[Option<&OpenDatabase>],
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let extra = self.mode.needs_property();
        let title = |label: &'static str| {
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .flex_1()
                .child(label)
        };
        div().id("content-inputs").flex_1().min_h_0().overflow_y_scroll()
            .when(!self.enough_readers(), |d| d.child(recovery(cx)))
            .child(div().flex().gap(px(10.)).pb(px(8.))
                .child(title("Database")).child(title("Label")).child(title("Name property"))
                .when(extra, |d| d.child(title(if self.mode == Mode::Vectors {"Vector property"} else {"Property"}))))
            .children(self.fields.iter().zip(targets).enumerate().map(|(i, (fields, target))| {
                let row = div().flex().items_center().gap(px(10.)).py(px(6.))
                    .child(div().id(("content-source", i)).flex_1().min_w_0()
                        .debug_selector(move || format!("content-source-{i}"))
                        .tooltip(Tooltip::text(target.path.display().to_string(), None))
                        .child(div().truncate().text_ellipsis_middle().child(identity(i, &target.name())))
                        .child(SMALL.apply(div()).truncate().text_color(theme.muted).child(target.path.display().to_string())));
                match fields {
                    Ok(fields) => self.editors(i, fields, row, cx),
                    Err(error) => {
                        let reason = match writers[i] {
                            Some(db) => writer_controls(i, db, cx),
                            None => SMALL.apply(div()).text_color(theme.warn).child(unavailable(error)),
                        };
                        row.child(reason.debug_selector(move || format!("content-unavailable-{i}")).flex_1().min_w_0())
                            .child(div().flex_1().flex().child(retry_button(i, cx)))
                            .when(extra, |d| d.child(div().flex_1()))
                    }
                }
            }))
            .child(SMALL.apply(div()).mt(px(10.)).text_color(theme.muted)
                .child("Review the field names before choosing Compare. Each readable database opens in its own read-only snapshot."))
            .into_any_element()
    }

    fn results(
        &self,
        report: &Report,
        writers: &[Option<&OpenDatabase>],
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (left, right) = self.rows.pair;
        let coverage = report.coverage(left, right);
        let title = pair_title(report, left, right, &coverage.label());
        let mut result = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(8.))
            .child(self.matrix(report, writers, cx));
        let summary = SMALL
            .apply(div().id("content-summary"))
            .debug_selector(|| "content-summary".into())
            .role(gpui::Role::Heading)
            .aria_label(title.clone())
            .child(title);
        let available = report.columns.iter().filter(|c| c.facts.is_ok()).count();
        if available < 2 {
            return result.child(summary).child(recovery(cx)).into_any_element();
        }
        let group = [
            None,
            Some(Group::Shared),
            Some(Group::LeftOnly),
            Some(Group::RightOnly),
        ];
        let header = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(summary)
            .children(group.into_iter().enumerate().map(|(i, g)| {
                let title = format!("{} · {}", g.map_or("All", Group::label), self.count(g));
                div()
                    .debug_selector(move || format!("content-group-{i}"))
                    .child(
                        Pill::new(("content-group", i), title)
                            .tone(if self.filter == g {
                                PillTone::Accent
                            } else {
                                PillTone::Neutral
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(tab) = current_mut(s) {
                                    tab.filter(g);
                                    cx.notify();
                                }
                            })),
                    )
            }));
        result = result.child(header);
        let reason = match coverage {
            Coverage::BothEmpty if self.mode == Mode::Relationships => {
                "Neither database has a relationship with two named endpoints of the selected label."
            }
            Coverage::BothEmpty => "Neither database has entries matching the selected fields.",
            Coverage::LeftEmpty => {
                "Only the right database has entries matching the selected fields."
            }
            Coverage::RightEmpty => {
                "Only the left database has entries matching the selected fields."
            }
            Coverage::OnlyNullShared => "The only shared value is NULL. No non-null values match.",
            Coverage::NoEligibleVectors => "No unique name has a nonzero vector in this database.",
            Coverage::NoComparablePairs if self.rows.shared.is_empty() => {
                "The selected fields have no names in common."
            }
            Coverage::NoComparablePairs => {
                "Each pair needs a name that occurs once in each database and two nonzero vectors of equal length."
            }
            Coverage::Unavailable | Coverage::Measured(_) => "",
        };
        if !reason.is_empty() {
            let message = format!("{reason} Use Change fields to check the mapping.");
            result = result.child(
                SMALL
                    .apply(div().id("content-reason"))
                    .role(gpui::Role::Status)
                    .aria_label(message.clone())
                    .child(message),
            );
        }
        if self.rows.all.is_empty() {
            return result.into_any_element();
        }
        if self.count(self.filter) == 0 {
            return result
                .child(SMALL.text("No matching rows."))
                .into_any_element();
        }
        let owner = cx.entity().downgrade();
        let key = match self.mode {
            Mode::Names | Mode::Vectors => "Name",
            Mode::Relationships => "Directed relationship",
            Mode::Values => "Typed value",
        };
        let headers = vec![
            Column::new(key, px(280.)),
            Column::new(identity(left, &report.columns[left].name), px(210.))
                .filename(report.columns[left].path.display().to_string())
                .subtitle("Left"),
            Column::new(identity(right, &report.columns[right].name), px(210.))
                .filename(report.columns[right].path.display().to_string())
                .subtitle("Right"),
            Column::new("Comparison", px(200.)),
        ];
        let table = VirtualTable::new(
            "content-details",
            &self.list,
            headers,
            move |i, col, _, cx| {
                let Some(shell) = owner.upgrade() else {
                    return div().into_any_element();
                };
                let Some(tab) = current(shell.read(cx)) else {
                    return div().into_any_element();
                };
                let row = match tab.rows.indices(tab.filter) {
                    Some(indices) => indices.get(i).and_then(|&k| tab.rows.all.get(k)),
                    None => tab.rows.all.get(i),
                };
                let Some(row) = row else {
                    return div().into_any_element();
                };
                let text = match col {
                    0 => &row.key,
                    1 => &row.left,
                    2 => &row.right,
                    _ => &row.note,
                };
                div()
                    .id(("content-cell", i * 4 + col))
                    .debug_selector(move || format!("content-row-{i}-{col}"))
                    .tooltip(Tooltip::text(text.clone(), None))
                    .child(div().truncate().child(text.clone()))
                    .into_any_element()
            },
        );
        result
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .border_1()
                    .border_color(theme.line)
                    .rounded(px(5.))
                    .bg(theme.deep)
                    .child(table),
            )
            .into_any_element()
    }

    fn matrix(
        &self,
        report: &Report,
        writers: &[Option<&OpenDatabase>],
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let columns = &report.columns;
        let caption = if report.mode == Mode::Vectors {
            "Pairs · similarity"
        } else {
            "Shared · overlap"
        };
        let cell = || div().w(px(190.)).flex_none().flex_grow_1().truncate();
        let label = |i: usize, row| MatrixLabel {
            i,
            row,
            text: identity(i, &columns[i].name),
            path: columns[i].path.display().to_string(),
        };
        div()
            .id("content-matrix")
            .max_h(px(235.))
            .overflow_scroll()
            .pb(px(6.))
            .child(
                SMALL
                    .apply(div())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(theme.muted)
                    .child(cell().child(caption))
                    .children((0..columns.len()).map(|i| label(i, false))),
            )
            .children(columns.iter().enumerate().map(|(i, c)| {
                let mapping = self.fields[i].as_ref().ok().map(|fields| fields.read(cx));
                let summary = profile(c, report.mode, mapping.as_ref());
                div()
                    .py(px(3.))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .items_center()
                            .child(label(i, true))
                            .children((0..columns.len()).map(|j| {
                                let coverage = report.coverage(i, j);
                                let unavailable = coverage == Coverage::Unavailable;
                                let text = coverage.label();
                                let title = pair_title(report, i, j, &text);
                                cell().child(
                                    div()
                                        .debug_selector(move || format!("content-pair-{i}-{j}"))
                                        .child(
                                            Button::new(
                                                ("content-pair", i * columns.len() + j),
                                                text,
                                            )
                                            .aria_label(title)
                                            .disabled(unavailable)
                                            .kind(if self.rows.pair == (i, j) && !unavailable {
                                                ButtonKind::Primary
                                            } else {
                                                ButtonKind::Default
                                            })
                                            .on_click(
                                                cx.listener(move |s, _, _, cx| {
                                                    if let Some(tab) = current_mut(s) {
                                                        tab.select((i, j), cx);
                                                    }
                                                }),
                                            ),
                                        ),
                                )
                            })),
                    )
                    .child(
                        SMALL
                            .apply(div())
                            .mt(px(2.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_color(if c.facts.is_err() {
                                theme.warn
                            } else {
                                theme.muted
                            })
                            .child(
                                div()
                                    .id(("content-profile", i))
                                    .role(gpui::Role::Status)
                                    .aria_label(summary.clone())
                                    .child(summary),
                            )
                            .when_some(writers[i], |d, writer| {
                                d.child(writer_controls(i, writer, cx))
                            })
                            .when(self.fields[i].is_err(), |d| d.child(retry_button(i, cx))),
                    )
            }))
            .into_any_element()
    }
}

fn pair_title(report: &Report, left: usize, right: usize, label: &str) -> String {
    format!(
        "{} and {} · {label}",
        identity(left, &report.columns[left].name),
        identity(right, &report.columns[right].name)
    )
}

#[derive(IntoElement)]
struct MatrixLabel {
    i: usize,
    row: bool,
    text: String,
    path: String,
}

impl RenderOnce for MatrixLabel {
    fn render(self, window: &mut gpui::Window, cx: &mut gpui::App) -> impl IntoElement {
        let (axis, role) = if self.row {
            ("row", gpui::Role::RowHeader)
        } else {
            ("column", gpui::Role::ColumnHeader)
        };
        let key = format!("content-{axis}-{}", self.i);
        let selector = key.clone();
        let cell = div()
            .id(key.clone())
            .debug_selector(move || selector.clone())
            .role(role)
            .aria_label(self.text.clone())
            .w(px(190.))
            .flex_none()
            .flex_grow_1()
            .child(div().truncate().text_ellipsis_middle().child(self.text));
        Tooltip::on_focus_and_hover(cell, key, self.path, 22., window, cx)
    }
}

fn recovery(cx: &Context<Shell>) -> impl IntoElement {
    SMALL
        .apply(div())
        .debug_selector(|| "content-recovery".into())
        .text_color(cx.theme().warn)
        .pb(px(8.))
        .child(content::RECOVERY)
}

fn retry_button(i: usize, cx: &mut Context<Shell>) -> impl IntoElement {
    div()
        .debug_selector(move || format!("content-retry-{i}"))
        .flex_none()
        .child(
            Button::new(
                ("content-retry", i),
                format!("Retry {}", char::from(b'A' + i as u8)),
            )
            .on_click(cx.listener(move |s, _, _, cx| retry(s, Some(i), cx))),
        )
}

fn unavailable(error: &SessionError) -> String {
    match error {
        SessionError::Locked { .. } => "Unavailable · Writer active at last check".into(),
        SessionError::Cancelled => "Unavailable · Stopped".into(),
        _ => format!("Unavailable · {error}"),
    }
}

fn profile(column: &content::Column, mode: Mode, mapping: Option<&content::Mapping>) -> String {
    let p = match &column.facts {
        Ok(facts) => &facts.profile,
        Err(error) => return unavailable(error),
    };
    let mut summary = String::new();
    if let Some(mapping) = mapping {
        summary.push_str(&format!("{}.{} · ", mapping.label, mapping.name));
        if mode.needs_property() {
            summary.push_str(&format!("{} · ", mapping.property));
        }
    }
    if mode == Mode::Values {
        summary.push_str(&format!(
            "{} non-null · {} NULL · ",
            p.non_null,
            p.nodes - p.non_null
        ));
    }
    summary.push_str(&format!(
        "{} nodes · {} unnamed · {} duplicate names",
        p.nodes,
        p.unnamed,
        p.duplicates.len()
    ));
    if !p.duplicates.is_empty() {
        let sample = p
            .duplicates
            .iter()
            .take(3)
            .map(|(name, count)| format!("{name} × {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        summary.push_str(&format!(" ({sample})"));
    }
    if mode == Mode::Relationships {
        summary.push_str(&format!(" · {} skipped relationships", p.skipped_edges));
    }
    if mode == Mode::Vectors {
        for (dims, count) in &p.dimensions {
            summary.push_str(&format!(" · {count} × {dims}D"));
        }
        if let Some(sparsity) = p.sparsity() {
            summary.push_str(&format!(" · {:.1}% sparsity", 100. * sparsity));
        }
        summary.push_str(&format!(" · {} without a vector", p.skipped_vectors));
    }
    summary
}

fn query_view(
    report: &Report,
    writers: &[Option<&OpenDatabase>],
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    div()
        .id("content-statements")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .children(report.columns.iter().enumerate().map(|(i, column)| {
            div()
                .debug_selector(move || format!("content-trace-{i}"))
                .mb(px(12.))
                .child(HEADING.text(format!(
                    "{} · {} statements",
                    identity(i, &column.name),
                    column.queries.len()
                )))
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child(column.path.display().to_string()),
                )
                .when_some(column.facts.as_ref().err(), |d, error| {
                    d.child(
                        SMALL
                            .apply(div())
                            .text_color(theme.warn)
                            .child(unavailable(error)),
                    )
                })
                .when_some(writers[i], |d, writer| {
                    d.child(writer_controls(i, writer, cx))
                })
                .children(column.queries.iter().map(|q| {
                    let params = q
                        .params
                        .iter()
                        .map(|(key, value)| {
                            format!(
                                "${key} = {}",
                                relatitor_core::result::table::cell_text(value)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    MONO.apply(div())
                        .mt(px(8.))
                        .child(div().child(q.statement.clone()))
                        .child(div().text_color(theme.muted).child(params))
                }))
        }))
        .into_any_element()
}
