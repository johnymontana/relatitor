//! Local model discovery is separate from the user's explicit Search action.
//! Never send database samples, ontology, prior searches or results.
use super::{DatabaseId, Job, Neighbours, RunOptions, Shell, Vectors};
use crate::{
    services::AppSecrets,
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::Button,
        progress::InlineProgress,
        text_input::{InputEvent, TextInput},
    },
};
use gpui::{Context, Div, Entity, Focusable, Window, div, prelude::*, px};
use relatitor_core::{
    explore::meaning::{self, MODELS, Source, Target},
    model::{ModelClient, ProviderClient},
    session::CancelToken,
    settings::ModelProvider,
    shell::PreferencesState,
};
use std::sync::Arc;

pub(super) struct Panel {
    pub(super) field: Entity<TextInput>,
    pub(super) target: Option<Target>,
    pub(super) job: Option<Job>,
    pub(super) notice: Option<String>,
    choosing: bool,
}

impl Panel {
    pub(super) fn stop_embedding(&mut self) {
        if self.target.is_some() && self.job.take().is_some() {
            self.notice = Some("Stopped the search.".into());
        }
    }

    fn changeable(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|target| matches!(&target.model, None | Some((_, Source::Remembered))))
    }
}

impl Shell {
    pub(super) fn toggle_meaning(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_vectors() else {
            return;
        };
        let Some(v) = self.vector_view(id) else {
            return;
        };
        if v.meaning.is_some() {
            if let Some(v) = self.vector_view_mut(id) {
                v.meaning = None;
                if v.neighbours.is_meaning_search() {
                    v.neighbours = Neighbours::default();
                }
            }
            if let Some(tab) = self.explore.get(id) {
                window.focus(&tab.focus, cx);
            }
            cx.notify();
            return;
        }
        let field = cx.new(|cx| TextInput::new(cx).placeholder("Describe what you want to find…"));
        cx.subscribe(&field, move |s, _, event: &InputEvent, cx| {
            if s.active_vectors() == Some(id) && matches!(event, InputEvent::Submitted) {
                s.submit_meaning(cx);
            }
            cx.notify();
        })
        .detach();
        let mut panel = Panel {
            field,
            target: None,
            job: None,
            notice: None,
            choosing: false,
        };
        let Some(db) = self.workspace().get(id) else {
            return;
        };
        let Some(session) = db.session() else {
            return;
        };
        if let Some(choice) = v.index(self, id) {
            let PreferencesState::Loaded(prefs) = db.preferences() else {
                return;
            };
            let pending = meaning::resolve(
                session,
                choice,
                prefs.embedding_model.clone(),
                RunOptions::background(),
            );
            panel.job = Some(Job::start(pending, cx, move |s, result, _| {
                let Some(panel) = s.meaning_mut(id) else {
                    return;
                };
                panel.job = None;
                match result {
                    Ok(target) => {
                        panel.choosing = target.model.is_none();
                        panel.target = Some(target);
                    }
                    Err(error) => panel.notice = Some(error.to_string()),
                }
            }));
        } else {
            panel.notice = Some("Search by meaning needs a vector index on this property.".into());
        }
        if let Some(v) = self.vector_view_mut(id) {
            v.meaning = Some(panel);
        }
        cx.notify();
    }

    fn meaning_mut(&mut self, id: DatabaseId) -> Option<&mut Panel> {
        self.vector_view_mut(id)?.meaning.as_mut()
    }

    fn choose_embedding_model(
        &mut self,
        id: DatabaseId,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self
            .meaning_mut(id)
            .filter(|panel| panel.changeable() && panel.job.is_none())
        else {
            return;
        };
        if let Some(target) = panel.target.as_mut() {
            target.model = Some((name.into(), Source::Remembered));
        }
        panel.choosing = false;
        panel.notice = None;
        window.focus(&panel.field.focus_handle(cx), cx);
        self.change_preferences(
            id,
            |prefs| prefs.embedding_model = Some(name.to_owned()),
            cx,
        );
        cx.notify();
    }

    pub(super) fn submit_meaning(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active_vectors() else {
            return;
        };
        let Some(secrets) = cx.try_global::<AppSecrets>() else {
            if let Some(panel) = self.meaning_mut(id) {
                panel.notice = Some("Add an OpenAI API key in Settings.".into());
                cx.notify();
            }
            return;
        };
        let client = Arc::new(ProviderClient::new(
            ModelProvider::OpenAi,
            secrets.secrets.clone(),
        ));
        self.embed_search_text(id, client, cx);
    }

    pub(super) fn embed_search_text(
        &mut self,
        id: DatabaseId,
        client: Arc<dyn ModelClient>,
        cx: &mut Context<Self>,
    ) {
        if self.active_vectors() != Some(id) {
            return;
        }
        let Some(v) = self.vector_view(id) else {
            return;
        };
        let Some(panel) = v.meaning.as_ref() else {
            return;
        };
        let Some(target) = panel.target.clone() else {
            return;
        };
        if panel.job.is_some()
            || panel.choosing
            || v.neighbours.job.is_some()
            || !target
                .model
                .as_ref()
                .is_some_and(|(model, _)| meaning::supported(model).is_some())
        {
            return;
        }
        let text = panel.field.read(cx).text().to_owned();
        if text.trim().is_empty() {
            return;
        }
        self.select_vectors(id, Vec::new(), false, cx);
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let work = cx.background_spawn(async move { target.embed(client.as_ref(), &text, &token) });
        let token = cancel.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |s, cx| {
                if token.is_cancelled() {
                    return;
                }
                let Some(panel) = s.meaning_mut(id) else {
                    return;
                };
                panel.job = None;
                match result {
                    Ok(request) => s.search_vectors(id, request, cx),
                    Err(message) => panel.notice = Some(message),
                }
                cx.notify();
            })
            .ok();
        });
        if let Some(panel) = self.meaning_mut(id) {
            panel.notice = None;
            panel.job = Some(Job {
                token: cancel,
                _task: task,
            });
        }
        cx.notify();
    }
}

pub(super) fn toggle(open: bool, cx: &mut Context<Shell>) -> Div {
    div().debug_selector(|| "vectors-meaning".into()).child(
        Button::new(
            "vectors-meaning",
            if open {
                "Close search"
            } else {
                "Search by meaning"
            },
        )
        .on_click(cx.listener(|s, _, window, cx| s.toggle_meaning(window, cx))),
    )
}

fn row() -> Div {
    div().flex().items_center().flex_wrap().gap_2()
}

pub(super) fn render(id: DatabaseId, v: &Vectors, panel: &Panel, cx: &mut Context<Shell>) -> Div {
    let theme = cx.theme().clone();
    let mut body = SMALL
        .apply(div())
        .flex()
        .flex_col()
        .px_3()
        .py_2()
        .gap_2()
        .bg(theme.raised)
        .border_b_1()
        .border_color(theme.line)
        .child(div().debug_selector(|| "meaning-sharing".into()).child(
            "Search sends your typed text to OpenAI. The graph and results stay on this device.",
        ));
    if let Some(message) = &panel.notice {
        body = body.child(
            div()
                .debug_selector(|| "meaning-notice".into())
                .text_color(theme.warn)
                .child(message.clone()),
        );
    }
    let Some(target) = &panel.target else {
        if panel.job.is_some() {
            body = body.child(InlineProgress::new(
                "meaning-resolving",
                "Checking the index and embedding model…",
            ));
        }
        return body;
    };
    if panel.job.is_some() {
        return body.child(
            row()
                .child(InlineProgress::new(
                    "meaning-embedding",
                    "Embedding text with OpenAI…",
                ))
                .child(Button::new("meaning-stop", "Stop").on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(panel) = s.meaning_mut(id) {
                            panel.stop_embedding();
                            cx.notify();
                        }
                    },
                ))),
        );
    }
    if panel.choosing {
        let mut options = row()
            .child("Which model created these vectors? This choice is saved for this database.");
        for (i, model) in MODELS.into_iter().enumerate() {
            options = options.child(
                div()
                    .debug_selector(move || format!("meaning-model-{i}"))
                    .child(
                        Button::new(("meaning-model", i), model).on_click(cx.listener(
                            move |s, _, window, cx| s.choose_embedding_model(id, model, window, cx),
                        )),
                    ),
            );
        }
        return body.child(options).child(
            div()
                .text_color(theme.muted)
                .child("For another model, select a node to use Find similar."),
        );
    }
    let Some((name, source)) = &target.model else {
        return body;
    };
    let origin = match source {
        Source::Ontology => "Ontology",
        Source::Property => "Node property",
        Source::Remembered => "Saved for this database",
    };
    let mut model = row().child(format!(
        "{name} · {origin} · {} dimensions",
        target.dimension
    ));
    if panel.changeable() {
        model = model.child(
            Button::new("meaning-change", "Change model").on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(panel) = s.meaning_mut(id) {
                        panel.choosing = true;
                        panel.notice = None;
                        cx.notify();
                    }
                },
            )),
        );
    }
    body = body.child(model);
    if meaning::supported(name).is_none() {
        return body.child(div().text_color(theme.warn).child(meaning::UNSUPPORTED));
    }
    let disabled = panel.field.read(cx).text().trim().is_empty() || v.neighbours.job.is_some();
    body.child(
        row()
            .child(
                div()
                    .debug_selector(|| "meaning-text".into())
                    .flex_1()
                    .min_w(px(180.))
                    .child(panel.field.clone()),
            )
            .child(
                div().debug_selector(|| "meaning-search".into()).child(
                    Button::new("meaning-search", "Search")
                        .disabled(disabled)
                        .on_click(cx.listener(|s, _, _, cx| s.submit_meaning(cx))),
                ),
            ),
    )
}
