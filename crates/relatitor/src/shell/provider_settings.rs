//! Provider setup (#57). Keychain calls and the explicit Test request run off
//! the GPUI thread. A stored credential never comes back to the UI.
use gpui::{AppContext as _, Context, Entity, Focusable, actions, div, prelude::*, px};
use relatitor_core::provider::{
    AskReadiness, ask_readiness, list_models, selected_model, valid_model_id,
};
use relatitor_core::settings::{
    ModelChoice, ModelProvider, SecretKey, SecretValue, Secrets, SettingsStore,
};
use relatitor_core::shell::{DatabaseId, OpenState, PreferencesState, Route, Scope};

use super::Shell;
use super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::services::AppSecrets;
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::switch::Switch;
use crate::ui::text_input::TextInput;

actions!(app, [ShowModelSettings]);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<ShowModelSettings>(
        "app.model_settings",
        "Set up a model provider and API key",
        ActionScope::Always,
        MapsTo::AppOnly,
    ))
}

const PROVIDERS: [(ModelProvider, &str); 2] = [
    (ModelProvider::OpenAi, "OpenAI"),
    (ModelProvider::Anthropic, "Anthropic"),
];

pub(super) struct ProviderSettings {
    provider: ModelProvider,
    key: Entity<TextInput>,
    model: Entity<TextInput>,
    saved: Option<bool>,
    checked_for: Option<DatabaseId>,
    ask_return: Option<(DatabaseId, Scope)>,
    busy: bool,
    status: String,
    models: Vec<String>,
    picking: bool,
}

impl ProviderSettings {
    pub(super) fn readiness(&self, id: DatabaseId, model: Option<&ModelChoice>) -> AskReadiness {
        ask_readiness(model, self.saved, self.busy || self.checked_for != Some(id))
    }

    pub(super) fn choice(&self, store: Option<&SettingsStore>) -> Option<ModelChoice> {
        selected_model(self.provider, store?.load_app().model)
    }

    pub(super) fn name(&self) -> &'static str {
        PROVIDERS[usize::from(self.provider == ModelProvider::Anthropic)].1
    }

    pub fn new(store: Option<&SettingsStore>, cx: &mut Context<Shell>) -> Self {
        let choice = store.and_then(|store| store.load_app().model);
        let provider = choice.as_ref().map_or(PROVIDERS[0].0, |c| c.provider);
        let name = selected_model(provider, choice).map_or_else(String::new, |c| c.model);
        let key = cx.new(|cx| {
            TextInput::new(cx)
                .api_key()
                .mono(true)
                .placeholder("Enter API key")
        });
        let model = cx.new(|cx| {
            TextInput::new(cx)
                .mono(true)
                .placeholder("Enter a model ID")
                .text_value(&name)
        });
        for field in [&key, &model] {
            cx.observe(field, |_, _, cx| cx.notify()).detach();
        }
        Self {
            provider,
            key,
            model,
            saved: None,
            checked_for: None,
            ask_return: None,
            busy: false,
            status: String::new(),
            models: Vec::new(),
            picking: false,
        }
    }
}

enum Operation {
    Check,
    Save(SecretValue),
    Test,
    Remove,
}

const KEYCHAIN_ERROR: &str = "Could not access the keychain. Unlock it and try again.";

impl Operation {
    fn run(self, secrets: &dyn Secrets, provider: ModelProvider) -> Result<Outcome, &'static str> {
        let account = SecretKey::ApiKey(provider);
        match self {
            Self::Check => match secrets.get(account).map_err(|_| KEYCHAIN_ERROR)? {
                Some(_) => Ok(Outcome::Present),
                None => Ok(Outcome::Missing),
            },
            Self::Save(value) => {
                secrets.set(account, &value).map_err(|_| KEYCHAIN_ERROR)?;
                Ok(Outcome::Present)
            }
            Self::Test => {
                let Some(key) = secrets.get(account).map_err(|_| KEYCHAIN_ERROR)? else {
                    return Ok(Outcome::Missing);
                };
                Ok(Outcome::Models(list_models(provider, &key)))
            }
            Self::Remove => {
                secrets.delete(account).map_err(|_| KEYCHAIN_ERROR)?;
                Ok(Outcome::Missing)
            }
        }
    }
}

enum Outcome {
    Present,
    Missing,
    Models(Result<Vec<String>, &'static str>),
}

impl Shell {
    pub(super) fn show_model_settings(&mut self, cx: &mut Context<Self>) {
        self.navigate(cx, Route::show_settings);
        self.palette
            .settings_scroll()
            .scroll_to_top_of_item(super::pages::MODEL_ITEM);
    }

    pub(super) fn prepare_provider(&mut self, cx: &mut Context<Self>) {
        let settings = self.route.scope() == Scope::Settings;
        let active = self.route.workspace().active();
        let target = active
            .filter(|db| db.state() == &OpenState::Open)
            .filter(|_| super::tabs::ask::visible(self))
            .map(|db| db.id());
        let state = &mut self.provider;
        if !settings {
            state.ask_return = None;
            if !state.key.read(cx).text().is_empty() {
                state.key.update(cx, |input, cx| input.set_text("", cx));
            }
        } else if state
            .ask_return
            .is_some_and(|(id, _)| Some(id) != self.route.workspace().active_id())
        {
            state.ask_return = None;
        }
        // Recheck on entry and target changes, never on every redraw. An
        // in-flight operation finishes before we check a different target.
        if !settings && target.is_none() {
            state.checked_for = None;
        }
        if !state.busy
            && ((target.is_some() && target != state.checked_for)
                || (settings && state.saved.is_none() && state.status.is_empty()))
        {
            state.checked_for = target;
            self.key_operation(Operation::Check, cx);
        }
    }

    fn select_provider(&mut self, provider: ModelProvider, cx: &mut Context<Self>) {
        let state = &mut self.provider;
        if provider == state.provider || state.busy {
            return;
        }
        state.provider = provider;
        state.saved = None;
        state.models.clear();
        state.picking = false;
        state.key.update(cx, |input, cx| input.set_text("", cx));
        let name = state
            .choice(self.persist.store.as_ref())
            .map_or_else(String::new, |c| c.model);
        state
            .model
            .update(cx, |input, cx| input.set_text(&name, cx));
        self.key_operation(Operation::Check, cx);
    }

    fn save_key(&mut self, cx: &mut Context<Self>) {
        let key = self.provider.key.read(cx).text().trim();
        if key.is_empty() || !key.bytes().all(|c| c.is_ascii_graphic()) {
            self.provider.status = "Enter a key without spaces.".into();
            cx.notify();
            return;
        }
        let value = SecretValue::new(key);
        self.provider
            .key
            .update(cx, |input, cx| input.set_text("", cx));
        self.key_operation(Operation::Save(value), cx);
    }

    fn key_operation(&mut self, op: Operation, cx: &mut Context<Self>) {
        let state = &mut self.provider;
        if state.busy {
            return;
        }
        if matches!(op, Operation::Check) {
            state.saved = None;
        }
        let Some(service) = cx.try_global::<AppSecrets>().cloned() else {
            state.saved = None;
            state.status = "No secret store is available.".into();
            cx.notify();
            return;
        };
        let provider = state.provider;
        state.busy = true;
        state.picking = false;
        state.models.clear();
        state.status = match &op {
            Operation::Test => "Requesting model list…",
            Operation::Save(_) => "Saving key…",
            Operation::Check => "Checking for a saved key…",
            Operation::Remove => "Removing key…",
        }
        .into();
        let job = cx.background_spawn(async move { op.run(&*service.secrets, provider) });
        cx.spawn(async move |this, cx| {
            let outcome = job.await;
            this.update(cx, |shell, cx| {
                let state = &mut shell.provider;
                state.busy = false;
                state.status = match outcome {
                    Ok(Outcome::Missing) => {
                        state.saved = Some(false);
                        "Add an API key to use AI features.".into()
                    }
                    Ok(Outcome::Present) => {
                        state.saved = Some(true);
                        "Key saved. Test the connection to list models.".into()
                    }
                    Ok(Outcome::Models(Ok(ids))) => {
                        state.saved = Some(true);
                        state.models = ids;
                        state.picking = !state.models.is_empty();
                        format!("Connected. {} models available.", state.models.len())
                    }
                    Ok(Outcome::Models(Err(error))) => error.into(),
                    Err(error) => {
                        state.saved = None;
                        error.into()
                    }
                };
                state.key.update(cx, |field, cx| {
                    field.set_placeholder(
                        if state.saved == Some(true) {
                            "••••••••  Saved"
                        } else {
                            "Enter API key"
                        },
                        cx,
                    );
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn save_model(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.provider;
        let name = state.model.read(cx).text().trim();
        if !valid_model_id(name) {
            state.status = "Enter a model ID without spaces.".into();
        } else if let Some(store) = &self.persist.store {
            let choice = ModelChoice {
                provider: state.provider,
                model: name.to_owned(),
            };
            store.update_app(|app| app.model = Some(choice));
            state.picking = false;
            state.status = "Model selected.".into();
        }
        cx.notify();
    }
}

/// Shared with Ask. The switches always name the database they affect.
pub(super) fn sharing(shell: &Shell, cx: &mut Context<Shell>) -> gpui::Div {
    let mut section = div().flex().flex_col().gap(px(6.));
    let Some(db) = shell
        .route
        .workspace()
        .active()
        .filter(|db| db.state() == &OpenState::Open)
    else {
        return section.child("Open a database to choose what else to share.");
    };
    let id = db.id();
    let PreferencesState::Loaded(prefs) = db.preferences() else {
        return section.child("Loading sharing preferences…");
    };
    section = section.child(format!("Share from {}", db.database().name));
    section.child(
        div()
            .flex()
            .flex_wrap()
            .gap(px(16.))
            .child(
                Switch::new("ai-samples", prefs.ai_data.sample_values)
                    .label("Sample property values")
                    .on_change(cx.listener(move |s, on: &bool, _, cx| {
                        s.change_preferences(id, |prefs| prefs.ai_data.sample_values = *on, cx);
                    })),
            )
            .child(
                Switch::new("ai-rows", prefs.ai_data.result_rows)
                    .label("Result rows in follow-ups")
                    .on_change(cx.listener(move |s, on: &bool, _, cx| {
                        s.change_preferences(id, |prefs| prefs.ai_data.result_rows = *on, cx);
                    })),
            ),
    )
}

pub(super) fn setup_button(
    id: DatabaseId,
    readiness: AskReadiness,
    cx: &mut Context<Shell>,
) -> Button {
    let label = match readiness {
        AskReadiness::MissingKey => "Add API key",
        AskReadiness::MissingModel => "Choose model",
        AskReadiness::Unavailable => "Retry",
        AskReadiness::Checking | AskReadiness::Ready => "AI settings",
    };
    Button::new("model-settings", label)
        .disabled(readiness == AskReadiness::Checking)
        .on_click(cx.listener(move |s, _, window, cx| {
            if readiness == AskReadiness::Unavailable {
                s.key_operation(Operation::Check, cx);
                return;
            }
            s.provider.ask_return.get_or_insert((id, s.route.scope()));
            s.show_model_settings(cx);
            let input = if readiness == AskReadiness::MissingKey {
                &s.provider.key
            } else {
                &s.provider.model
            };
            window.focus(&input.focus_handle(cx), cx);
        }))
}

pub(super) fn section(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let muted = cx.theme().muted;
    let state = &shell.provider;
    let has_draft = !state.key.read(cx).text().is_empty();
    let saved = state.saved == Some(true);
    let switch = PROVIDERS
        .iter()
        .fold(SegmentedControl::new("providers"), |control, (_, label)| {
            control.option(Segment::new(*label).disabled(state.busy))
        })
        .selected(usize::from(state.provider == ModelProvider::Anthropic))
        .on_select(
            cx.listener(|s, index: &usize, _, cx| s.select_provider(PROVIDERS[*index].0, cx)),
        );
    let memory = cx.try_global::<AppSecrets>().is_some_and(|s| s.memory);
    let tip = if memory {
        "Keys are held in memory for this run."
    } else {
        "Keys are stored in the system keychain."
    };
    let current = state.choice(shell.persist.store.as_ref()).map_or_else(
        || "No model selected".to_string(),
        |choice| format!("Using {} · {}", state.name(), choice.model),
    );
    let can_retry = state.saved.is_none() && !state.busy && cx.try_global::<AppSecrets>().is_some();
    let disclosure = "Test requests model names only. Ask sends your question with the schema or ontology and index details.";
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.))
        .pt(px(16.))
        .debug_selector(|| "provider-settings".into())
        .child(HEADING.text("AI provider"))
        .child(
            row()
                .child(switch)
                .child(SMALL.apply(div()).text_color(muted).child(current)),
        )
        .child(
            row()
                .child(div().w(px(80.)).child("API key"))
                .child(
                    div()
                        .debug_selector(|| "provider-key".into())
                        .w(px(256.))
                        .child(state.key.clone()),
                )
                .child(
                    Button::new(
                        "save-provider-key",
                        if saved { "Replace key" } else { "Save key" },
                    )
                    .disabled(state.busy || !has_draft)
                    .on_click(cx.listener(|s, _, _, cx| s.save_key(cx))),
                )
                .child(
                    Button::new("test-provider", "Test")
                        .disabled(state.busy || has_draft || !saved)
                        .on_click(cx.listener(|s, _, _, cx| s.key_operation(Operation::Test, cx))),
                )
                .child(
                    Button::new("remove-provider-key", "Remove key")
                        .disabled(state.busy || has_draft || !saved)
                        .on_click(
                            cx.listener(|s, _, _, cx| s.key_operation(Operation::Remove, cx)),
                        ),
                ),
        )
        .child(
            row()
                .child(
                    SMALL
                        .apply(div())
                        .text_color(muted)
                        .child(format!("{tip} {}", state.status)),
                )
                .when(can_retry, |row| {
                    row.child(
                        Button::new("retry-keychain", "Retry").on_click(
                            cx.listener(|s, _, _, cx| s.key_operation(Operation::Check, cx)),
                        ),
                    )
                }),
        )
        .child(
            row()
                .child(div().w(px(80.)).child("Model"))
                .child(
                    div()
                        .debug_selector(|| "provider-model".into())
                        .w(px(256.))
                        .child(state.model.clone()),
                )
                .when(!state.models.is_empty(), |r| {
                    r.child(
                        Button::new(
                            "browse-models",
                            if state.picking {
                                "Hide list"
                            } else {
                                "Choose…"
                            },
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.provider.picking = !s.provider.picking;
                            cx.notify();
                        })),
                    )
                })
                .child(
                    Button::new("save-model", "Use model")
                        .kind(ButtonKind::Primary)
                        .disabled(
                            state.busy
                                || !shell.has_settings_store()
                                || state.model.read(cx).text().trim().is_empty(),
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.save_model(cx))),
                )
                .when(state.ask_return.is_some(), |r| {
                    r.child(Button::new("ask-back", "Back to Ask").on_click(cx.listener(
                        |s, _, window, cx| {
                            if let Some((id, scope)) = s.provider.ask_return.take() {
                                s.resume_ask(id, scope, window, cx);
                            }
                        },
                    )))
                }),
        )
        .when(state.picking, |this| this.child(model_list(state, cx)))
        .child(SMALL.apply(div()).text_color(muted).child(disclosure))
        .child(sharing(shell, cx))
}

fn row() -> gpui::Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

fn model_list(state: &ProviderSettings, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    div()
        .id("model-list")
        .flex()
        .flex_col()
        .flex_none()
        .items_start()
        .gap(px(4.))
        .max_h(px(132.))
        .overflow_y_scroll()
        .children(
            state
                .models
                .iter()
                .enumerate()
                .map(|(ix, id)| {
                    let name = id.clone();
                    div()
                        .flex_none()
                        .child(
                            Button::new(("model", ix), name.clone()).on_click(cx.listener(
                                move |s, _, _, cx| {
                                    s.provider
                                        .model
                                        .update(cx, |input, cx| input.set_text(&name, cx));
                                    s.provider.picking = false;
                                    cx.notify();
                                },
                            )),
                        )
                })
                .collect::<Vec<_>>(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{shell::SurfacePolicy, theme, ui};
    use gpui::{TestAppContext, size};
    use relatitor_core::settings::{MemorySecrets, ThemeChoice};
    use relatitor_core::shell::ShellLayout;

    #[test]
    fn testing_a_missing_key_never_contacts_the_provider() {
        let secrets = MemorySecrets::new();
        assert!(matches!(
            Operation::Test.run(&secrets, ModelProvider::OpenAi),
            Ok(Outcome::Missing)
        ));
    }

    #[gpui::test]
    fn retry_checks_again_and_leaving_clears_an_unsaved_key(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init_for_tests(ThemeChoice::Light, cx);
            ui::init(cx);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            Shell::new(
                ShellLayout::default(),
                None,
                SurfacePolicy::Never,
                window,
                cx,
            )
        });
        view.update(cx, |s, cx| s.show_model_settings(cx));
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            assert_eq!(s.provider.saved, None);
            assert!(!s.provider.status.is_empty());
            cx.set_global(AppSecrets::memory());
            s.key_operation(Operation::Check, cx);
        });
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            assert_eq!(s.provider.saved, Some(false));
            s.provider
                .key
                .update(cx, |field, cx| field.set_text("sk-draft", cx));
            s.navigate(cx, Route::show_fleet);
            assert!(s.provider.key.read(cx).text().is_empty());
        });
    }

    #[gpui::test]
    fn keys_stay_with_their_provider_and_out_of_settings(cx: &mut TestAppContext) {
        let app_secrets = AppSecrets::memory();
        let secrets = app_secrets.secrets.clone();
        cx.update(|cx| {
            theme::init_for_tests(ThemeChoice::Dark, cx);
            ui::init(cx);
            cx.set_global(app_secrets);
        });
        let dir = std::env::temp_dir().join(format!(
            "relatitor-provider-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::at(&dir);
        let (view, cx) = cx.add_window_view(|window, cx| {
            Shell::new(
                ShellLayout::default(),
                Some(store.clone()),
                SurfacePolicy::Never,
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1000.), px(760.)));
        view.update(cx, |s, cx| s.show_model_settings(cx));
        cx.run_until_parked();
        const FAKE: &str = "sk-test-private-key-never-written";
        view.update(cx, |s, cx| {
            assert_eq!(s.provider.saved, Some(false));
            s.provider
                .key
                .update(cx, |field, cx| field.set_text(FAKE, cx));
            s.save_key(cx);
            assert_eq!(s.provider.key.read(cx).text(), "");
        });
        cx.run_until_parked();
        let account = SecretKey::ApiKey(ModelProvider::OpenAi);
        assert!(secrets.get(account).unwrap().is_some());
        view.update(cx, |s, cx| {
            assert_eq!(s.provider.saved, Some(true));
            assert!(!s.provider.status.contains(FAKE));
            s.provider
                .model
                .update(cx, |field, cx| field.set_text("my-model", cx));
            s.save_model(cx);
            s.select_provider(ModelProvider::Anthropic, cx);
        });
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            assert_eq!(s.provider.saved, Some(false));
            assert_eq!(s.provider.model.read(cx).text(), "");
            s.select_provider(ModelProvider::OpenAi, cx);
        });
        cx.run_until_parked();
        view.update(cx, |s, cx| {
            assert_eq!(s.provider.model.read(cx).text(), "my-model");
            s.key_operation(Operation::Remove, cx);
        });
        cx.run_until_parked();
        assert!(secrets.get(account).unwrap().is_none());
        store.flush().unwrap();
        let bytes = std::fs::read(store.store_path()).unwrap();
        assert!(!bytes.windows(FAKE.len()).any(|w| w == FAKE.as_bytes()));
        let reopened = SettingsStore::at(&dir).load_app();
        assert_eq!(reopened.model.unwrap().model, "my-model");
        view.update(cx, |s, _| {
            s.persist.store = None;
        });
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
