use super::*;
use crate::ui::{
    pill::{Pill, PillTone},
    section_caption::SectionCaption,
};
use relatitor_core::{
    explore::lines::{CandidatePath, PathStep},
    fleet::evidence::{Field, MAX_STEPS, Report, Step},
    settings::{FleetEdit, SettingsStore},
};

pub(in crate::shell::home) struct MappingSetup {
    target: Row,
    report: Report,
    settings: Option<SettingsStore>,
    saved: Option<Mapping>,
    claim: Option<Field>,
    steps: Vec<Step>,
    busy: bool,
    notice: Option<String>,
}

impl EventEmitter<Event> for MappingSetup {}

impl MappingSetup {
    /// Pass the fresh evidence report for this target's requested snapshot.
    pub(in crate::shell::home) fn new(
        target: Row,
        report: Report,
        settings: Option<SettingsStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut panel = Self {
            target,
            report,
            settings,
            saved: None,
            claim: None,
            steps: vec![],
            busy: false,
            notice: None,
        };
        if let Some(first) = panel.report.suggestions.first() {
            panel.claim = Some(first.mapping.claim.clone());
            panel.steps = first.mapping.steps.clone();
        }
        if let Some(store) = panel.settings.clone() {
            panel.busy = true;
            let mut row = panel.target.clone();
            let read = cx.background_spawn(async move {
                let id = row.identity();
                Ok::<_, relatitor_core::settings::SettingsError>(
                    store
                        .fleet_preferences()?
                        .remove(&id)
                        .filter(|p| row.restore_context(&id, &p.context))
                        .and_then(|p| p.mapping),
                )
            });
            cx.spawn(async move |this, cx| {
                let saved = read.await;
                this.update(cx, |s, cx| {
                    s.busy = false;
                    match saved {
                        Ok(Some(mapping)) => {
                            s.claim = Some(mapping.claim.clone());
                            s.steps = mapping.steps.clone();
                            s.saved = Some(mapping);
                        }
                        Ok(None) => {}
                        Err(_) => {
                            s.notice = Some("Could not load saved roles. Check Settings.".into())
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        panel
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(claim) = self.claim.clone() else {
            return;
        };
        let mapping = match self.report.confirm(claim, self.steps.clone()) {
            Ok(mapping) => mapping,
            Err(message) => {
                self.notice = Some(message);
                cx.notify();
                return;
            }
        };
        let Some(store) = self.settings.clone() else {
            self.notice =
                Some("Settings unavailable. Use generic browsing or try again later.".into());
            cx.notify();
            return;
        };
        let id = self.target.identity();
        store.save_fleet_edit(
            &id,
            &self.target.context,
            FleetEdit::Mapping(Some(mapping.clone())),
        );
        self.busy = true;
        self.notice = None;
        let flush = cx.background_spawn(async move { store.flush() });
        cx.spawn(async move |this, cx| {
            let result = flush.await;
            this.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(()) => cx.emit(Event::Confirmed(id, Some(mapping))),
                    Err(_) => {
                        s.notice = Some("Could not save this mapping. Check Settings.".into())
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn suggestions(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let mut section = column()
            .child(SectionCaption::new("Stored ontology and observed schema"))
            .children(
                self.report
                    .gaps
                    .iter()
                    .cloned()
                    .map(|gap| SMALL.apply(div()).text_color(theme.warn).child(gap)),
            );
        for (i, suggestion) in self.report.suggestions.iter().enumerate() {
            let mapping = &suggestion.mapping;
            section = section
                .child(
                    row()
                        .child(
                            div()
                                .debug_selector(move || format!("fleet-suggestion-{i}"))
                                .child(
                                    Button::new(("fleet-suggestion", i), "Use suggestion")
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            let mapping = &s.report.suggestions[i].mapping;
                                            s.claim = Some(mapping.claim.clone());
                                            s.steps = mapping.steps.clone();
                                            s.notice = None;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(path(&mapping.claim, &mapping.steps)),
                )
                .children(suggestion.reasons.iter().enumerate().map(|(j, reason)| {
                    SMALL
                        .apply(div())
                        .debug_selector(move || format!("fleet-reason-{i}-{j}"))
                        .child(reason.clone())
                }));
        }
        section
    }

    fn choices(&self, cx: &mut Context<Self>) -> Div {
        let mut claims = row();
        for (i, field) in self.report.fields.iter().enumerate() {
            let tone = if self.claim.as_ref() == Some(field) {
                PillTone::Accent
            } else {
                PillTone::Neutral
            };
            claims = claims.child(
                div()
                    .debug_selector(move || format!("fleet-claim-{i}"))
                    .child(
                        Pill::new(("fleet-claim", i), name(field))
                            .tone(tone)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let field = s.report.fields[i].clone();
                                if s.claim.as_ref().is_none_or(|c| c.label != field.label) {
                                    s.steps.clear();
                                }
                                s.claim = Some(field);
                                s.notice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        let section = column()
            .child(SectionCaption::new("Claim or observation text"))
            .child(claims);
        let Some(claim) = &self.claim else {
            return section;
        };
        let mut section = section.child(
            row()
                .child(
                    div()
                        .debug_selector(|| "fleet-source-path".into())
                        .child(path(claim, &self.steps)),
                )
                .when(!self.steps.is_empty(), |d| {
                    d.child(div().debug_selector(|| "fleet-source-remove".into()).child(
                        Button::new("fleet-source-remove", "Remove last link").on_click(
                            cx.listener(|s, _, _, cx| {
                                s.steps.pop();
                                s.notice = None;
                                cx.notify();
                            }),
                        ),
                    ))
                }),
        );
        if self.steps.len() >= MAX_STEPS {
            return section.child(format!("At most {MAX_STEPS} source links."));
        }
        let tail = self.steps.last().map_or(claim, |s| &s.source);
        let mut options = row();
        let mut count = 0usize;
        for p in &self.report.patterns {
            if p.rel_type.eq_ignore_ascii_case("MENTIONS") {
                continue;
            }
            for link in PathStep::from_pattern(p, &tail.label) {
                for source in self.report.fields.iter().filter(|f| f.label == link.to) {
                    let step = Step {
                        rel_type: link.rel_type.clone(),
                        forward: link.forward,
                        source: source.clone(),
                    };
                    let text = path(tail, std::slice::from_ref(&step));
                    let i = count;
                    count += 1;
                    options = options.child(
                        div()
                            .debug_selector(move || format!("fleet-source-{i}"))
                            .child(Pill::new(("fleet-source", i), text).on_click(cx.listener(
                                move |s, _, _, cx| {
                                    s.steps.push(step.clone());
                                    s.notice = None;
                                    cx.notify();
                                },
                            ))),
                    );
                }
            }
        }
        if count > 0 {
            section = section
                .child(SectionCaption::new("Add a source link and text field"))
                .child(options);
        } else {
            section = section.child("No further source links with observed text.");
        }
        section
    }
}

pub(in crate::shell::home) fn name(field: &Field) -> String {
    format!("{}.{}", field.label, field.property)
}

fn path(claim: &Field, steps: &[Step]) -> String {
    CandidatePath {
        from: name(claim),
        steps: steps
            .iter()
            .map(|step| PathStep {
                rel_type: step.rel_type.clone(),
                forward: step.forward,
                to: name(&step.source),
            })
            .collect(),
    }
    .words()
}

impl Render for MappingSetup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = panel("Evidence mapping", &self.target, self.busy, cx);
        if self.busy {
            return panel.child("Updating mapping preferences…");
        }
        let mut buttons = row().child(
            div()
                .debug_selector(|| "fleet-mapping-generic".into())
                .child(
                    Button::new("fleet-mapping-generic", "Browse without mapping").on_click(
                        cx.listener(|s, _, _, cx| {
                            cx.emit(Event::Confirmed(s.target.identity(), None))
                        }),
                    ),
                ),
        );
        if let Some(saved) = &self.saved {
            match self.report.validate(saved) {
                Ok(()) => {
                    buttons =
                        buttons.child(div().debug_selector(|| "fleet-mapping-reuse".into()).child(
                            Button::new("fleet-mapping-reuse", "Reuse saved mapping").on_click(
                                cx.listener(|s, _, _, cx| {
                                    cx.emit(Event::Confirmed(s.target.identity(), s.saved.clone()))
                                }),
                            ),
                        ));
                    panel = panel.child(format!("Saved · {}", path(&saved.claim, &saved.steps)));
                }
                Err(reason) => {
                    panel = panel.child(
                        div()
                            .debug_selector(|| "fleet-mapping-stale".into())
                            .text_color(cx.theme().warn)
                            .child(format!("Saved mapping needs review. {reason}")),
                    );
                }
            }
        }
        panel.child("Confirm and save keeps these roles in local settings for this database. The ontology stays unchanged. Generic browsing keeps your saved mapping.")
            .when_some(self.notice.clone(), |d, message| d.child(div().text_color(cx.theme().warn).child(message)))
            .child(body(cx).child(column().child(self.suggestions(cx)).child(self.choices(cx))))
            .child(buttons.child(div().debug_selector(|| "fleet-mapping-save".into()).child(
                Button::new("fleet-mapping-save", "Confirm and save")
                    .kind(ButtonKind::Primary).disabled(self.claim.is_none())
                    .on_click(cx.listener(|s, _, _, cx| s.save(cx)))
            )))
    }
}
