//! The full view and narrow panel use the same question, answer and controls.
//! Only the tab can host the database's single graph surface (ADR-0047).
mod composer;
mod trace;

#[cfg(test)]
pub(super) use trace::diagnostic;

use gpui::{AnyElement, Bounds, Context, Window, canvas, div, fill, point, prelude::*, px, size};
use relatitor_core::ask::Outcome;
use relatitor_core::settings::AiDataSwitches;
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenDatabase, OpenState};

use super::{Composer, Shell, Thread};
use crate::icons::{Icon, icon};
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::{Button, ButtonKind, button_look};
use crate::ui::interaction::Interactive;
use crate::ui::tooltip::Tooltip;

pub(super) fn row() -> gpui::Div {
    div().flex().items_center().flex_wrap().gap(px(8.))
}

pub(super) fn column() -> gpui::Div {
    div().flex().flex_col().gap(px(8.)).min_w_0()
}

pub(super) fn disclosure(switches: AiDataSwitches) -> String {
    let mut words =
        "Sends your question and thread with schema or ontology and index details".to_owned();
    if switches.sample_values {
        words.push_str(", sample property values");
    }
    if switches.result_rows {
        words.push_str(", previous result rows on follow-ups");
    }
    words.push('.');
    words
}

pub(super) fn rows_shown(count: usize) -> String {
    format!(
        "{} shown",
        super::super::query::views::table::rows_words(count)
    )
}

pub(in crate::shell) fn render(
    shell: &Shell,
    _: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    content(shell, false, cx)
}

/// The selector and every option must fit even at the minimum inspector
/// width. Keep the suffix (often the only difference between runs).
#[derive(IntoElement)]
struct Target {
    database: relatitor_core::shell::DatabaseRef,
    option: Option<DatabaseId>,
    expanded: bool,
    disabled: bool,
    shell: gpui::WeakEntity<Shell>,
}

impl RenderOnce for Target {
    fn render(self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let option = self.option;
        let key = option.map_or(0, |id| id.get() + 1);
        let focus = window
            .use_keyed_state(("ask-target-focus", key), cx, |_, cx| {
                cx.focus_handle().tab_index(0).tab_stop(true)
            })
            .read(cx)
            .clone();
        let focused = focus.is_focused(window) && window.last_input_was_keyboard();
        let name = self.database.name.clone();
        let path = self.database.path().to_string_lossy().into_owned();
        let control = div()
            .id(("ask-target", key))
            .role(gpui::Role::Button)
            .aria_label(format!("Database · {name}"))
            .aria_description(path.clone())
            .when(option.is_none(), |el| el.aria_expanded(self.expanded))
            .debug_selector(move || format!("ask-target-{key}"))
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .w_full()
            .flex_none()
            .px(px(10.))
            .h(px(26.))
            .border_1()
            .rounded(px(6.))
            .child(
                div()
                    .debug_selector(move || format!("ask-target-label-{key}"))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis_middle()
                    .whitespace_nowrap()
                    .child(name.clone()),
            )
            .when(option.is_none(), |el| {
                el.child(
                    div()
                        .debug_selector(|| "ask-target-chevron".into())
                        .flex_none()
                        .child(icon(Icon::ChevronDown).size(px(14.))),
                )
            });
        let button = Interactive::new(self.disabled, None)
            .apply(
                control,
                |state| button_look(ButtonKind::Default, state, &theme),
                &theme,
            )
            .tooltip(Tooltip::text(format!("{name} · {path}"), None))
            .when(!self.disabled, |el| {
                el.track_focus(&focus).on_click(move |_, _, cx| {
                    self.shell
                        .update(cx, |shell, cx| {
                            if let Some(id) = option {
                                shell.ask.picking = false;
                                shell.route.workspace_mut().activate(id);
                            } else {
                                shell.ask.picking = !shell.ask.picking;
                            }
                            cx.notify();
                        })
                        .ok();
                })
            });
        column().flex_none().child(button).when(focused, |el| {
            el.child(
                SMALL
                    .apply(div())
                    .debug_selector(move || format!("ask-target-full-{key}"))
                    .text_color(theme.muted)
                    .min_w_0()
                    .whitespace_normal()
                    .child(format!("{name}\n{path}")),
            )
        })
    }
}

pub(in crate::shell) fn panel(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let workspace = shell.route.workspace();
    let Some(active) = workspace.active() else {
        return div()
            .child("Open a database to ask a question.")
            .into_any_element();
    };
    let mut panel = column()
        .px(px(12.))
        .pt(px(8.))
        .size_full()
        .min_h_0()
        .child(Target {
            database: active.database().clone(),
            option: None,
            expanded: shell.ask.picking,
            disabled: false,
            shell: cx.entity().downgrade(),
        });
    if shell.ask.picking {
        let mut list = column()
            .id("ask-databases")
            .max_h(px(172.))
            .overflow_y_scroll();
        for db in workspace.iter() {
            list = list.child(Target {
                database: db.database().clone(),
                option: Some(db.id()),
                expanded: false,
                disabled: db.state() != &OpenState::Open,
                shell: cx.entity().downgrade(),
            });
        }
        panel = panel.child(list);
    }
    // The input entity, result table and sharing switches must render only once.
    if shell.route.is_showing(DatabaseTab::Ask) {
        panel
            .child("The conversation is open in the Ask tab.")
            .into_any_element()
    } else {
        panel.child(content(shell, true, cx)).into_any_element()
    }
}

fn content(shell: &Shell, panel: bool, cx: &mut Context<Shell>) -> AnyElement {
    let Some(db) = shell.route.workspace().active() else {
        return div().into_any_element();
    };
    let id = db.id();
    let Some(composer) = shell.ask.selected(id) else {
        return div().child("Waiting for the database…").into_any_element();
    };
    let thread = composer.thread();
    let mut controls = composer::controls(shell, db, composer, panel, cx);
    let mut toolbar = None;
    if let Some(answer) = &thread.answer {
        controls = controls.child(trace::render(composer, id, &answer.trace, cx));
        match &answer.outcome {
            Err(error) => controls = controls.child(error.to_string()),
            Ok(Outcome::NeedsApproval) if matches!(composer, Composer::Ordinary(_)) => {
                controls = controls.child(approval(cx))
            }
            Ok(outcome) => toolbar = Some(answer_actions(shell, db, thread, outcome, panel, cx)),
        }
    }
    let scroll = thread.controls_scroll.clone();
    let mut body = column()
        .relative()
        .flex_1()
        .min_h_0()
        .size_full()
        .when(!panel, |b| b.p(px(16.)))
        .debug_selector(|| "ask-body".into())
        .child(controls)
        // Paint from current-frame geometry. A new answer, expanded draft or
        // narrower window can all change the scroll range without a scroll event.
        .child(
            canvas(
                |_, _, _| (),
                move |_, _, window, cx| {
                    let range = scroll.max_offset().y;
                    let bounds = scroll.bounds();
                    let height = bounds.size.height;
                    if range > px(0.) && height > px(0.) {
                        let thumb = (height * (height / (range + height)))
                            .max(px(16.))
                            .min(height);
                        let top = bounds.top() + (height - thumb) * (-scroll.offset().y / range);
                        window.paint_quad(fill(
                            Bounds::new(point(bounds.right() - px(3.), top), size(px(3.), thumb)),
                            cx.theme().line_strong,
                        ));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .children(toolbar);
    if let Some(table) = &thread.table {
        let result = if thread.graph && !panel {
            super::super::graph_or(shell, DatabaseTab::Ask, || {
                div().child("Graph unavailable here.").into_any_element()
            })
        } else {
            table.clone().into_any_element()
        };
        // At minimum rail width all three export actions can occupy
        // separate lines. Leave room for them, a header and a result row.
        body = body.child(
            div()
                .flex_1()
                .min_h_0()
                .when(panel, |el| el.min_h(px(190.)))
                .min_w_0()
                .child(result),
        );
    }
    body.into_any_element()
}

fn approval(cx: &mut Context<Shell>) -> gpui::Div {
    column()
                    .flex_none()
                    .debug_selector(|| "ask-approval".into())
                    .child("This statement would change the database. Enter edit mode to review the targets. Only Commit writes changes.")
                    .child(div().debug_selector(|| "ask-approve".into()).child(
                        Button::new("ask-approve", "Review in edit mode…")
                            .on_click(cx.listener(|s, _, _, cx| s.review_ask_write(cx))),
                    ))
}

fn answer_actions(
    shell: &Shell,
    db: &OpenDatabase,
    thread: &Thread,
    outcome: &Outcome,
    panel: bool,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let id = db.id();
    match outcome {
        Outcome::Suggestion => {
            let ready = shell.checked_replacement(cx).is_some();
            column()
                .flex_none()
                .child(if ready {
                    "Only the statement changes. Check Params before running."
                } else {
                    "The editor changed. Review the request again for a new comparison."
                })
                .child(
                    row().debug_selector(|| "ask-replace".into()).child(
                        Button::new("ask-replace", "Replace in editor")
                            .disabled(!ready)
                            .on_click(
                                cx.listener(|s, _, window, cx| s.replace_in_editor(window, cx)),
                            ),
                    ),
                )
        }
        Outcome::NeedsApproval => approval(cx),
        Outcome::Rows(rows) => {
            let graph = db
                .graph(DatabaseTab::Ask)
                .is_some_and(|g| !g.nodes().is_empty());
            let label = if panel {
                "Graph in Ask tab"
            } else if thread.graph {
                "Table"
            } else {
                "Graph"
            };
            // Outside the scrolling trace so even a very long question cannot
            // push the only way to switch views out of the viewport.
            row()
                .flex_none()
                .border_t_1()
                .border_color(cx.theme().line)
                .pt(px(6.))
                .debug_selector(|| "ask-answer-toolbar".into())
                .child(rows_shown(rows.rows.len()))
                .when(graph, |r| {
                    r.child(div().debug_selector(|| "ask-switch-view".into()).child(
                        Button::new("ask-graph", label).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(thread) = s.ask.composer_mut(id) {
                                    thread.graph = panel || !thread.graph;
                                    if panel {
                                        s.route.toggle_ask();
                                        s.select_tab(DatabaseTab::Ask, cx);
                                    }
                                    cx.notify();
                                }
                            },
                        )),
                    ))
                })
        }
    }
}
