//! Fleet → Compose (docs/design/graph-composition). Checked stores that share
//! one cached ontology name are previewed, semantic matches are reviewed
//! before any text is sent, and the composed graph opens as a database with
//! its own tab (`opened.rs`). The core reads, matches and writes; this only
//! asks it.

mod opened;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use gpui::{AnyElement, Context, Entity, actions, div, prelude::*, px};
use relatitor_core::explore::meaning::MODELS;
use relatitor_core::fleet::compose::{
    self, Composed, Disclosure, Example, Exclusion, Plan, Source, StorePreview, Suggestion,
};
use relatitor_core::fleet::content::Mapping;
use relatitor_core::model::{ModelClient, ProviderClient};
use relatitor_core::session::CancelToken;
use relatitor_core::settings::{
    AcceptedMatch, Composition, CompositionSource, ModelProvider, SettingsStore,
};
use relatitor_core::shell::DatabaseId;

use super::setup::{column, row};
use super::{Shell, Tool};
use crate::services::AppSecrets;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::pill::{Pill, PillTone};
use crate::ui::section_caption::SectionCaption;
use crate::ui::text_input::TextInput;

pub(in crate::shell) use opened::{Opened, bar, mode_label};

actions!(fleet, [Compose]);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<Compose>(
        "fleet.compose",
        "Compose selected databases",
        ActionScope::Fleet,
        MapsTo::Relate("relate query --read-only · CREATE · relate clone"),
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &Compose, _, cx| s.start_compose(cx)))
}

/// The suggested threshold for Accept all.
const THRESHOLD: &str = "0.85";

enum Semantic {
    NotReviewed,
    /// What would be sent, shown before anything is sent.
    Disclosed(Disclosure),
    Suggested(Vec<Suggestion>),
}

pub(super) struct Panel {
    ontology: String,
    plan: Plan,
    pub(super) preview: Option<Result<Vec<StorePreview>, String>>,
    semantic: Semantic,
    /// Reviewed matches: saved for this ontology name, and accepted here.
    pub(super) accepted: Vec<AcceptedMatch>,
    threshold: Entity<TextInput>,
    pub(super) client: Arc<dyn ModelClient>,
    pub(super) busy: Option<&'static str>,
    job: u64,
    cancel: CancelToken,
    notice: Option<String>,
}

/// Whether two accepted matches join the same ends.
fn same(a: &AcceptedMatch, b: &AcceptedMatch) -> bool {
    a.label == b.label && a.left == b.left && a.right == b.right
}

impl Panel {
    fn mappings(&self) -> Vec<Vec<Mapping>> {
        match &self.preview {
            Some(Ok(stores)) => compose::name_mappings(&self.plan, stores),
            _ => vec![Vec::new(); self.plan.sources.len()],
        }
    }

    fn is_accepted(&self, suggestion: &Suggestion) -> bool {
        let candidate = suggestion.accepted(SystemTime::now());
        self.accepted.iter().any(|a| same(a, &candidate))
    }

    fn accept(&mut self, suggestions: impl IntoIterator<Item = Suggestion>) {
        for suggestion in suggestions {
            let candidate = suggestion.accepted(SystemTime::now());
            if !self.accepted.iter().any(|a| same(a, &candidate)) {
                self.accepted.push(candidate);
            }
        }
    }

    fn store_name(&self, letter: &str) -> String {
        match &self.preview {
            Some(Ok(stores)) => stores
                .iter()
                .find(|s| s.letter == letter)
                .map_or_else(|| letter.to_owned(), |s| format!("{letter} · {}", s.name)),
            _ => letter.to_owned(),
        }
    }
}

/// What a compose or recompose reads and matches.
#[derive(Clone)]
pub(super) struct Job {
    ontology: String,
    plan: Plan,
    mappings: Vec<Vec<Mapping>>,
    accepted: Vec<AcceptedMatch>,
}

impl Job {
    /// Blocking. Find the reviewed matches again in fresh candidates, then
    /// compose. The source stores are only read.
    fn run(&self, settings: Option<PathBuf>, cancel: &CancelToken) -> Result<Composed, String> {
        let mut plan = self.plan.clone();
        if !self.accepted.is_empty() {
            let stores = compose::candidates(&plan, &self.mappings, settings.as_deref(), cancel)?;
            plan.matches = compose::relocate(&self.accepted, &stores).0;
        }
        compose::compose(&plan, settings.as_deref(), cancel)
    }

    /// The record that keeps the reviewed matches for Recompose.
    fn composition(&self) -> Composition {
        let now = SystemTime::now();
        Composition {
            ontology_name: self.ontology.clone(),
            updated_at: now,
            sources: self
                .plan
                .sources
                .iter()
                .map(|s| CompositionSource {
                    path: s.row.path.clone(),
                    checkpoint_lsn: s.row.metadata.as_ref().and_then(|m| m.checkpoint_lsn),
                    composed_at: now,
                })
                .collect(),
            matches: self.accepted.clone(),
        }
    }
}

impl super::Fleet {
    pub(super) fn compose_panel(&mut self) -> Option<&mut Panel> {
        match &mut self.tool {
            Some(Tool::Compose(panel)) => Some(panel),
            _ => None,
        }
    }

    /// The ontology name the checked stores share, when Compose can start.
    pub(super) fn composable(&self) -> Option<String> {
        compose::shared_ontology(&self.table.targets()).map(str::to_owned)
    }
}

impl Shell {
    pub(super) fn start_compose(&mut self, cx: &mut Context<Self>) {
        let fleet = &mut self.fleet;
        if fleet.tool.is_some() {
            return;
        }
        let Some(ontology) = fleet.composable() else {
            fleet.notice =
                Some("Check two to eight databases that share one ontology name.".into());
            cx.notify();
            return;
        };
        let secrets = cx
            .try_global::<AppSecrets>()
            .cloned()
            .unwrap_or_else(AppSecrets::memory);
        let plan = Plan {
            sources: fleet
                .table
                .targets()
                .into_iter()
                .map(|row| Source {
                    row,
                    labels: BTreeSet::new(),
                })
                .collect(),
            ..Default::default()
        };
        fleet.notice = None;
        fleet.tool = Some(Tool::Compose(Box::new(Panel {
            ontology: ontology.clone(),
            plan,
            preview: None,
            semantic: Semantic::NotReviewed,
            accepted: Vec::new(),
            threshold: cx.new(|cx| TextInput::new(cx).text_value(THRESHOLD)),
            client: Arc::new(ProviderClient::new(ModelProvider::OpenAi, secrets.secrets)),
            busy: None,
            job: 0,
            cancel: CancelToken::new(),
            notice: None,
        })));
        // Matches reviewed for this ontology name before are reused.
        if let Some(store) = self.persist.store.clone() {
            let read = cx.background_spawn(async move { store.composition(&ontology) });
            cx.spawn(async move |this, cx| {
                let saved = read.await;
                this.update(cx, |shell, cx| {
                    if let Some(panel) = shell.fleet.compose_panel()
                        && let Ok(Some(saved)) = saved
                        && saved.ontology_name == panel.ontology
                    {
                        panel.accepted = saved.matches;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        self.preview_compose(cx);
    }

    /// Runs `work` off the UI thread for the open Compose panel, then
    /// `finish` with its result, unless the panel closed meanwhile.
    fn compose_job<T: Send + 'static>(
        &mut self,
        label: &'static str,
        work: impl FnOnce(&CancelToken) -> T + Send + 'static,
        finish: impl FnOnce(&mut Shell, T, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.fleet.compose_panel() else {
            return;
        };
        if panel.busy.is_some() {
            return;
        }
        panel.job += 1;
        let job = panel.job;
        panel.cancel = CancelToken::new();
        panel.busy = Some(label);
        panel.notice = None;
        let cancel = panel.cancel.clone();
        let task = cx.background_spawn(async move { work(&cancel) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |shell, cx| {
                let Some(panel) = shell.fleet.compose_panel().filter(|p| p.job == job) else {
                    return;
                };
                panel.busy = None;
                finish(shell, result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn preview_compose(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.fleet.compose_panel() else {
            return;
        };
        let plan = panel.plan.clone();
        let settings = self.fleet.sources.settings_path.clone();
        self.compose_job(
            "Reading each database…",
            move |cancel| compose::preview(&plan, settings.as_deref(), cancel),
            |shell, result, _| {
                if let Some(panel) = shell.fleet.compose_panel() {
                    panel.preview = Some(result);
                    panel.semantic = Semantic::NotReviewed;
                }
            },
            cx,
        );
    }

    fn toggle_compose_label(&mut self, store: usize, label: String, cx: &mut Context<Self>) {
        if let Some(source) = self
            .fleet
            .compose_panel()
            .and_then(|p| p.plan.sources.get_mut(store))
            && !source.labels.remove(&label)
        {
            source.labels.insert(label);
        }
        cx.notify();
    }

    /// Reads the candidates and shows what matching would send. Sends nothing.
    fn disclose_matches(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.fleet.compose_panel() else {
            return;
        };
        let plan = panel.plan.clone();
        let mappings = panel.mappings();
        let settings = self.fleet.sources.settings_path.clone();
        self.compose_job(
            "Reading match candidates…",
            move |cancel| {
                let stores = compose::candidates(&plan, &mappings, settings.as_deref(), cancel)?;
                compose::disclose(stores, MODELS[0])
            },
            |shell, result, _| {
                if let Some(panel) = shell.fleet.compose_panel() {
                    match result {
                        Ok(disclosure) => panel.semantic = Semantic::Disclosed(disclosure),
                        Err(e) => panel.notice = Some(e),
                    }
                }
            },
            cx,
        );
    }

    /// The user approved the disclosure: embed exactly its texts.
    fn send_for_matches(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.fleet.compose_panel() else {
            return;
        };
        let Semantic::Disclosed(disclosure) =
            std::mem::replace(&mut panel.semantic, Semantic::NotReviewed)
        else {
            return;
        };
        let client = panel.client.clone();
        let approval = disclosure.approve();
        self.compose_job(
            "Asking for suggestions…",
            move |cancel| approval.suggest(client.as_ref(), cancel),
            |shell, result, _| {
                if let Some(panel) = shell.fleet.compose_panel() {
                    match result {
                        Ok(list) => panel.semantic = Semantic::Suggested(list),
                        Err(e) => panel.notice = Some(e),
                    }
                }
            },
            cx,
        );
    }

    pub(super) fn accept_match(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(panel) = self.fleet.compose_panel()
            && let Semantic::Suggested(list) = &panel.semantic
            && let Some(suggestion) = list.get(index).cloned()
        {
            panel.accept([suggestion]);
        }
        cx.notify();
    }

    fn accept_above(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.fleet.compose_panel() else {
            return;
        };
        let Semantic::Suggested(list) = &panel.semantic else {
            return;
        };
        match panel.threshold.read(cx).text().trim().parse::<f64>() {
            Ok(threshold) if (-1. ..=1.).contains(&threshold) => {
                let chosen = compose::accept_above(list, threshold);
                panel.accept(chosen);
                panel.notice = None;
            }
            _ => panel.notice = Some("Enter a threshold between -1 and 1, such as 0.85.".into()),
        }
        cx.notify();
    }

    fn run_compose(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.fleet.compose_panel() else {
            return;
        };
        let job = Job {
            ontology: panel.ontology.clone(),
            plan: panel.plan.clone(),
            mappings: panel.mappings(),
            accepted: panel.accepted.clone(),
        };
        let settings = self.fleet.sources.settings_path.clone();
        let store = self.persist.store.clone();
        let work = job.clone();
        self.compose_job(
            "Composing…",
            move |cancel| {
                let composed = work.run(settings, cancel)?;
                save_matches(store.as_ref(), &work);
                Ok::<_, String>(composed)
            },
            move |shell, result, cx| match result {
                Ok(composed) => {
                    shell.fleet.tool = None;
                    shell.open_composed(composed, job, None, cx);
                }
                Err(e) => {
                    if let Some(panel) = shell.fleet.compose_panel() {
                        panel.notice = Some(e);
                    }
                }
            },
            cx,
        );
    }

    /// Opens a composition of the worked example, which owns its sources.
    pub(in crate::shell) fn open_example(
        &mut self,
        example: Example,
        composed: Composed,
        cx: &mut Context<Self>,
    ) -> DatabaseId {
        let job = Job {
            ontology: "Agent Memory".into(),
            mappings: compose::name_mappings(&example.plan, &composed.stores),
            plan: example.plan.clone(),
            accepted: Vec::new(),
        };
        self.open_composed(composed, job, Some(Arc::new(example)), cx)
    }

    fn close_compose(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.fleet.compose_panel() {
            panel.cancel.cancel();
        }
        self.fleet.tool = None;
        cx.notify();
    }
}

/// Blocking. Keep the reviewed matches for this ontology name.
fn save_matches(store: Option<&SettingsStore>, job: &Job) {
    if let Some(store) = store
        && store.save_composition(&job.composition()).is_err()
    {
        crate::log_file::notice("compose: reviewed matches not saved");
    }
}

impl Panel {
    pub(super) fn render(&self, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let busy = self.busy.is_some();
        let ready = matches!(self.preview, Some(Ok(_)));
        let head = row()
            .child(HEADING.text("Compose"))
            .child(self.ontology.clone())
            .child(div().flex_1())
            .child(
                div().debug_selector(|| "compose-run".into()).child(
                    Button::new("compose-run", "Compose")
                        .kind(ButtonKind::Primary)
                        .disabled(busy || !ready)
                        .on_click(cx.listener(|s, _, _, cx| s.run_compose(cx))),
                ),
            )
            .child(
                Button::new("compose-close", "Close")
                    .on_click(cx.listener(|s, _, _, cx| s.close_compose(cx))),
            );
        column()
            .id("compose-panel")
            .debug_selector(|| "compose-panel".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(head)
            .when_some(self.busy, |d, label| {
                d.child(
                    row()
                        .child(SMALL.apply(div()).text_color(theme.muted).child(label))
                        .child(Button::new("compose-stop", "Stop").on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(p) = s.fleet.compose_panel() {
                                    p.cancel.cancel();
                                }
                                cx.notify();
                            },
                        ))),
                )
            })
            .when_some(self.notice.clone(), |d, notice| {
                d.child(
                    div()
                        .debug_selector(|| "compose-notice".into())
                        .text_color(theme.warn)
                        .child(notice),
                )
            })
            .child(self.stores(cx))
            .child(self.semantic(cx))
            .into_any_element()
    }

    fn stores(&self, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut list = column().child(SectionCaption::new("Databases").rule());
        let Some(preview) = &self.preview else {
            return list.into_any_element();
        };
        let stores = match preview {
            Ok(stores) => stores,
            Err(e) => {
                return list
                    .child(div().text_color(theme.warn).child(e.clone()))
                    .into_any_element();
            }
        };
        for (i, store) in stores.iter().enumerate() {
            let version = store.ontology.as_ref().map_or_else(
                || "No ontology".to_owned(),
                relatitor_core::fleet::context::version_label,
            );
            let nodes = store
                .nodes
                .map_or_else(|| "Unknown size".to_owned(), |n| format!("{n} nodes"));
            let mut entry = column()
                .debug_selector(move || format!("compose-store-{i}"))
                .child(
                    row()
                        .child(HEADING.text(format!("{} · {}", store.letter, store.name)))
                        .child(Pill::new(("compose-version", i), version))
                        .child(SMALL.apply(div()).text_color(theme.muted).child(nodes)),
                )
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child(store.path.display().to_string()),
                );
            if let Some(exclusion) = &store.exclusion {
                entry = entry.child(
                    div()
                        .debug_selector(move || format!("compose-exclusion-{i}"))
                        .text_color(theme.warn)
                        .child(exclusion.reason()),
                );
            }
            if matches!(store.exclusion, Some(Exclusion::OverCap { .. })) {
                entry = entry.child(self.label_picker(i, store, cx));
            }
            list = list.child(entry);
        }
        list.into_any_element()
    }

    /// Labels to compose from a store over the node cap.
    fn label_picker(&self, i: usize, store: &StorePreview, cx: &mut Context<Shell>) -> AnyElement {
        let chosen = &self.plan.sources[i].labels;
        row()
            .debug_selector(move || format!("compose-labels-{i}"))
            .child(SMALL.text("Labels to compose"))
            .children(store.labels.iter().enumerate().map(|(j, label)| {
                let on = chosen.contains(label);
                let label = label.clone();
                Pill::new(("compose-label", i * 1000 + j), label.clone())
                    .tone(if on {
                        PillTone::Accent
                    } else {
                        PillTone::Neutral
                    })
                    .on_click(
                        cx.listener(move |s, _, _, cx| {
                            s.toggle_compose_label(i, label.clone(), cx)
                        }),
                    )
            }))
            .child(
                Button::new(("compose-repreview", i), "Preview again")
                    .disabled(self.busy.is_some() || chosen.is_empty())
                    .on_click(cx.listener(|s, _, _, cx| s.preview_compose(cx))),
            )
            .into_any_element()
    }

    fn semantic(&self, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let busy = self.busy.is_some();
        let ready = matches!(self.preview, Some(Ok(_)));
        let mut section = column()
            .debug_selector(|| "compose-semantic".into())
            .child(SectionCaption::new("Semantic matches").rule())
            .child(SMALL.apply(div()).text_color(theme.muted).child(format!(
                "Keys and names match on this device. {} reviewed matches will be merged.",
                self.accepted.len()
            )));
        match &self.semantic {
            Semantic::NotReviewed => {
                section = section.child(
                    div().debug_selector(|| "compose-review".into()).child(
                        Button::new("compose-review", "Review semantic matches…")
                            .disabled(busy || !ready)
                            .on_click(cx.listener(|s, _, _, cx| s.disclose_matches(cx))),
                    ),
                );
            }
            Semantic::Disclosed(disclosure) => {
                let what = if disclosure.reuses_stored_vectors {
                    format!(
                        "Every database records {}, so stored vectors are reused. {} texts without a vector go to OpenAI.",
                        disclosure.model,
                        disclosure.texts.len()
                    )
                } else {
                    format!(
                        "Nothing has been sent. Sending goes to OpenAI ({}), one request for each of these {} texts.",
                        disclosure.model,
                        disclosure.texts.len()
                    )
                };
                section = section
                    .child(
                        div()
                            .debug_selector(|| "compose-disclosure".into())
                            .child(what),
                    )
                    .children(disclosure.texts.iter().map(|t| {
                        SMALL.text(format!(
                            "{} · {} · {}",
                            self.store_name(&t.letter),
                            t.label,
                            t.text
                        ))
                    }))
                    .child(
                        row()
                            .child(
                                div().debug_selector(|| "compose-send".into()).child(
                                    Button::new("compose-send", "Send and suggest matches")
                                        .kind(ButtonKind::Primary)
                                        .disabled(busy || disclosure.texts.is_empty())
                                        .on_click(
                                            cx.listener(|s, _, _, cx| s.send_for_matches(cx)),
                                        ),
                                ),
                            )
                            .child(Button::new("compose-withdraw", "Cancel").on_click(
                                cx.listener(|s, _, _, cx| {
                                    if let Some(p) = s.fleet.compose_panel() {
                                        p.semantic = Semantic::NotReviewed;
                                    }
                                    cx.notify();
                                }),
                            )),
                    );
            }
            Semantic::Suggested(list) => {
                section = section
                    .child(
                        row()
                            .child(SMALL.text("Accept all at or above"))
                            .child(div().w(px(80.)).child(self.threshold.clone()))
                            .child(
                                div()
                                    .debug_selector(|| "compose-accept-above".into())
                                    .child(
                                        Button::new("compose-accept-above", "Accept all").on_click(
                                            cx.listener(|s, _, _, cx| s.accept_above(cx)),
                                        ),
                                    ),
                            ),
                    )
                    .when(list.is_empty(), |d| d.child("No suggestions."))
                    .children(list.iter().enumerate().map(|(i, s)| {
                        let accepted = self.is_accepted(s);
                        row()
                            .debug_selector(move || format!("compose-suggestion-{i}"))
                            .child(SMALL.text(format!(
                                "{} · {} “{}” ↔ {} “{}” · score {:.2}",
                                s.label,
                                self.store_name(&s.left.letter),
                                s.left.text,
                                self.store_name(&s.right.letter),
                                s.right.text,
                                s.score
                            )))
                            .child(
                                Button::new(
                                    ("compose-accept", i),
                                    if accepted { "Accepted" } else { "Accept" },
                                )
                                .disabled(accepted)
                                .on_click(cx.listener(move |s, _, _, cx| s.accept_match(i, cx))),
                            )
                    }));
            }
        }
        section.into_any_element()
    }
}
