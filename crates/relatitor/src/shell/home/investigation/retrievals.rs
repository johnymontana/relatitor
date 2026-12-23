//! Optional local retrieval mapping, scoped to one result database.
//! Nothing is read until the reviewer confirms the event shape.
use super::{
    view::{button, control},
    *,
};
use gpui::{Focusable, Window};
use relatitor_core::fleet::retrievals::{
    self, Coverage, Mapping as EventMapping, Report as Recordings,
};

actions!(fleet, [CheckRetrievals]);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<CheckRetrievals>(
        "fleet.check_retrievals",
        "Check recorded retrievals",
        ActionScope::Fleet,
        MapsTo::Relate("relate query --read-only"),
    ))
}

const FIELDS: [&str; 4] = [
    "Event label",
    "Run ID property",
    "Timestamp property",
    "Link to record",
];
const PER_PAGE: usize = 4;

pub(super) struct Review {
    pub(super) pick: Pick,
    inputs: [Entity<TextInput>; 4],
    pub(super) filter: Entity<TextInput>,
    _watch: Subscription,
    report: Option<Recordings>,
    show_query: bool,
    offset: usize,
}

impl Shell {
    pub(super) fn review_retrievals(
        &mut self,
        pick: Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if !matches!(tab.page, Page::Results)
            || tab.busy()
            || tab.stale
            || tab.unavailable.contains_key(&pick.db)
        {
            return;
        }
        if !pick.reference(tab).is_ok_and(|r| !r.key().is_empty()) {
            tab.notice = Some("Retrievals need a record with a unique stored ID.".into());
            return;
        }
        let m = tab
            .retrieval_mappings
            .get(&pick.db)
            .cloned()
            .unwrap_or_default();
        let values = [m.event, m.run, m.timestamp, m.link];
        let inputs = std::array::from_fn(|i| {
            cx.new(|cx| {
                TextInput::new(cx)
                    .placeholder(FIELDS[i])
                    .text_value(&values[i])
            })
        });
        let filter = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Filter by run ID")
                .clearable(true)
        });
        let watch = cx.subscribe(&filter, |s, _, _: &InputEvent, cx| {
            if let Some(review) = s.retrieval_review() {
                review.offset = 0;
                cx.notify();
            }
        });
        window.focus(&inputs[0].focus_handle(cx), cx);
        tab.page = Page::Retrievals(Box::new(Review {
            pick,
            inputs,
            filter,
            _watch: watch,
            report: None,
            show_query: false,
            offset: 0,
        }));
        tab.notice = None;
    }

    fn retrieval_review(&mut self) -> Option<&mut Review> {
        match &mut self.fleet.investigation_mut()?.page {
            Page::Retrievals(review) => Some(review),
            _ => None,
        }
    }

    pub(super) fn check_retrievals(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        let Page::Retrievals(review) = &tab.page else {
            return;
        };
        let pick = review.pick;
        if tab.busy()
            || tab.stale
            || tab.unavailable.contains_key(&pick.db)
            || review.report.is_some()
        {
            return;
        }
        let Some(db) = tab.run.as_ref().and_then(|r| r.databases().get(pick.db)) else {
            return;
        };
        let Ok(target) = pick.reference(tab) else {
            return;
        };
        let [event, run, timestamp, link] = review
            .inputs
            .each_ref()
            .map(|input| input.read(cx).text().trim().to_owned());
        let mapping = EventMapping {
            event,
            run,
            timestamp,
            link,
        };
        if let Err(message) = mapping.validate() {
            tab.notice = Some(message.into());
            cx.notify();
            return;
        }
        let row = db.row.clone();
        let token = CancelToken::new();
        let path = self.persist.store.as_ref().map(|s| s.store_path());
        tab.job = Some(Check::Local(token.clone()));
        tab.notice = None;
        let stop = token.clone();
        let pending = cx.background_spawn(async move {
            retrievals::read(&row, target, mapping, path.as_deref(), &stop)
        });
        cx.spawn(async move |this, cx| {
            let result = pending.await;
            this.update(cx, |s, cx| {
                if token.is_cancelled() || !showing(&s.route) {
                    return;
                }
                s.fleet.check_investigation_selection(false, cx);
                if token.is_cancelled() {
                    return;
                }
                let Some(tab) = s.fleet.investigation_mut() else {
                    return;
                };
                tab.job = None;
                cx.notify();
                if let Page::Retrievals(review) = &mut tab.page
                    && review.pick == pick
                    && !tab.stale
                    && !tab.unavailable.contains_key(&pick.db)
                {
                    match result {
                        Ok(report) => {
                            tab.retrieval_mappings
                                .insert(pick.db, report.mapping.clone());
                            review.report = Some(report);
                        }
                        Err(message) => tab.notice = Some(message.into()),
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn show_retrieval(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(review) = self.retrieval_review() else {
            return;
        };
        let Some(report) = &review.report else { return };
        let Some(event) = report.events.get(i) else {
            return;
        };
        let pick = review.pick;
        let selected = (event.clone(), report.mapping.clone());
        self.open_bound_record(pick, false, Some(selected), cx);
    }
}

fn line(id: &'static str, text: String) -> impl IntoElement {
    SMALL
        .apply(div().id(id))
        .role(gpui::Role::Label)
        .aria_label(text.clone())
        .child(text)
}

impl Review {
    pub(super) fn render(&self, tab: &Investigation, shell: &Entity<Shell>, cx: &App) -> Div {
        let selected = self.pick.record(tab).title();
        let source = &tab.run.as_ref().unwrap().databases()[self.pick.db].row;
        let header = row()
            .child(button(
                shell,
                "fleet-retrieval-back",
                |id| Button::new(id, "Back to results"),
                |s, window, cx| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        tab.cancel_check();
                        tab.page = Page::Results;
                        tab.notice = None;
                        window.focus(&tab.query.focus_handle(cx), cx);
                    }
                },
            ))
            .child(HEADING.text("Recorded retrievals"))
            .child(div().flex_1())
            .when(self.report.is_some(), |d| {
                d.child(button(
                    shell,
                    "fleet-retrieval-edit",
                    |id| Button::new(id, "Edit mapping").disabled(tab.busy()),
                    |s, window, cx| {
                        if let Some(review) = s.retrieval_review() {
                            review.report = None;
                            review.show_query = false;
                            review.offset = 0;
                            review.filter.update(cx, |input, cx| input.set_text("", cx));
                            window.focus(&review.inputs[0].focus_handle(cx), cx);
                        }
                    },
                ))
            });
        let source = format!(
            "{} · {} · {}",
            source.context_name(),
            selected,
            source.path.display()
        );
        let panel = column()
            .flex_1()
            .min_h_0()
            .debug_selector(|| "fleet-retrieval-panel".into())
            .child(header)
            .child(line("source", source))
            .child(line(
                "meaning",
                "A recorded retrieval cannot establish that an agent followed the decision.".into(),
            ));
        let content = if let Some(report) = &self.report {
            self.results(report, &selected, tab.busy(), shell, cx)
        } else if tab.busy() {
            column().child("Checking the source and reading local retrieval events…")
        } else {
            let mut fields = row();
            for (i, input) in self.inputs.iter().enumerate() {
                fields = fields.child(
                    column()
                        .min_w(px(145.))
                        .flex_1()
                        .child(SMALL.text(FIELDS[i]))
                        .child(
                            div()
                                .debug_selector(move || format!("fleet-retrieval-field-{i}"))
                                .child(input.clone()),
                        ),
                );
            }
            let check = button(
                shell,
                "fleet-retrieval-check",
                |id| Button::new(id, "Check recorded retrievals").kind(ButtonKind::Primary),
                |s, _, cx| s.check_retrievals(cx),
            );
            let note = "Optional mapping for this search only. Confirm the event label, its two properties and the outgoing retrieval link to this record. Leave unmapped if the store records only citations.";
            column().child(note).child(fields).child(row().child(check))
        };
        panel.child(
            column()
                .id("fleet-retrieval-scroll")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .child(content),
        )
    }

    fn results(
        &self,
        report: &Recordings,
        target: &str,
        busy: bool,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> Div {
        let state = match report.coverage {
            Coverage::Unobserved => {
                "Retrieval instrumentation not observed. Check the mapping and event coverage."
                    .into()
            }
            Coverage::Partial if report.probe.is_some() => {
                "Incomplete read · Could not verify the retrieval mapping.".into()
            }
            Coverage::Partial => format!(
                "Incomplete read · {} events shown · {} incomplete records{}",
                report.events.len(),
                report.invalid,
                if report.capped {
                    " · Link limit reached"
                } else {
                    ""
                }
            ),
            Coverage::Complete if report.events.is_empty() => {
                "No recorded retrievals for this record.".into()
            }
            Coverage::Complete => format!("Recorded events · {}", report.events.len()),
        };
        let query = control(
            shell,
            "fleet-retrieval-query",
            if self.show_query {
                "Hide query"
            } else {
                "Show query"
            },
            false,
            |s, _| {
                if let Some(review) = s.retrieval_review() {
                    review.show_query = !review.show_query;
                }
            },
        );
        let mapping = &report.mapping;
        let mut body = column()
            .child(line(
                "mapping",
                format!(
                    "{} · Run ID from {} · Time from {} · Outgoing link {}",
                    mapping.event, mapping.run, mapping.timestamp, mapping.link
                ),
            ))
            .child(
                row()
                    .child(line("coverage", state))
                    .child(div().flex_1())
                    .child(query),
            );
        if self.show_query {
            body = body.child(line(
                "query",
                format!("{} · $target = {}", report.query, report.target),
            ));
            if let Some(probe) = &report.probe {
                body = body.child(line("probe", format!("Instrumentation check · {probe}")));
            }
        }
        if report.events.is_empty() {
            return body;
        }
        let needle = self.filter.read(cx).text().trim().to_lowercase();
        let matches: Vec<_> = report
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| e.run.to_lowercase().contains(&needle))
            .collect();
        let count = matches.len();
        let mut bar = row().child(
            div()
                .flex_1()
                .debug_selector(|| "fleet-retrieval-filter".into())
                .child(self.filter.clone()),
        );
        if count > PER_PAGE {
            bar = bar
                .child(control(
                    shell,
                    "fleet-retrieval-prev",
                    "Previous",
                    self.offset == 0,
                    |s, _| {
                        if let Some(review) = s.retrieval_review() {
                            review.offset = review.offset.saturating_sub(PER_PAGE);
                        }
                    },
                ))
                .child(format!(
                    "{}–{} of {count}",
                    self.offset + 1,
                    (self.offset + PER_PAGE).min(count)
                ))
                .child(control(
                    shell,
                    "fleet-retrieval-next",
                    "Next",
                    self.offset + PER_PAGE >= count,
                    |s, _| {
                        if let Some(review) = s.retrieval_review() {
                            review.offset += PER_PAGE;
                        }
                    },
                ));
        }
        body = body.child(bar);
        if count == 0 {
            return body.child(line(
                "no-match",
                "No displayed run IDs match this filter.".into(),
            ));
        }
        for (i, event) in matches.into_iter().skip(self.offset).take(PER_PAGE) {
            body = body.child(
                column()
                    .id(("retrieval", i))
                    .border_t_1()
                    .border_color(cx.theme().line)
                    .pt_2()
                    .child(
                        row()
                            .child(line(
                                "run",
                                format!("Run {} · {}", event.run_label(), event.timestamp),
                            ))
                            .child(div().flex_1())
                            .child(button(
                                shell,
                                format!("fleet-retrieval-graph-{i}"),
                                |id| {
                                    Button::new(id, "Open in graph")
                                        .aria_label(format!(
                                            "Open retrieval #{} for run {} in graph",
                                            event.event_id(),
                                            event.run_label()
                                        ))
                                        .disabled(busy)
                                },
                                move |s, _, cx| s.show_retrieval(i, cx),
                            )),
                    )
                    .child(line("path", event.path(&report.mapping, target))),
            );
        }
        body
    }
}
