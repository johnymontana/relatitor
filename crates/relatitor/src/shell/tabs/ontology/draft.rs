//! Two ways into an unsaved draft. The model route names what will be sent
//! before any read of samples, keychain operation or provider call (#65).

use std::sync::Arc;

use gpui::{AnyElement, Context, Window, actions, div, prelude::*, px};
use relatitor_core::{
    model::ProviderClient,
    ontology::{Problem, draft::Request},
    session::{CancelToken, RunOptions},
    settings::ModelChoice,
    shell::{DatabaseId, PreferencesState},
};

use super::super::{placeholder, tab_icon};
use super::{Shell, Slot, Studio, TAB};
use crate::{
    icons::Icon,
    services::AppSecrets,
    shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::{Button, ButtonKind},
        empty_state::EmptyState,
        progress::InlineProgress,
    },
};

actions!(ontology, [FromSchema, FromData]);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<FromSchema>(
        "ontology.from_schema",
        "Start an ontology from the schema",
        ActionScope::Database,
        MapsTo::Relate("db.schema.*"),
    ))?;
    registry.register(ActionEntry::new::<FromData>(
        "ontology.from_data",
        "Draft an ontology from data",
        ActionScope::Database,
        MapsTo::Relate("db.schema.*"),
    ))?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Source {
    Schema,
    Data,
}

pub(super) struct Drafting {
    cancel: CancelToken,
    sharing: Option<(ModelChoice, bool)>,
}

impl Drop for Drafting {
    fn drop(&mut self) {
        // Also runs on closing the database or the window.
        self.cancel.cancel();
    }
}

impl Shell {
    pub(in crate::shell) fn on_ontology_schema(
        &mut self,
        _: &FromSchema,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ontology_draft(Source::Schema, cx);
    }

    pub(in crate::shell) fn on_ontology_data(
        &mut self,
        _: &FromData,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ontology_draft(Source::Data, cx);
    }

    fn open_ontology_draft(&mut self, source: Source, cx: &mut Context<Self>) {
        self.select_tab(TAB, cx);
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        super::prepare(self, cx);
        if let Some(Slot::Loading(next)) = self.ontology.0.get_mut(&id) {
            *next = Some(super::AfterRead::Draft(source));
        } else {
            self.begin_ontology_draft(id, source, cx);
        }
    }

    pub(super) fn begin_ontology_draft(
        &mut self,
        id: DatabaseId,
        source: Source,
        cx: &mut Context<Self>,
    ) {
        // Neither a stored document nor a draft can be replaced via the palette.
        if !matches!(self.ontology.0.get(&id), Some(Slot::Empty)) {
            return;
        }
        match source {
            Source::Schema => {
                let Some(session) = self.workspace().get(id).and_then(|db| db.session()) else {
                    return;
                };
                let request = Request::from_schema(session, RunOptions::background());
                self.run_ontology_draft(id, request, None, cx);
            }
            Source::Data => {
                self.ontology.0.insert(id, Slot::Sharing);
                cx.notify();
            }
        }
    }

    fn ontology_sharing(&self, id: DatabaseId) -> Option<(ModelChoice, bool)> {
        let model = self.persist.store.as_ref()?.load_app().model?;
        let samples = matches!(self.workspace().get(id)?.preferences(), PreferencesState::Loaded(prefs) if prefs.ai_data.sample_values);
        Some((model, samples))
    }

    fn send_ontology_context(
        &mut self,
        id: DatabaseId,
        shown: &(ModelChoice, bool),
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.ontology.0.get(&id), Some(Slot::Sharing))
            || self.ontology_sharing(id).as_ref() != Some(shown)
        {
            cx.notify();
            return;
        }
        let Some(session) = self.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let Some(secrets) = cx.try_global::<AppSecrets>() else {
            self.show_model_settings(cx);
            return;
        };
        let client = ProviderClient::new(shown.0.provider, secrets.secrets.clone());
        let request = Request::from_data(
            session,
            RunOptions::background(),
            shown.1,
            Arc::new(client),
            shown.0.model.clone(),
        );
        self.run_ontology_draft(id, request, Some(shown.clone()), cx);
    }

    /// A user may change the model or turn off samples from another tab.
    /// Stop in-flight requests whose sharing notice no longer applies.
    pub(super) fn check_ontology_sharing(&mut self, cx: &mut Context<Self>) {
        let stop = self
            .ontology
            .0
            .iter()
            .filter_map(|(&id, slot)| {
                let Slot::Drafting(job) = slot else {
                    return None;
                };
                let shown = job.sharing.as_ref()?;
                (self.ontology_sharing(id).as_ref() != Some(shown)).then_some(id)
            })
            .collect::<Vec<_>>();
        for id in stop {
            self.cancel_ontology_draft(id, cx);
        }
    }

    pub(super) fn run_ontology_draft(
        &mut self,
        id: DatabaseId,
        request: Request,
        sharing: Option<(ModelChoice, bool)>,
        cx: &mut Context<Self>,
    ) {
        let cancel = request.cancel_token();
        self.ontology.0.insert(
            id,
            Slot::Drafting(Drafting {
                cancel: cancel.clone(),
                sharing,
            }),
        );
        cx.notify();
        let pending = cx.background_spawn(async move { request.wait() });
        cx.spawn(async move |this, cx| {
            let result = pending.await;
            let _ = this.update(cx, |shell, cx| {
                // Cancelling then starting another request invalidates the old token.
                if cancel.is_cancelled()
                    || !matches!(shell.ontology.0.get(&id), Some(Slot::Drafting(_)))
                {
                    return;
                }
                let slot = match result {
                    Ok(draft) => Slot::Ready(Box::new(Studio::new(id, None, draft, cx))),
                    Err(problems) => Slot::DraftProblems(problems),
                };
                shell.ontology.0.insert(id, slot);
                shell.refresh_ontology_graph(id, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cancel_ontology_draft(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if matches!(
            self.ontology.0.get(&id),
            Some(Slot::Drafting(_) | Slot::Sharing | Slot::DraftProblems(_))
        ) {
            self.ontology.0.insert(id, Slot::Empty);
            cx.notify();
        }
    }
}

pub(super) fn empty(id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let schema = Button::new("schema-ontology", "Start from the schema")
        .kind(ButtonKind::Primary)
        .on_click(
            cx.listener(move |shell, _, _, cx| shell.begin_ontology_draft(id, Source::Schema, cx)),
        );
    let data = Button::new("draft-ontology", "Draft from data").on_click(
        cx.listener(move |shell, _, _, cx| shell.begin_ontology_draft(id, Source::Data, cx)),
    );
    let actions = div()
        .debug_selector(|| "ontology-empty".into())
        .flex()
        .flex_wrap()
        .gap_2()
        .child(schema)
        .child(data)
        .child(super::history::button(id, cx));
    let message = "Start with the schema on this device or ask a model for descriptions and naming suggestions. You can edit the draft before saving.";
    placeholder(
        EmptyState::new(tab_icon(TAB), "No ontology yet")
            .message(message)
            .action(actions),
    )
}

fn cancel(id: DatabaseId, label: &'static str, cx: &mut Context<Shell>) -> Button {
    Button::new("cancel-drafting", label)
        .on_click(cx.listener(move |s, _, _, cx| s.cancel_ontology_draft(id, cx)))
}

pub(super) fn sharing(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let (message, action) = if let Some(shown) = shell.ontology_sharing(id) {
        let scope = if shown.1 {
            "the schema and sample values"
        } else {
            "only the schema"
        };
        let message = format!(
            "Send {scope} to {} ({}) for descriptions and naming suggestions? Result rows stay on this device.",
            shown.0.provider.as_str(),
            shown.0.model
        );
        let action = Button::new("send-draft", "Send and draft")
            .kind(ButtonKind::Primary)
            .on_click(cx.listener(move |s, _, _, cx| s.send_ontology_context(id, &shown, cx)));
        (message, action)
    } else {
        (
            "Choose a provider and model in Settings to draft from data.".into(),
            Button::new("model-for-draft", "Model settings")
                .on_click(cx.listener(|s, _, _, cx| s.show_model_settings(cx))),
        )
    };
    placeholder(
        EmptyState::new(Icon::Ask, "Draft from data")
            .message(message)
            .action(
                div()
                    .debug_selector(|| "ontology-sharing".into())
                    .flex()
                    .gap_2()
                    .child(action)
                    .child(cancel(id, "Cancel", cx)),
            ),
    )
}

pub(super) fn pending(id: DatabaseId, job: &Drafting, cx: &mut Context<Shell>) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .child(InlineProgress::new(
            "ontology-drafting",
            "Drafting the ontology…",
        ))
        .child(cancel(id, "Cancel", cx).disabled(job.cancel.is_cancelled()))
        .into_any_element()
}

pub(super) fn problems(id: DatabaseId, issues: &[Problem], cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .child("Could not prepare the draft")
        .child(
            SMALL
                .apply(div())
                .id("draft-errors")
                .max_h(px(240.))
                .overflow_y_scroll()
                .max_w(px(500.))
                .text_color(theme.danger)
                .children(issues.iter().map(|p| {
                    div().py_1().child(match p.position {
                        Some(pos) => {
                            format!("Line {}, column {} · {}", pos.line, pos.column, p.message)
                        }
                        None => p.message.clone(),
                    })
                })),
        )
        .child(cancel(id, "Back", cx))
        .into_any_element()
}
