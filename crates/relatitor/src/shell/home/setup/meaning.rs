use super::*;
use crate::services::AppSecrets;
use relatitor_core::{
    explore::meaning::MODELS,
    fleet::{
        Registry, Sources,
        meaning::{self, Database, Issue, State},
    },
    session::CancelToken,
    settings::SettingsStore,
};

pub(in crate::shell::home) struct MeaningSetup {
    db: Database,
    settings: Option<SettingsStore>,
    ready: Vec<&'static str>,
    chosen: Option<&'static str>,
    job: Option<CancelToken>,
    notice: Option<String>,
}

impl EventEmitter<Event> for MeaningSetup {}

impl Drop for MeaningSetup {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.cancel();
        }
    }
}

fn problem(issue: &Issue, cx: &App) -> Div {
    column()
        .debug_selector(|| "fleet-meaning-issue".into())
        .child(
            div()
                .text_color(cx.theme().warn)
                .child(issue.reason().to_owned()),
        )
        .child(issue.remedy().to_owned())
}

impl MeaningSetup {
    /// Show the existing local coverage without opening a reader on entry.
    pub(in crate::shell::home) fn new(db: Database, settings: Option<SettingsStore>) -> Self {
        Self {
            db,
            settings,
            ready: vec![],
            chosen: None,
            job: None,
            notice: None,
        }
    }

    fn recheck(&mut self, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        let row = self.db.row.clone();
        let settings = self.settings.clone();
        let secrets = cx
            .try_global::<AppSecrets>()
            .cloned()
            .unwrap_or_else(AppSecrets::memory);
        let save = self
            .chosen
            .zip(self.db.result.as_ref().ok())
            .map(|(name, report)| (name, report.clone()));
        let cancel = CancelToken::new();
        self.job = Some(cancel.clone());
        self.ready.clear();
        self.notice = None;
        let check = cx.background_spawn(async move {
            let snapshot = Registry::default().scan(&Sources {
                recents: vec![row.path.clone()],
                settings_path: settings.as_ref().map(SettingsStore::store_path),
                ..Default::default()
            });
            let fresh = snapshot
                .rows
                .first()
                .filter(|r| r.same_store(&row))
                .ok_or("Database changed or missing. Select it again in Fleet.".to_owned())?;
            if let Some((name, report)) = save {
                let store = settings
                    .as_ref()
                    .ok_or("Settings unavailable. Cannot remember this model.")?;
                report
                    .remember(store, name)
                    .map_err(|issue| format!("{} · {}", issue.reason(), issue.remedy()))?;
                store
                    .flush()
                    .map_err(|_| "Could not save the model. Check Settings.")?;
            }
            let plan = meaning::check(
                std::slice::from_ref(fresh),
                settings.as_ref(),
                secrets.secrets.as_ref(),
                &cancel,
            );
            Ok::<_, String>((plan.databases()[0].result.clone(), plan.models()))
        });
        cx.spawn(async move |this, cx| {
            let result = check.await;
            this.update(cx, |s, cx| {
                s.job = None;
                match result {
                    Ok((report, models)) => {
                        s.ready = models;
                        s.db.result = report;
                        s.chosen = None;
                    }
                    Err(message) => s.notice = Some(message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn models(&self, cx: &mut Context<Self>) -> Div {
        let mut choices = row();
        for (i, name) in MODELS.into_iter().enumerate() {
            choices = choices.child(
                div()
                    .debug_selector(move || format!("fleet-model-{i}"))
                    .child(
                        Button::new(("fleet-model", i), name)
                            .kind(if self.chosen == Some(name) {
                                ButtonKind::Primary
                            } else {
                                ButtonKind::Default
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.chosen = (s.chosen != Some(name)).then_some(name);
                                s.notice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        column()
            .child("Which OpenAI model produced these vectors? Check the original model with the owner. The dimension alone cannot identify it.")
            .child("Remembering a model saves a local fallback for every index without a declaration in this database. Choose it only if they used the same model.")
            .child(choices)
            .when_some(self.chosen, |d, name| d.child(format!("Confirm original model · {name}")))
    }
}

impl Render for MeaningSetup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = panel(
            "Set up search by meaning",
            &self.db.row,
            self.job.is_some() && self.chosen.is_some(),
            cx,
        );
        if self.job.is_some() {
            return panel.child("Checking local indexes and key availability…");
        }
        let mut guide = column()
            .child(div().debug_selector(|| "fleet-meaning-sharing".into())
                .child("Setup stays local. After review, a search sends only your typed text and model ID to OpenAI once per distinct model. Charges may apply. Records, vectors and matches stay here."))
            .child("Fleet never creates indexes or embeds stored records. Ask the owner to add a missing embedding property, prepare vectors and create the matching index in a separate write. Preparing embeddings may send stored text to a provider.");
        match &self.db.result {
            Err(issue) => guide = guide.child(problem(issue, cx)),
            Ok(report) => {
                for (i, index) in report.indexes.iter().enumerate() {
                    let mut item = column()
                        .debug_selector(move || format!("fleet-index-{i}"))
                        .pt_2()
                        .border_t_1()
                        .border_color(cx.theme().line)
                        .child(HEADING.text(index.choice.title()));
                    if let Some(target) = &index.target {
                        let model = index.model().unwrap_or("Model unknown");
                        item = item.child(format!("{model} · {} dimensions", target.dimension));
                    }
                    item = match &index.state {
                        State::Ready => item.child("Ready at last check"),
                        State::Complete(_) => item.child("Search complete. Recheck to run again."),
                        State::Unavailable(issue) => item.child(problem(issue, cx)),
                    };
                    guide = guide.child(item);
                }
                if report.indexes.iter().any(meaning::Index::can_choose_model) {
                    guide = guide.child(self.models(cx));
                }
            }
        }
        let ready = self.chosen.is_none() && !self.ready.is_empty();
        if ready {
            guide = guide.child(
                div()
                    .debug_selector(|| "fleet-meaning-models".into())
                    .child(format!(
                        "OpenAI requests for this database · {} · {}",
                        self.ready.len(),
                        self.ready.join(", ")
                    )),
            );
        }
        panel
            .child(body(cx).child(guide))
            .when_some(self.notice.clone(), |d, message| {
                d.child(div().text_color(cx.theme().warn).child(message))
            })
            .child(
                row()
                    .child(
                        div()
                            .debug_selector(|| "fleet-meaning-recheck".into())
                            .child(
                                Button::new(
                                    "fleet-meaning-recheck",
                                    if self.chosen.is_some() {
                                        "Remember and recheck"
                                    } else {
                                        "Recheck locally"
                                    },
                                )
                                .on_click(cx.listener(|s, _, _, cx| s.recheck(cx))),
                            ),
                    )
                    .when(ready, |d| {
                        d.child(
                            div().debug_selector(|| "fleet-meaning-rerun".into()).child(
                                Button::new("fleet-meaning-rerun", "Review new search…")
                                    .kind(ButtonKind::Primary)
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        cx.emit(Event::Rerun(s.db.row.identity()))
                                    })),
                            ),
                        )
                    }),
            )
    }
}
