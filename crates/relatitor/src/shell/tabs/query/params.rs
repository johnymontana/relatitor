//! The Params panel: one row per parameter, a name, a kind and a value. The
//! rows follow the `$names` the statement uses: a new name adds a row, and a
//! row the statement no longer uses goes only if nobody typed a value into
//! it. The core reads the rows into typed values
//! ([`relatitor_core::query::params_from_rows`]); nothing here builds Cypher.

use gpui::{App, AppContext as _, Context, Entity, IntoElement, div, prelude::*, px};
use relatitor_core::query::{ParamKind, ParamRow};
use relatitor_core::result::readable_datetime;
use relatitor_core::shell::DatabaseId;

use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::text_input::TextInput;

/// The inputs of one row.
pub struct ParamRowInputs {
    pub name: Entity<TextInput>,
    pub kind: ParamKind,
    pub value: Entity<TextInput>,
    /// Added for a `$name` in the statement, not by the user.
    auto: bool,
}

/// The panel's rows, and whether it is open.
#[derive(Default)]
pub struct ParamsPanel {
    rows: Vec<ParamRowInputs>,
    open: bool,
}

/// The value field's placeholder for `kind`: an example of the text it
/// takes, or `value`.
fn value_placeholder(kind: ParamKind) -> &'static str {
    kind.example().unwrap_or("value")
}

fn clean(name: &str) -> &str {
    let name = name.trim();
    name.strip_prefix('$').unwrap_or(name)
}

impl ParamsPanel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    pub fn rows(&self) -> &[ParamRowInputs] {
        &self.rows
    }

    fn row(name: &str, kind: ParamKind, value: &str, auto: bool, cx: &mut App) -> ParamRowInputs {
        ParamRowInputs {
            name: cx.new(|cx| {
                TextInput::new(cx)
                    .placeholder("name")
                    .mono(true)
                    .text_value(name)
            }),
            kind,
            value: cx.new(|cx| {
                TextInput::new(cx)
                    .placeholder(value_placeholder(kind))
                    .text_value(value)
            }),
            auto,
        }
    }

    /// Follows the statement's `$names`: adds a row for each name with none,
    /// and drops the rows the statement no longer uses, unless a value was
    /// typed into them or the user added them.
    pub fn sync_names(&mut self, names: &[String], cx: &mut App) {
        for name in names {
            let present = self
                .rows
                .iter()
                .any(|row| clean(row.name.read(cx).text()) == name);
            if !present {
                let row = Self::row(name, ParamKind::String, "", true, cx);
                self.rows.push(row);
            }
        }
        let cx: &App = cx;
        self.rows.retain(|row| {
            !row.auto
                || names.iter().any(|n| n == clean(row.name.read(cx).text()))
                || !row.value.read(cx).text().is_empty()
        });
    }

    /// Replaces every row with `rows`, as when a statement is loaded from the
    /// history or a finding.
    pub fn set_rows(&mut self, rows: &[ParamRow], cx: &mut App) {
        self.rows = rows
            .iter()
            .map(|row| Self::row(&row.name, row.kind, &row.text, false, cx))
            .collect();
    }

    /// Adds an empty row for the user to fill.
    pub fn add_row(&mut self, cx: &mut App) {
        let row = Self::row("", ParamKind::String, "", false, cx);
        self.rows.push(row);
    }

    pub fn remove_row(&mut self, at: usize) {
        if at < self.rows.len() {
            self.rows.remove(at);
        }
    }

    /// Changes row `at`'s kind; its value field's placeholder becomes an
    /// example of the kind, such as `2024-05-01` for a date.
    pub fn set_kind(&mut self, at: usize, kind: ParamKind, cx: &mut App) {
        if let Some(row) = self.rows.get_mut(at) {
            row.kind = kind;
            row.value.update(cx, |input, cx| {
                input.set_placeholder(value_placeholder(kind), cx)
            });
        }
    }

    /// The rows as typed, for the core to read.
    pub fn to_rows(&self, cx: &App) -> Vec<ParamRow> {
        self.rows
            .iter()
            .map(|row| ParamRow {
                name: row.name.read(cx).text().to_owned(),
                kind: row.kind,
                text: row.value.read(cx).text().to_owned(),
            })
            .collect()
    }
}

/// The panel, under the editor.
pub fn panel(id: DatabaseId, params: &ParamsPanel, cx: &mut Context<Shell>) -> impl IntoElement {
    let theme = cx.theme().clone();
    let shell = cx.entity().downgrade();
    let rows =
        params.rows.iter().enumerate().map(|(at, row)| {
            let kind_at = ParamKind::ALL
                .iter()
                .position(|k| *k == row.kind)
                .unwrap_or(0);
            let kinds = ParamKind::ALL.iter().fold(
                SegmentedControl::new(("param-kind", at)),
                |control, kind| control.option(Segment::new(kind.title())),
            );
            let shell_kind = shell.clone();
            let kinds = kinds.selected(kind_at).on_select(move |index, _, cx| {
                if let Some(kind) = ParamKind::ALL.get(*index).copied() {
                    shell_kind
                        .update(cx, |shell, cx| shell.set_query_param_kind(id, at, kind, cx))
                        .ok();
                }
            });
            let moved = row.kind.moved_datetime(row.value.read(cx).text());
            // Ten kinds are wider than the room beside a name and a value, so
            // they take their own line under the row, from its left edge
            // (issues #193, #351).
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().w(px(140.)).flex_none().child(row.name.clone()))
                        .child(div().flex_1().min_w_0().child(row.value.clone()))
                        .child(
                            Button::icon_only(
                                ("param-remove", at),
                                Icon::Close,
                                "Remove this parameter",
                            )
                            .on_click(cx.listener(
                                move |shell, _, _, cx| shell.remove_query_param(id, at, cx),
                            )),
                        ),
                )
                .when_some(moved, |this, dt| {
                    this.child(
                        SMALL
                            .apply(div())
                            .debug_selector(move || format!("param-moved-{at}"))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(theme.warn)
                            .child(icon(Icon::Warning).size(px(12.)))
                            .child(format!(
                                "Clocks skipped this time. Moved forward to {}.",
                                readable_datetime(&dt)
                            )),
                    )
                })
                // Ten kinds are wider than the narrowest Query tab, so the
                // line scrolls sideways inside the panel there rather than
                // running past it (issue #351).
                .child(
                    div()
                        .id(("param-kinds", at))
                        .debug_selector(move || format!("param-kinds-{at}"))
                        .w_full()
                        .overflow_x_scroll()
                        .child(
                            div().flex().child(
                                div()
                                    .debug_selector(move || format!("param-kinds-line-{at}"))
                                    .flex_none()
                                    .child(kinds),
                            ),
                        ),
                )
        });
    div()
        .debug_selector(|| "query-params-panel".into())
        .flex()
        .flex_none()
        .flex_col()
        .gap(px(6.))
        .px(px(12.))
        .py(px(8.))
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
        .when(params.rows.is_empty(), |this| {
            this.child(
                SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .child("The statement uses no $parameters. Add one to pass a value."),
            )
        })
        .children(rows)
        .child(
            div().flex().child(
                Button::new("param-add", "Add parameter")
                    .icon(Icon::Plus)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.add_query_param(id, cx))),
            ),
        )
}
