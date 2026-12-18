//! The full view and narrow panel use the same question, answer and controls.
//! Only the tab can host the database's single graph surface (ADR-0047).
use gpui::{
    AnyElement, Bounds, Context, Focusable, Window, canvas, div, fill, point, prelude::*, px, size,
};
use relatitor_core::ask::{Draft, Outcome, Progress, Starter, Trace, schema_starters};
use relatitor_core::provider::AskReadiness;
use relatitor_core::settings::AiDataSwitches;
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState};

use super::{Shell, Thread, ToggleStarterSchema, choice, sharing};
use crate::icons::{Icon, icon};
use crate::shell::{
    provider_settings::{self, ProviderFocus},
    registry::registry,
};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, MONO, SMALL};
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

fn progress(stage: Progress) -> String {
    match stage {
        Progress::Context => "Reading schema and indexes…".into(),
        Progress::Generating(n) => format!("Generating draft {n} of 4…"),
        Progress::Explaining(n) => format!("Checking draft {n} with EXPLAIN…"),
        Progress::Running => "Running read-only…".into(),
        Progress::Finished => "Finishing…".into(),
    }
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

#[derive(Clone, Copy)]
enum SetupAction {
    Retry,
    Settings(ProviderFocus),
}

fn content(shell: &Shell, panel: bool, cx: &mut Context<Shell>) -> AnyElement {
    let Some(db) = shell.route.workspace().active() else {
        return div().into_any_element();
    };
    let id = db.id();
    let correction = shell.ask.correction(id);
    let Some(thread) = shell.ask.composer(id) else {
        return div().child("Waiting for the database…").into_any_element();
    };
    let model = choice(shell);
    let readiness = shell.provider.readiness(id, model.as_ref());
    let provider = shell.provider.name();
    let (status, setup_label, setup_action, can_send) = match readiness {
        AskReadiness::Checking => ("Checking for a saved key…", "AI settings", None, false),
        AskReadiness::Unavailable => (
            "Keychain unavailable. Unlock it and retry.",
            "Retry",
            Some(SetupAction::Retry),
            false,
        ),
        AskReadiness::MissingKey => (
            "No API key saved.",
            "Add API key",
            Some(SetupAction::Settings(ProviderFocus::Key)),
            false,
        ),
        AskReadiness::MissingModel => (
            "No model selected.",
            "Choose model",
            Some(SetupAction::Settings(ProviderFocus::Model)),
            false,
        ),
        AskReadiness::Ready(model) => (
            model.model.as_str(),
            "AI settings",
            Some(SetupAction::Settings(ProviderFocus::Model)),
            true,
        ),
    };
    let name = format!("{provider} · {status}");
    let setup = Button::new("model-settings", setup_label)
        .disabled(setup_action.is_none())
        .on_click(cx.listener(move |shell, _, window, cx| match setup_action {
            Some(SetupAction::Retry) => shell.retry_provider_key(cx),
            Some(SetupAction::Settings(field)) => {
                shell.open_ask_provider_settings(id, field, window, cx)
            }
            None => (),
        }));
    let muted = cx.theme().muted;
    let switches = sharing(shell, id);
    let running = thread.running.is_some();
    let (reset, send_label, attachment) = if correction.is_some() {
        let cancel = div()
            .debug_selector(|| "ask-cancel-correction".into())
            .child(
                Button::new("ask-cancel-correction", "Cancel")
                    .on_click(cx.listener(|s, _, window, cx| s.cancel_correction(window, cx))),
            );
        let label = format!("Failed Query · {}", db.database().name);
        let hint = "Edit the masked statement and diagnostic. Review context before sending. \
                    Samples, parameter values, previous rows and history stay local.";
        let attachment = column()
            .flex_none()
            .debug_selector(|| "ask-failure-attachment".into())
            .child(HEADING.text(label))
            .when(thread.answer.is_none() && thread.review.is_none(), |el| {
                el.child(SMALL.apply(div()).text_color(muted).child(hint))
            });
        (cancel.into_any_element(), "Suggest fix", Some(attachment))
    } else {
        let new = Button::new("ask-new", "New question")
            .on_click(cx.listener(|s, _, _, cx| s.new_question(cx)));
        let label = if thread.questions.is_empty() {
            "Ask"
        } else {
            "Follow up"
        };
        (new.into_any_element(), label, None)
    };
    let cannot_review = thread.ready_text(cx).is_none() || switches.is_none() || model.is_none();
    let disabled = cannot_review
        || match &thread.review {
            Some(review) => !review.preview().ready(),
            None => correction.is_some(),
        }
        || !can_send;
    let mut controls = column()
        .id("ask-controls")
        .track_scroll(&thread.controls_scroll)
        .pr(px(8.))
        .overflow_y_scroll()
        .flex_none()
        .when(
            (panel && thread.table.is_some()) || correction.is_some(),
            |el| el.flex_shrink_1().min_h_0(),
        )
        .max_h(gpui::relative(if thread.table.is_some() {
            0.60
        } else {
            1.0
        }))
        .child(
            row()
                .when(!panel, |r| r.child(HEADING.text("Ask")))
                .child(
                    SMALL
                        .apply(div().id("ask-provider-status"))
                        .role(gpui::Role::Status)
                        .aria_label(name.clone())
                        .text_color(muted)
                        .child(name),
                )
                .child(setup)
                .child(reset)
                .child(
                    div().debug_selector(|| "ask-review-context".into()).child(
                        Button::new(
                            "ask-review-context",
                            if thread.review.is_some() {
                                "Close preview"
                            } else {
                                "Review context"
                            },
                        )
                        .disabled(cannot_review || running)
                        .on_click(cx.listener(|s, _, _, cx| s.review_ask_context(cx))),
                    ),
                ),
        )
        .children(attachment)
        .when_some(
            thread.review.as_ref().zip(model.as_ref()),
            |v, (review, model)| {
                v.child(super::preview::panel(
                    id,
                    &format!("{} · {provider} · {}", db.database().name, model.model),
                    review,
                    cx,
                ))
            },
        )
        .child(
            div()
                .flex_none()
                .min_w_0()
                .debug_selector(|| "ask-composer".into())
                .key_context("AskComposer")
                .child(thread.field.clone()),
        )
        .child(
            row()
                .flex_none()
                .map(|r| {
                    if running {
                        r.child(
                            Button::new("ask-stop", "Stop")
                                .on_click(cx.listener(|s, _, _, cx| s.stop_ask(cx))),
                        )
                    } else {
                        r.child(
                            Button::new("ask-send", send_label)
                                .kind(ButtonKind::Primary)
                                .disabled(disabled)
                                .on_click(cx.listener(|s, _, _, cx| s.send_question(cx))),
                        )
                        .when_some(
                            registry().shortcut_label("ask.send"),
                            |r, shortcut| {
                                r.child(
                                    SMALL
                                        .apply(div())
                                        .text_color(muted)
                                        .debug_selector(|| "ask-shortcut".into())
                                        .child(shortcut),
                                )
                            },
                        )
                    }
                })
                .when(panel, |r| {
                    r.child(
                        Button::new("ask-expand", "Expand to tab").on_click(cx.listener(
                            move |s, _, window, cx| {
                                s.route.toggle_ask();
                                s.select_tab(DatabaseTab::Ask, cx);
                                if let Some(composer) = s.ask.composer(id) {
                                    window.focus(&composer.field.focus_handle(cx), cx);
                                }
                            },
                        )),
                    )
                }),
        );
    if correction.is_none() {
        controls = controls
            .when_some(switches, |v, s| {
                v.child(SMALL.apply(div()).text_color(muted).child(disclosure(s)))
            })
            .when(
                !panel || shell.route.scope() != relatitor_core::shell::Scope::Settings,
                |v| v.child(provider_settings::sharing(shell, cx)),
            );
        if !panel
            && thread.questions.is_empty()
            && thread.review.is_none()
            && let Some((catalog, patterns)) = shell.overview.cached_schema(db)
        {
            let starters = schema_starters(catalog, patterns);
            if !starters.is_empty() {
                controls = controls
                    .on_action(cx.listener(move |s, _: &ToggleStarterSchema, _, cx| {
                        s.toggle_starter_schema(id, cx);
                    }))
                    .child(starter_questions(id, thread, starters, cx));
            }
        }
        if let Some(question) = thread.questions.last() {
            controls = controls.child(HEADING.text(question.clone()));
        }
    }
    if let Some(job) = &thread.running {
        controls = controls.child(progress(job.turn.progress()));
    }
    if let Some(message) = &thread.notice {
        controls = controls.child(message.clone());
    }
    let mut toolbar = None;
    if let Some(answer) = &thread.answer {
        controls = controls.child(trace_view(correction, id, thread, &answer.trace, cx));
        match &answer.outcome {
            Err(error) => controls = controls.child(error.to_string()),
            Ok(Outcome::Suggestion) => {
                let ready = shell.checked_replacement(cx).is_some();
                toolbar = Some(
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
                                    .on_click(cx.listener(|s, _, window, cx| {
                                        s.replace_in_editor(window, cx)
                                    })),
                            ),
                        ),
                );
            }
            Ok(Outcome::NeedsApproval) => {
                let review = column()
                    .flex_none()
                    .debug_selector(|| "ask-approval".into())
                    .child("This statement would change the database. Enter edit mode to review the targets. Only Commit writes changes.")
                    .child(div().debug_selector(|| "ask-approve".into()).child(
                        Button::new("ask-approve", "Review in edit mode…")
                            .on_click(cx.listener(|s, _, _, cx| s.review_ask_write(cx))),
                    ));
                if correction.is_some() {
                    toolbar = Some(review);
                } else {
                    controls = controls.child(review);
                }
            }
            Ok(Outcome::Rows(rows)) => {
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
                toolbar = Some(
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
                        }),
                );
            }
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

fn starter_questions(
    id: DatabaseId,
    thread: &Thread,
    starters: Vec<Starter>,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let muted = cx.theme().muted;
    let show = thread.show_starter_schema;
    let toggle = if show {
        "Hide relevant schema"
    } else {
        "Show relevant schema"
    };
    let mut section = column()
        .flex_none()
        .mt(px(8.))
        .child(
            row().child(HEADING.text("Starter questions")).child(
                Button::new("ask-starter-schema", toggle)
                    .on_click(cx.listener(move |s, _, _, cx| s.toggle_starter_schema(id, cx))),
            ),
        )
        .child(
            SMALL
                .apply(div())
                .text_color(muted)
                .child("Choose a question from the local schema to add it to your draft."),
        );
    for (i, Starter { question, schema }) in starters.into_iter().enumerate() {
        let button = Button::new(("ask-starter", i), question.clone())
            .disabled(thread.field.read(cx).composing())
            .on_click(cx.listener(move |s, _, window, cx| {
                if s.workspace().active_id() == Some(id)
                    && let Some(t) = s.ask.threads.get(&id)
                {
                    t.insert_starter(&question, window, cx);
                }
            }));
        section = section.child(
            row()
                .flex_none()
                .debug_selector(move || format!("ask-starter-{i}"))
                .child(button)
                .when(show, |r| {
                    r.child(
                        SMALL
                            .apply(div().id(("ask-starter-evidence", i)))
                            .text_color(muted)
                            .role(gpui::Role::Label)
                            .aria_label(schema.clone())
                            .child(schema),
                    )
                }),
        );
    }
    section
}

fn draft_text(draft: &Draft) -> String {
    format!("{}{}", draft.statement, parameter_text(draft))
}

fn parameter_text(draft: &Draft) -> String {
    let mut text = String::new();
    for (name, value) in &draft.params {
        let param = relatitor_core::query::param_row(name, value);
        text.push_str(&format!(
            "\n${name} · {} = {}",
            param.kind.title(),
            param.text
        ));
    }
    text
}

/// The accepted draft already appears beside its actions. Expanding that
/// step only adds the planner's notes to the final query.
pub(super) fn diagnostic(trace: &Trace, index: usize) -> String {
    let attempt = &trace.attempts[index];
    let mut text = match &attempt.draft {
        Ok(_) if index + 1 == trace.attempts.len() && trace.final_draft().is_some() => {
            String::new()
        }
        Ok(draft) => format!("Draft {}\n{}\n", index + 1, draft_text(draft)),
        Err(error) => {
            let mut text = format!("Draft {} skipped. {}", index + 1, error.summary);
            if trace.final_draft().is_some() {
                text.push_str(&format!(
                    " Ask corrected this automatically in Draft {}.",
                    trace.attempts.len()
                ));
            } else if index + 1 < trace.attempts.len() {
                text.push_str(" Ask tried again.");
            }
            if let Some(statement) = &error.statement {
                text.push('\n');
                text.push_str(statement);
            }
            return text;
        }
    };
    match &attempt.explain {
        Some(Ok(plan)) => {
            text.push_str(&format!("EXPLAIN · {:?}", plan.query_kind));
            for note in &plan.notifications {
                text.push_str(&format!("\n{} · {}", note.title, note.description));
                if let Some(remedy) = &note.remedy {
                    text.push_str(&format!("\n{remedy}"));
                }
            }
        }
        Some(Err(error)) => text.push_str(&format!("EXPLAIN · {error}")),
        None => text.push_str("Not planned."),
    }
    text
}

fn step(id: DatabaseId, ix: usize, name: String, cx: &mut Context<Shell>) -> Button {
    Button::new(("ask-step", ix), name).on_click(cx.listener(move |s, _, _, cx| {
        if let Some(thread) = s.ask.composer_mut(id) {
            thread.expanded = (thread.expanded != Some(ix)).then_some(ix);
            thread.show_diagnostics = false;
            cx.notify();
        }
    }))
}

fn trace_view(
    correction: Option<&super::correction::Correction>,
    id: DatabaseId,
    thread: &Thread,
    trace: &Trace,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let usage = trace.usage();
    let mut steps = row().child(step(
        id,
        0,
        format!("Context · {} ms", trace.context_time.as_millis()),
        cx,
    ));
    let mut detail = None;
    let mut diagnostics = None;
    if thread.expanded == Some(0) {
        detail = Some(trace.context.as_ref().map_or_else(
            || "No context loaded.".into(),
            |c| {
                format!(
                    "{:?} · {} samples · {} rows{}\n{}",
                    c.source(),
                    c.samples(),
                    c.rows(),
                    if c.truncated() { " · truncated" } else { "" },
                    c.as_str()
                )
            },
        ));
    }
    let last = trace.attempts.len();
    let final_draft = trace.final_draft();
    for (i, attempt) in trace.attempts.iter().enumerate() {
        let ix = i + 1;
        let status = match &attempt.explain {
            Some(Ok(plan)) if plan.notifications.iter().any(|n| n.is_warning()) => "Warning",
            Some(Ok(_)) => "Checked",
            Some(Err(_)) => "Error",
            None if attempt.draft.is_err() => "Skipped",
            None => "Unplanned",
        };
        steps = steps.child(step(id, ix, format!("Draft {ix} · {status}"), cx));
        if thread.expanded == Some(ix) && (ix != last || final_draft.is_none()) {
            detail = Some(diagnostic(trace, i));
            if let Err(error) = &attempt.draft {
                diagnostics = Some((&attempt.reply, &error.instruction));
            }
        }
    }
    let mut view = column()
        .child(steps)
        .when_some(detail, |v, d| v.child(MONO.apply(div()).child(d)))
        .when_some(diagnostics, |v, (reply, instruction)| {
            let label = if thread.show_diagnostics {
                "Hide diagnostics"
            } else {
                "Show diagnostics"
            };
            v.child(
                row().child(
                    div()
                        .debug_selector(|| "ask-toggle-diagnostics".into())
                        .child(Button::new("ask-diagnostics", label).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(thread) = s.ask.composer_mut(id) {
                                    thread.show_diagnostics = !thread.show_diagnostics;
                                    cx.notify();
                                }
                            },
                        ))),
                ),
            )
            .when(thread.show_diagnostics, |v| {
                v.child(
                    column()
                        .debug_selector(|| "ask-raw-response".into())
                        .child("Original model response")
                        .child(MONO.apply(div()).child(reply.clone()))
                        .child("Repair instruction for the model")
                        .child(MONO.apply(div()).child(instruction.clone())),
                )
            })
        })
        .child(
            SMALL
                .apply(div())
                .text_color(cx.theme().muted)
                .child(format!(
                    "{} ms · {} input tokens · {} output tokens",
                    trace.total_time.as_millis(),
                    usage.input_tokens,
                    usage.output_tokens
                )),
        );
    if let Some(draft) = final_draft {
        if let Some(c) = correction {
            view = view.child(HEADING.text("Checked with EXPLAIN · not run"));
            if let Some((_, diff)) = &c.diff {
                view = view.child(
                    MONO.apply(div())
                        .debug_selector(|| "ask-correction-diff".into())
                        .whitespace_normal()
                        .child(if diff.is_empty() {
                            "No statement changes.".to_owned()
                        } else {
                            diff.clone()
                        }),
                );
            }
            if !draft.params.is_empty() {
                view = view.child("Checked with these example parameters").child(
                    MONO.apply(div())
                        .child(parameter_text(draft).trim().to_owned()),
                );
            }
            if thread.expanded == Some(last) {
                view = view.child(MONO.apply(div()).child(diagnostic(trace, last - 1)));
            }
            return view;
        }
        view =
            view.child(format!("Final query · Draft {last}"))
                .child(MONO.apply(div()).child(draft_text(draft)))
                .when(thread.expanded == Some(last), |v| {
                    v.child(MONO.apply(div()).child(diagnostic(trace, last - 1)))
                })
                .child(
                    row().child(Button::new("ask-open-query", "Open in Query").on_click(
                        cx.listener(move |s, _, _, cx| {
                            s.open_ask_in_query(id, cx);
                        }),
                    )),
                );
    }
    view
}
