//! Fleet → Compose (docs/design/graph-composition). Checked stores that share
//! one cached ontology name are previewed, semantic matches are reviewed
//! before any text is sent, and the composed graph opens as a database with
//! its own tab (`shell/composed.rs`). The core reads, matches and writes;
//! this only asks it.

use std::collections::BTreeSet;
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{AnyElement, Context, Entity, actions, div, prelude::*, px};
use relatitor_core::explore::meaning::MODELS;
use relatitor_core::fleet::compose::{
    self, AcceptedMatch, ComposeError, Composed, Disclosure, Example, Exclusion, Plan, Source,
    StorePreview, Suggestion,
};
use relatitor_core::fleet::context::source_label;
use relatitor_core::model::{ModelClient, ProviderClient};
use relatitor_core::session::CancelToken;
use relatitor_core::settings::{Composition, ModelProvider};
use relatitor_core::shell::DatabaseId;

use super::setup::{column, row};
use super::{Shell, Tool};
use crate::services::AppSecrets;
use crate::shell::composed::store_label;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::pill::{Pill, PillTone};
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::text_input::TextInput;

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
    /// The stores, their chosen labels and the reviewed matches: those
    /// saved for this ontology name and those accepted here.
    pub(super) plan: Plan,
    pub(super) preview: Option<Vec<StorePreview>>,
    /// An old survey can still offer label choices while awaiting a new preview.
    preview_current: bool,
    /// Saving replaces all approvals for this ontology. Never overwrite an
    /// unreadable set with only the approvals made in this panel.
    match_load_error: Option<String>,
    // Settings replace an ontology's complete list. Keep reviews for other
    // files out of the current job, its counts and its missing-match banner.
    other_matches: Vec<AcceptedMatch>,
    semantic: Semantic,
    threshold: Entity<TextInput>,
    /// None without the system's secret store: nothing can be sent.
    pub(super) client: Option<Arc<dyn ModelClient>>,
    pub(super) busy: Option<&'static str>,
    /// Job numbers start over when a new panel opens, even for the same stores.
    lifetime: Arc<()>,
    job: u64,
    cancel: CancelToken,
    notice: Option<String>,
}

impl Panel {
    /// A reply is valid for one request in one opening of Compose.
    pub(super) fn current_job(&self) -> impl Fn(&Panel) -> bool + use<> {
        let lifetime = self.lifetime.clone();
        let number = self.job;
        move |panel| Arc::ptr_eq(&panel.lifetime, &lifetime) && panel.job == number
    }

    fn participating(&self) -> usize {
        self.preview
            .iter()
            .flatten()
            .filter(|store| store.exclusion().is_none())
            .count()
    }

    fn ready(&self) -> bool {
        self.preview_current && self.participating() > 0
    }

    fn invalidate_preview(&mut self) {
        self.preview_current = false;
        self.semantic = Semantic::NotReviewed;
        self.notice = None;
    }

    fn toggle_label(&mut self, index: usize, label: String) {
        let labels = &mut self.plan.sources[index].labels;
        if !labels.remove(&label) {
            labels.insert(label);
        }
        self.invalidate_preview();
    }

    fn is_accepted(&self, suggestion: &Suggestion) -> bool {
        self.plan.matches.contains(&suggestion.accepted())
    }

    /// An explicit approval supersedes the same pair on replaced files.
    /// Automatic reuse above still requires exact file identities.
    fn accept(&mut self, matches: impl IntoIterator<Item = AcceptedMatch>) {
        for candidate in matches {
            if let Some(old) = self
                .plan
                .matches
                .iter_mut()
                .find(|m| m.same_pair(&candidate))
            {
                *old = candidate;
            } else {
                self.plan.matches.push(candidate);
            }
        }
    }

    /// `A · name` for the previewed store with `letter`.
    fn store_label(&self, letter: &str) -> String {
        let names: Vec<String> = self
            .preview
            .iter()
            .flatten()
            .map(|s| s.store().name.clone())
            .collect();
        store_label(&names, letter)
    }

    /// The compose this panel asks for, with the settings at `settings`.
    fn job(&self, settings: Option<PathBuf>) -> Job {
        Job {
            ontology: self.ontology.clone(),
            plan: self.plan.clone(),
            settings,
        }
    }
}

/// What a compose or recompose reads, with the reviewed matches in its plan.
#[derive(Clone)]
pub(in crate::shell) struct Job {
    pub(in crate::shell) ontology: String,
    pub(in crate::shell) plan: Plan,
    /// The settings store, for the stores' saved mappings.
    settings: Option<PathBuf>,
}

impl Job {
    /// Blocking. Read each source once, resolve the reviewed matches by name
    /// in that read, and compose. The source stores are only read.
    pub(in crate::shell) fn run(&self, cancel: &CancelToken) -> Result<Composed, ComposeError> {
        compose::compose(&self.plan, self.settings.as_deref(), cancel)
    }

    /// The record that keeps the reviewed matches for Recompose.
    fn composition(&self) -> Composition {
        Composition {
            ontology_name: self.ontology.clone(),
            matches: self.plan.matches.clone(),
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
        let client = cx.try_global::<AppSecrets>().map(|secrets| {
            Arc::new(ProviderClient::new(
                ModelProvider::OpenAi,
                secrets.secrets.clone(),
            )) as Arc<dyn ModelClient>
        });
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
            ontology,
            plan,
            preview: None,
            preview_current: false,
            match_load_error: None,
            other_matches: Vec::new(),
            semantic: Semantic::NotReviewed,
            threshold: cx.new(|cx| TextInput::new(cx).text_value(THRESHOLD)),
            client,
            busy: None,
            lifetime: Arc::new(()),
            job: 0,
            cancel: CancelToken::new(),
            notice: None,
        })));
        self.preview_compose(cx);
    }

    /// Keep a running job's scope and reviewed matches frozen.
    fn change_compose(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Panel)) {
        if let Some(panel) = self.fleet.compose_panel().filter(|p| p.busy.is_none()) {
            change(panel);
            cx.notify();
        }
    }

    /// Starts the work `start` takes from the open Compose panel, off the UI
    /// thread. When it ends, unless the panel closed meanwhile, an error is
    /// the panel's notice and a value goes to `finish` with the panel. A
    /// composed graph `finish` hands back opens in the panel's place, and its
    /// reviewed matches are saved.
    fn compose_job<T: Send + 'static, E: Display + Send + 'static>(
        &mut self,
        label: &'static str,
        start: impl FnOnce(&mut Panel) -> Option<Box<dyn FnOnce(&CancelToken) -> Result<T, E> + Send>>,
        finish: impl FnOnce(&mut Panel, T) -> Option<(Composed, Job)> + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.fleet.compose_panel().filter(|p| p.busy.is_none()) else {
            return;
        };
        let Some(work) = start(panel) else {
            return;
        };
        panel.job += 1;
        let current = panel.current_job();
        panel.cancel = CancelToken::new();
        panel.busy = Some(label);
        panel.notice = None;
        let cancel = panel.cancel.clone();
        let task = cx.background_spawn(async move { work(&cancel) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |shell, cx| {
                let Some(panel) = shell.fleet.compose_panel().filter(|p| current(p)) else {
                    return;
                };
                panel.busy = None;
                if panel.cancel.is_cancelled() {
                    panel.notice = Some("Stopped.".into());
                    cx.notify();
                    return;
                }
                let composed = match result {
                    Ok(value) => finish(panel, value),
                    Err(e) => {
                        panel.notice = Some(e.to_string());
                        None
                    }
                };
                if let Some((composed, job)) = composed {
                    let saved = panel.match_load_error.is_none().then(|| {
                        let mut saved = job.composition();
                        saved.matches.append(&mut panel.other_matches);
                        saved
                    });
                    shell.fleet.tool = None;
                    let id = shell.open_composed(composed, job, None, cx);
                    if let Some(saved) = saved {
                        shell.save_matches(id, saved, cx);
                    } else {
                        shell.composed_notice(id, "Reviewed matches are available only in this tab. The saved matches could not be read.".into(), cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn preview_compose(&mut self, cx: &mut Context<Self>) {
        let settings = self.fleet.sources.settings_path.clone();
        let saved = self.persist.store.clone();
        self.compose_job(
            "Reading each database…",
            |panel| {
                panel.invalidate_preview();
                let plan = panel.plan.clone();
                // Read saved matches with the first preview so a late settings
                // reply cannot change a reviewed plan or a newly opened panel.
                let saved = saved.filter(|_| panel.preview.is_none());
                let ontology = panel.ontology.clone();
                Some(Box::new(move |cancel| {
                    let stores = compose::preview(&plan, settings.as_deref(), cancel)?;
                    let matches = saved.map(|store| store.composition(&ontology));
                    Ok::<_, ComposeError>((stores, matches))
                }))
            },
            |panel, (stores, matches)| {
                panel.preview = Some(stores);
                panel.preview_current = true;
                if panel
                    .plan
                    .quorum
                    .is_some_and(|q| q >= panel.participating())
                {
                    panel.plan.quorum = None;
                }
                match matches {
                    Some(Ok(Some(saved))) if saved.ontology_name == panel.ontology => {
                        let selected = |path: &PathBuf| panel.plan.sources.iter().any(|s| s.row.path == *path);
                        (panel.plan.matches, panel.other_matches) = saved.matches.into_iter()
                            .partition(|m| selected(&m.left.path) && selected(&m.right.path));
                    }
                    Some(Err(e)) => {
                        panel.match_load_error = Some(format!("Saved matches could not be read. New approvals will stay in this tab. {e}"));
                    }
                    _ => {}
                }
                None
            },
            cx,
        );
    }

    /// Reads the candidates and shows what matching would send. Sends nothing.
    fn disclose_matches(&mut self, cx: &mut Context<Self>) {
        let settings = self.fleet.sources.settings_path.clone();
        self.compose_job(
            "Reading match candidates…",
            |panel| {
                if !panel.ready() || panel.participating() < 2 {
                    return None;
                }
                let plan = panel.plan.clone();
                Some(Box::new(move |cancel| {
                    let stores = compose::candidates(&plan, settings.as_deref(), cancel)
                        .map_err(|e| e.to_string())?;
                    compose::disclose(stores, MODELS[0])
                }))
            },
            |panel, disclosure| {
                panel.semantic = Semantic::Disclosed(disclosure);
                None
            },
            cx,
        );
    }

    /// The user approved the disclosure: embed exactly its texts.
    fn send_for_matches(&mut self, cx: &mut Context<Self>) {
        self.compose_job(
            "Asking for suggestions…",
            |panel| {
                if !panel.ready() || panel.participating() < 2 {
                    return None;
                }
                let client = panel.client.clone()?;
                let Semantic::Disclosed(disclosure) =
                    std::mem::replace(&mut panel.semantic, Semantic::NotReviewed)
                else {
                    return None;
                };
                let approval = disclosure.approve();
                Some(Box::new(move |cancel| {
                    approval.suggest(client.as_ref(), cancel)
                }))
            },
            |panel, list| {
                panel.semantic = Semantic::Suggested(list);
                None
            },
            cx,
        );
    }

    fn run_compose(&mut self, cx: &mut Context<Self>) {
        let settings = self.fleet.sources.settings_path.clone();
        self.compose_job(
            "Composing…",
            |panel| {
                if !panel.ready() {
                    return None;
                }
                let job = panel.job(settings);
                Some(Box::new(move |cancel| {
                    job.run(cancel).map(|graph| (graph, job))
                }))
            },
            |_, composed| Some(composed),
            cx,
        );
    }

    /// Keeps the reviewed matches of composed database `id` for its ontology
    /// name, off the UI thread; a failure shows in its bar.
    fn save_matches(&mut self, id: DatabaseId, record: Composition, cx: &mut Context<Self>) {
        let Some(store) = self.persist.store.clone() else {
            return;
        };
        let saved = cx.background_spawn(async move { store.save_composition(&record) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = saved.await {
                this.update(cx, |shell, cx| {
                    shell.composed_notice(id, format!("Reviewed matches were not saved. {e}"), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    pub(super) fn accept_match(&mut self, index: usize, cx: &mut Context<Self>) {
        self.change_compose(cx, |panel| {
            if let Semantic::Suggested(list) = &panel.semantic
                && let Some(suggestion) = list.get(index)
            {
                let accepted = suggestion.accepted();
                panel.accept([accepted]);
            }
        });
    }

    fn accept_above(&mut self, cx: &mut Context<Self>) {
        let Some(threshold) = self
            .fleet
            .compose_panel()
            .map(|p| p.threshold.read(cx).text().trim().parse::<f64>())
        else {
            return;
        };
        self.change_compose(cx, |panel| {
            let Semantic::Suggested(list) = &panel.semantic else {
                return;
            };
            match threshold {
                Ok(threshold) if (-1. ..=1.).contains(&threshold) => {
                    let chosen: Vec<_> = compose::accept_above(list, threshold)
                        .into_iter()
                        .map(|s| s.accepted())
                        .collect();
                    panel.accept(chosen);
                    panel.notice = None;
                }
                _ => {
                    panel.notice = Some("Enter a threshold between -1 and 1, such as 0.85.".into())
                }
            }
        });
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
            plan: example.plan.clone(),
            settings: None,
        };
        self.open_composed(composed, job, Some(Arc::new(example)), cx)
    }

    fn stop_compose(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.fleet.compose_panel() {
            panel.cancel.cancel();
            cx.notify();
        }
    }

    fn close_compose(&mut self, cx: &mut Context<Self>) {
        self.stop_compose(cx);
        self.fleet.tool = None;
    }
}

impl Panel {
    pub(super) fn render(&self, _: &Shell, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let busy = self.busy.is_some();
        let ready = self.ready();
        let head = row()
            .child(HEADING.text("Compose"))
            .child(self.ontology.clone())
            .child(div().flex_1())
            .child(
                div().debug_selector(|| "compose-repreview".into()).child(
                    Button::new("compose-repreview", "Preview again")
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, _, cx| s.preview_compose(cx))),
                ),
            )
            .child(
                div().debug_selector(|| "compose-run".into()).child(
                    Button::new("compose-run", "Compose")
                        .kind(ButtonKind::Primary)
                        .disabled(busy || !ready)
                        .on_click(cx.listener(|s, _, _, cx| s.run_compose(cx))),
                ),
            )
            .child(
                div().debug_selector(|| "compose-close".into()).child(
                    Button::new("compose-close", "Close")
                        .on_click(cx.listener(|s, _, _, cx| s.close_compose(cx))),
                ),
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
                        .child(Button::new("compose-stop", "Stop").on_click(
                            cx.listener(|s, _, _, cx| s.stop_compose(cx)),
                        )),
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
            .when_some(self.match_load_error.clone(), |d, warning| {
                d.child(div().text_color(theme.warn).child(warning))
            })
            .when(self.preview_current, |d| d.child(self.quorum(cx)))
            .when(!busy && !self.preview_current && self.preview.is_some(), |d| {
                d.child(
                    div()
                        .debug_selector(|| "compose-needs-preview".into())
                        .id("compose-needs-preview")
                        .role(gpui::Role::Status)
                        .text_color(theme.warn)
                        .child("Showing the previous survey. Choose Preview again to check the current labels."),
                )
            })
            .child(self.stores(cx))
            .child(self.semantic(cx))
            .into_any_element()
    }

    /// Agreement counts stores. Semantic similarity has its own score control.
    fn quorum(&self, cx: &mut Context<Shell>) -> AnyElement {
        let count = self.participating();
        let heading = format!("{count} of {} stores included", self.plan.sources.len());
        let mut line = row()
            .debug_selector(|| "compose-agreement".into())
            .child(HEADING.text("Agreement"))
            .child(SMALL.text(heading));
        if count < 2 {
            return line
                .child(if count == 0 {
                    "No store can be composed."
                } else {
                    "One store alone can only contribute additions."
                })
                .into_any_element();
        }
        let mut choices = SegmentedControl::new("compose-quorum")
            .wrap()
            .selected(self.plan.quorum.unwrap_or(count) - 2);
        for required in 2..=count {
            let label = if required == count {
                format!("All {count}")
            } else {
                format!("{required} of {count}")
            };
            choices = choices.option(
                Segment::new(label)
                    .help(format!(
                        "Require agreement from {required} stores where available"
                    ))
                    .disabled(self.busy.is_some()),
            );
        }
        line = line.child(
            choices.on_select(cx.listener(move |shell, index: &usize, _, cx| {
                shell.change_compose(cx, |panel| {
                    let required = *index + 2;
                    if panel.ready() && panel.participating() == count && required <= count {
                        panel.plan.quorum = (required < count).then_some(required);
                    }
                });
            })),
        );
        line.child(
            SMALL.apply(div()).text_color(cx.theme().muted).child(
                "Only stores with each label or type count. A single source is an addition.",
            ),
        )
        .into_any_element()
    }

    fn stores(&self, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let mut list = column().child(SectionCaption::new("Databases").rule());
        let Some(stores) = &self.preview else {
            return list.into_any_element();
        };
        for (i, store) in stores.iter().enumerate() {
            let survey = store.survey();
            let version = survey.and_then(|s| s.ontology.as_ref()).map_or_else(
                || "No ontology".to_owned(),
                relatitor_core::fleet::context::version_label,
            );
            let nodes = survey.map_or_else(
                || "Unknown size".to_owned(),
                |s| format!("{} nodes", s.nodes),
            );
            let source = store.store();
            let mut entry = column()
                .debug_selector(move || format!("compose-store-{i}"))
                .child(
                    row()
                        .child(HEADING.text(source_label(i, &source.name)))
                        .child(Pill::new(("compose-version", i), version))
                        .child(SMALL.apply(div()).text_color(theme.muted).child(nodes)),
                )
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child(source.path.display().to_string()),
                );
            if let Some(exclusion) = store.exclusion() {
                entry = entry.child(
                    div()
                        .debug_selector(move || format!("compose-exclusion-{i}"))
                        .text_color(theme.warn)
                        .child(exclusion.reason()),
                );
            }
            if matches!(store.exclusion(), Some(Exclusion::OverCap { .. }))
                || (store.exclusion().is_none() && !self.plan.sources[i].labels.is_empty())
            {
                entry = entry.child(self.label_picker(i, store, cx));
                if survey.is_some_and(|s| s.labels_cut) {
                    entry = entry.child(SMALL.text(format!(
                        "Only the first {} labels are shown.",
                        compose::MAX_LABELS
                    )));
                }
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
            .children(
                store
                    .survey()
                    .into_iter()
                    .flat_map(|s| &s.labels)
                    .enumerate()
                    .map(|(j, label)| {
                        let on = chosen.contains(label);
                        let label = label.clone();
                        div()
                            .debug_selector(move || format!("compose-label-{i}-{j}"))
                            .child(
                                Pill::new(
                                    ("compose-label", i * compose::MAX_LABELS + j),
                                    label.clone(),
                                )
                                .disabled(self.busy.is_some())
                                .tone(if on {
                                    PillTone::Accent
                                } else {
                                    PillTone::Neutral
                                })
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        s.change_compose(cx, |p| p.toggle_label(i, label.clone()))
                                    },
                                )),
                            )
                    }),
            )
            .into_any_element()
    }

    fn semantic(&self, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let busy = self.busy.is_some();
        let ready = self.ready() && self.participating() >= 2;
        let mut section = column()
            .debug_selector(|| "compose-semantic".into())
            .child(SectionCaption::new("Semantic matches").rule())
            .child(SMALL.apply(div()).text_color(theme.muted).child(format!(
                "Keys and names match on this device. {} reviewed matches will be checked.",
                self.plan.matches.len()
            )));
        if self.client.is_none() {
            return section
                .child(
                    div()
                        .debug_selector(|| "compose-no-secrets".into())
                        .text_color(theme.warn)
                        .child("Semantic matches need the system's secret store, which is not available."),
                )
                .into_any_element();
        }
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
                let what = format!(
                    "Nothing has been sent. Sending goes to OpenAI ({}), one request for each of these {} texts.",
                    disclosure.model,
                    disclosure.texts.len()
                );
                section = section
                    .child(
                        div()
                            .debug_selector(|| "compose-disclosure".into())
                            .child(what),
                    )
                    .children(disclosure.texts.iter().map(|t| {
                        SMALL.text(format!(
                            "{} · {} · {}",
                            self.store_label(&t.letter),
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
                            .child(
                                Button::new("compose-withdraw", "Cancel")
                                    .disabled(busy)
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.change_compose(cx, |p| p.semantic = Semantic::NotReviewed)
                                    })),
                            ),
                    );
            }
            Semantic::Suggested(list) => {
                section = section
                    .child(
                        row()
                            .child(SMALL.text("Accept all at or above"))
                            .when(!busy, |d| {
                                d.child(div().w(px(80.)).child(self.threshold.clone()))
                            })
                            .when(busy, |d| {
                                d.child(SMALL.text(self.threshold.read(cx).text().to_owned()))
                            })
                            .child(
                                div()
                                    .debug_selector(|| "compose-accept-above".into())
                                    .child(
                                        Button::new("compose-accept-above", "Accept all")
                                            .disabled(busy)
                                            .on_click(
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
                                self.store_label(&s.left.letter),
                                s.left.text,
                                self.store_label(&s.right.letter),
                                s.right.text,
                                s.score
                            )))
                            .child(
                                Button::new(
                                    ("compose-accept", i),
                                    if accepted { "Accepted" } else { "Accept" },
                                )
                                .disabled(busy || accepted)
                                .on_click(cx.listener(move |s, _, _, cx| s.accept_match(i, cx))),
                            )
                    }));
            }
        }
        section.into_any_element()
    }
}
