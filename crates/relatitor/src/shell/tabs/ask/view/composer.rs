use super::super::{ToggleStarterSchema, choice, preview, sharing};
use super::{Composer, OpenDatabase, Shell, Thread, column, disclosure, row};
use crate::shell::{
    provider_settings::{self, ProviderFocus},
    registry::registry,
};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::{Button, ButtonKind};
use gpui::{Context, Focusable, div, prelude::*, px};
use relatitor_core::ask::{Progress, Starter, schema_starters};
use relatitor_core::provider::AskReadiness;
use relatitor_core::shell::{DatabaseId, DatabaseTab};

fn progress(stage: Progress) -> String {
    match stage {
        Progress::Context => "Reading schema and indexes…".into(),
        Progress::Generating(n) => format!("Generating draft {n} of 4…"),
        Progress::Explaining(n) => format!("Checking draft {n} with EXPLAIN…"),
        Progress::Running => "Running read-only…".into(),
        Progress::Finished => "Finishing…".into(),
    }
}

#[derive(Clone, Copy)]
enum SetupAction {
    Retry,
    Settings(ProviderFocus),
}

fn header(
    shell: &Shell,
    id: DatabaseId,
    readiness: AskReadiness<'_>,
    cx: &mut Context<Shell>,
) -> (String, Button, bool) {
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

    (name, setup, can_send)
}

fn failure_attachment(db: &OpenDatabase, thread: &Thread, cx: &Context<Shell>) -> gpui::Div {
    let muted = cx.theme().muted;
    let label = format!("Failed Query · {}", db.database().name);
    let hint = "Edit the masked statement and diagnostic. Review context before sending. \
                    Samples, parameter values, previous rows and history stay local.";
    column()
        .flex_none()
        .debug_selector(|| "ask-failure-attachment".into())
        .child(HEADING.text(label))
        .when(thread.answer.is_none() && thread.review.is_none(), |el| {
            el.child(SMALL.apply(div()).text_color(muted).child(hint))
        })
}

pub(super) fn controls(
    shell: &Shell,
    db: &OpenDatabase,
    composer: Composer<'_>,
    panel: bool,
    cx: &mut Context<Shell>,
) -> gpui::Stateful<gpui::Div> {
    let id = db.id();
    let thread = composer.thread();
    let correction = matches!(composer, Composer::Correction(_));
    let focus = thread.field.focus_handle(cx);
    let provider = shell.provider.name();
    let model = choice(shell);
    let readiness = shell.provider.readiness(id, model.as_ref());
    let (name, setup, can_send) = header(shell, id, readiness, cx);
    let muted = cx.theme().muted;
    let switches = sharing(shell, id);
    let running = thread.running.is_some();
    let (reset, send_label, attachment) = if correction {
        let cancel = div()
            .debug_selector(|| "ask-cancel-correction".into())
            .child(
                Button::new("ask-cancel-correction", "Cancel")
                    .on_click(cx.listener(|s, _, window, cx| s.cancel_correction(window, cx))),
            );
        let attachment = failure_attachment(db, thread, cx);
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
            None => correction,
        }
        || !can_send;
    let mut controls = column()
        .id("ask-controls")
        .track_scroll(&thread.controls_scroll)
        .pr(px(8.))
        .overflow_y_scroll()
        .flex_none()
        .when((panel && thread.table.is_some()) || correction, |el| {
            el.flex_shrink_1().min_h_0()
        })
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
        .when(shell.composed.get(id).is_some() || db.is_composed(), |v| {
            let hint = if shell.composed.get(id).is_some() {
                "An agreed record can have just one source for a field. Select it in the graph to check each field in the inspector."
            } else {
                "Record sources can omit fields. A saved graph keeps conflicts but may lack evidence for who supplied an agreed value."
            };
            v.child(
                SMALL.apply(div().id("ask-field-support"))
                    .role(gpui::Role::Label)
                    .aria_label(hint)
                    .text_color(muted)
                    .child(hint),
            )
        })
        .children(attachment)
        .when_some(
            thread.review.as_ref().zip(model.as_ref()),
            |v, (review, model)| {
                v.child(preview::panel(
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
                                window.focus(&focus, cx);
                            },
                        )),
                    )
                }),
        );
    if !correction {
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
    controls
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
