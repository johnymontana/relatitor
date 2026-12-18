//! Inspect the next request without a model client. The read and its timer
//! belong to this one disclosure. Closing it drops both, even during a read.
use gpui::{Context, Task, div, prelude::*, px};
use relatitor_core::ask::{ContextSource, Conversation, CorrectionPreview, Preview, Question};
use relatitor_core::session::{RunOptions, Session};
use relatitor_core::settings::{AiDataSwitches, ModelChoice};
use relatitor_core::shell::{DatabaseId, DatabaseTab};
use std::time::Duration;

use super::{
    AskTabs, Shell, Thread, choice, prepare, sharing,
    view::{column, row},
    visible,
};
use crate::icons::Icon;
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::virtual_list::{VirtualList, VirtualListState};

/// A correction is sendable only by consuming a local review. A normal
/// question can also prepare its preview directly on Send.
pub(super) enum SendIntent {
    Question(Preview),
    Correction(CorrectionPreview),
}

impl Thread {
    fn question_preview(
        &self,
        session: &Session,
        model: &ModelChoice,
        question: Question,
    ) -> Preview {
        // Never forward a conversation to a different model or provider.
        if self.choice.as_ref() == Some(model) {
            self.conversation.preview(session, question)
        } else {
            Conversation::default().preview(session, question)
        }
    }
}

impl AskTabs {
    pub(super) fn take_send_intent(
        &mut self,
        id: DatabaseId,
        session: &Session,
        model: &ModelChoice,
        switches: AiDataSwitches,
        options: RunOptions,
        cx: &mut Context<Shell>,
    ) -> Option<SendIntent> {
        let composer = self.composer_mut(id)?;
        if composer.running.is_some() {
            return None;
        }
        let text = composer.ready_text(cx)?;
        if let Some(review) = &composer.review {
            if review.matches(session, model, text, switches, options) && review.preview().ready() {
                return composer.review.take().map(|r| r.intent);
            }
            cx.notify();
            return None;
        }
        // The global Ask action has the same review requirement as the button.
        if self.correction(id).is_some() {
            return None;
        }
        let question = Question {
            text: text.to_owned(),
            model: model.model.clone(),
            switches,
            options,
        };
        Some(SendIntent::Question(
            self.threads
                .get(&id)?
                .question_preview(session, model, question),
        ))
    }
}

pub(super) struct Review {
    intent: SendIntent,
    model: ModelChoice,
    expanded: Option<(&'static str, VirtualListState)>,
    _timer: Task<()>,
}

impl Review {
    pub fn preview(&self) -> &Preview {
        match &self.intent {
            SendIntent::Question(preview) => preview,
            SendIntent::Correction(preview) => preview.preview(),
        }
    }

    fn matches(
        &self,
        session: &Session,
        model: &ModelChoice,
        text: &str,
        switches: AiDataSwitches,
        options: RunOptions,
    ) -> bool {
        let q = self.preview().question();
        self.preview().belongs_to(session)
            && &self.model == model
            && q.text == text
            && (matches!(self.intent, SendIntent::Correction(_)) || q.switches == switches)
            && q.options.timeout == options.timeout
            && q.options.row_limit == options.row_limit
    }
}

impl Shell {
    pub(in crate::shell) fn review_ask_context(&mut self, cx: &mut Context<Self>) {
        if !visible(self) {
            self.select_tab(DatabaseTab::Ask, cx);
            prepare(self, cx);
        }
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        if let Some(thread) = self.ask.composer_mut(id)
            && thread.review.take().is_none()
        {
            refresh(self, id, cx);
        }
        cx.notify();
    }
}

/// Called before drawing an open review and when opening one. A switch
/// change replaces the local read, with all of its sections collapsed again.
pub(super) fn refresh(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let model = choice(shell);
    let switches = sharing(shell, id);
    let options = shell.ask_guardrails(id).run_options();
    let session = shell.route.workspace().get(id).and_then(|db| db.session());
    let correction = shell.ask.correction(id).is_some();
    let Some(thread) = shell.ask.composer_mut(id) else {
        return;
    };
    let (Some(model), Some(switches), Some(session), Some(text)) =
        (model, switches, session, thread.ready_text(cx))
    else {
        thread.review = None;
        return;
    };
    if thread.running.is_some() {
        return;
    }
    if let Some(review) = &thread.review {
        if review.matches(session, &model, text, switches, options) {
            return;
        }
        if !review.preview().belongs_to(session)
            || review.model != model
            || review.preview().question().text != text
        {
            thread.review = None;
            return;
        }
    }
    let question = Question {
        text: text.to_owned(),
        model: model.model.clone(),
        switches,
        options,
    };
    let intent = if correction {
        SendIntent::Correction(CorrectionPreview::new(session, question))
    } else {
        SendIntent::Question(thread.question_preview(session, &model, question))
    };
    let timer = cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
            let done = this.update(cx, |s, cx| {
                let Some(review) = s.ask.composer_mut(id).and_then(|t| t.review.as_mut()) else {
                    return true;
                };
                let done = match &mut review.intent {
                    SendIntent::Question(preview) => preview.poll(),
                    SendIntent::Correction(preview) => preview.poll(),
                };
                if done {
                    cx.notify();
                }
                done
            });
            if done.unwrap_or(true) {
                break;
            }
        }
    });
    thread.review = Some(Review {
        intent,
        model,
        expanded: None,
        _timer: timer,
    });
}

pub(super) fn panel(
    id: DatabaseId,
    target: &str,
    review: &Review,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let mut panel = column()
        .debug_selector(|| "ask-preview".into())
        .flex_none()
        .p(px(8.))
        .border_1()
        .rounded(px(6.))
        .border_color(cx.theme().line)
        .bg(cx.theme().deep)
        .child(format!("Local preview · {target}"));
    let request = match review.preview().request() {
        None => return panel.child("Reading context…"),
        Some(Err(error)) => return panel.child(error.to_string()),
        Some(Ok(request)) => request,
    };
    let context = request.context;
    let summary = if context.truncated() {
        format!(
            "Database context truncated · {} bytes included",
            context.as_str().len()
        )
    } else {
        format!("Database context · {} bytes", context.as_str().len())
    };
    panel = panel.child(
        SMALL
            .apply(div())
            .text_color(cx.theme().muted)
            .child(summary),
    );
    let mut controls = Vec::new();
    let mut detail = None;
    let mut section = |key: &'static str, name: &str, count: usize, text: &dyn Fn() -> String| {
        let expanded = review
            .expanded
            .as_ref()
            .is_some_and(|(open, _)| *open == key);
        let label = format!("{name} · {count}");
        controls.push(
            div()
                .debug_selector(move || format!("ask-preview-{key}"))
                .child(
                    Button::new(key, label)
                        .icon(if expanded {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        })
                        .disabled(count == 0)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(review) =
                                s.ask.composer_mut(id).and_then(|t| t.review.as_mut())
                            {
                                review.expanded =
                                    (!expanded).then(|| (key, VirtualListState::measured(1)));
                                cx.notify();
                            }
                        })),
                ),
        );
        if expanded {
            detail = Some(text());
        }
    };
    let parts = context.sections();
    let graph = match context.source() {
        ContextSource::Ontology => "Stored ontology",
        ContextSource::Schema => "Inferred schema",
    };
    section("question", "Question", 1, &|| request.question.into());
    section("thread", "Thread", request.exchanges, &|| {
        request.thread.clone()
    });
    section("schema", graph, parts.graph.len(), &|| {
        parts.graph.join("\n")
    });
    section("indexes", "Indexes", parts.indexes.len(), &|| {
        parts.indexes.join("\n")
    });
    let switches = review.preview().question().switches;
    if switches.sample_values {
        section("samples", "Samples", parts.samples.len(), &|| {
            parts.samples.join("\n")
        });
    }
    if switches.result_rows {
        section("rows", "Result rows", parts.rows.len(), &|| {
            parts.rows.join("\n")
        });
    }
    section("instructions", "Instructions", 1, &|| {
        request.prompt().system
    });
    panel
        .child(row().children(controls))
        .when_some(
            detail.zip(review.expanded.as_ref()),
            |el, (text, (_, state))| {
                // Give long JSON and ontology text its own keyboard-scrollable
                // viewport so it cannot push the composer out of reach.
                el.child(
                    div()
                        .debug_selector(|| "ask-preview-text".into())
                        .h(px(104.))
                        .min_w_0()
                        .child(VirtualList::new(
                            "ask-preview-detail",
                            state,
                            move |_, _, _| {
                                MONO.apply(div())
                                    .debug_selector(|| "ask-preview-content".into())
                                    .w_full()
                                    .whitespace_normal()
                                    .child(text.clone())
                                    .into_any_element()
                            },
                        )),
                )
            },
        )
        .child(SMALL.apply(div()).text_color(cx.theme().muted).child(
            if matches!(review.intent, SendIntent::Correction(_)) {
                "One request. The suggestion is checked locally and never run."
            } else {
                "A repair also sends the rejected draft and its diagnostic."
            },
        ))
}
