//! Fleet controls, per-store setup and the separate embedding consent screen.
use super::*;

pub(super) fn control(
    shell: &Entity<Shell>,
    selector: impl Into<String>,
    label: impl Into<gpui::SharedString>,
    disabled: bool,
    action: impl Fn(&mut Shell, &mut Context<Shell>) + 'static,
) -> Div {
    button(
        shell,
        selector,
        |id| Button::new(id, label).disabled(disabled),
        move |s, _, cx| action(s, cx),
    )
}

pub(super) fn button(
    shell: &Entity<Shell>,
    selector: impl Into<String>,
    build: impl FnOnce(gpui::ElementId) -> Button,
    action: impl Fn(&mut Shell, &mut gpui::Window, &mut Context<Shell>) + 'static,
) -> Div {
    let name = selector.into();
    let id = gpui::ElementId::Name(name.clone().into());
    let weak = shell.downgrade();
    div()
        .debug_selector(move || name)
        .child(build(id).on_click(move |_, window, cx| {
            weak.update(cx, |s, cx| {
                action(s, window, cx);
                cx.notify();
            })
            .ok();
        }))
}

pub(super) fn back(shell: &Entity<Shell>) -> Div {
    control(
        shell,
        "fleet-results-back",
        "Back to results",
        false,
        |s, _| {
            if let Some(tab) = s.fleet.investigation_mut() {
                tab.page = Page::Results;
            }
        },
    )
}

impl Investigation {
    pub(super) fn database_at(&self, id: &Arc<()>, i: usize) -> Option<&Database> {
        if !Arc::ptr_eq(id, &self.results_id) {
            return None;
        }
        self.run.as_ref()?.databases().get(i)
    }
    pub(super) fn result_at(&self, id: &Arc<()>, i: usize) -> Option<(usize, usize, &Hit)> {
        let &(db, h) = self.entries.get(i)?;
        let hit = self.database_at(id, db)?.report.as_ref()?.hits.get(h)?;
        Some((db, h, hit))
    }

    pub(in crate::shell::home) fn render(&self, _: &Shell, cx: &mut Context<Shell>) -> AnyElement {
        let shell = cx.entity();
        let body = column()
            .flex_1()
            .min_h_0()
            .when_some(self.notice.clone(), |d, notice| {
                d.child(
                    div()
                        .debug_selector(|| "fleet-search-notice".into())
                        .text_color(cx.theme().warn)
                        .child(notice),
                )
            });
        match &self.page {
            Page::Retrievals(review) => {
                return body
                    .child(review.render(self, &shell, cx))
                    .into_any_element();
            }
            Page::Impact(review) => {
                return body
                    .child(review.render(self, &shell, cx))
                    .into_any_element();
            }
            Page::Mapping(panel) => return body.child(panel.clone()).into_any_element(),
            Page::Meaning(panel) => return body.child(panel.clone()).into_any_element(),
            Page::Consent(p) => return body.child(review(p, cx)).into_any_element(),
            Page::Clarification(form) => {
                return body.child(form.render(&shell, cx)).into_any_element();
            }
            Page::Compare => return body.child(self.comparison(&shell)).into_any_element(),
            Page::Handoff => {
                return body
                    .child(self.handoff.render(&shell, cx))
                    .into_any_element();
            }
            Page::Results => {}
        }
        let bar = row()
            .child(control(
                &shell,
                "fleet-search-back",
                "Back to Fleet",
                false,
                |s, _| {
                    s.fleet.tool = None;
                },
            ))
            .child(HEADING.text(format!("Search contexts · {}", self.rows.len())))
            .child(div().flex_1())
            .when(self.busy(), |d| {
                d.child(if self.job.is_some() {
                    "Checking…"
                } else {
                    "Searching…"
                })
                .child(control(
                    &shell,
                    "fleet-search-stop",
                    "Stop",
                    false,
                    Shell::stop_search,
                ))
            })
            .when(!self.handoff.draft.items().is_empty(), |d| {
                d.child(self.handoff.review_button(&shell))
            })
            .when(!self.selected.is_empty(), |d| {
                d.child(control(
                    &shell,
                    "fleet-search-compare",
                    format!("Compare · {}", self.selected.len()),
                    self.busy(),
                    |s, _| {
                        if let Some(tab) = s.fleet.investigation_mut() {
                            tab.page = Page::Compare;
                        }
                    },
                ))
            });
        let search = row()
            .child(
                div()
                    .debug_selector(|| "fleet-search-text".into())
                    .min_w(px(160.))
                    .flex_1()
                    .child(self.query.clone()),
            )
            .child(
                div().debug_selector(|| "fleet-search-local".into()).child(
                    Button::new("fleet-search-local", "Search locally")
                        .kind(ButtonKind::Primary)
                        .disabled(self.stale)
                        .on_click(cx.listener(|s, _, _, cx| s.search_locally(cx))),
                ),
            )
            .child(control(
                &shell,
                "fleet-search-review",
                "Review search by meaning…",
                self.stale,
                Shell::review_meaning,
            ));
        let body = body.child(bar).child(search);
        if self.run.is_none() {
            return body.child("Review these databases. Search locally reads text and graph connections in read-only snapshots. Review search by meaning checks readiness locally before you decide whether to send your text.")
                .child(context::target_list(&self.rows, cx)).into_any_element();
        }
        let results_id = self.results_id.clone();
        let scope = shell.downgrade();
        let results = VirtualList::new("fleet-search-results", &self.list, move |i, _, cx| {
            let Some(shell) = scope.upgrade() else {
                return div().into_any_element();
            };
            let Some(tab) = shell.read(cx).fleet.investigation() else {
                return div().into_any_element();
            };
            let Some((db, h, hit)) = tab.result_at(&results_id, i) else {
                return div().into_any_element();
            };
            tab.passage(db, h, hit, &shell, cx).into_any_element()
        });
        let results_id = self.results_id.clone();
        let scope = shell.downgrade();
        let coverage = VirtualList::new(
            "fleet-search-coverage",
            &self.coverage_list,
            move |i, _, cx| {
                let Some(shell) = scope.upgrade() else {
                    return div().into_any_element();
                };
                let Some(tab) = shell.read(cx).fleet.investigation() else {
                    return div().into_any_element();
                };
                let Some(database) = tab.database_at(&results_id, i) else {
                    return div().into_any_element();
                };
                tab.coverage(i, database, &shell, cx).into_any_element()
            },
        );
        let passages = column()
            .flex_1()
            .min_h_0()
            .debug_selector(|| "fleet-passages".into())
            .when(self.entries.is_empty() && !self.busy(), |d| {
                d.child("No matching passages. Check coverage for limits and skipped databases.")
            })
            .child(results);
        body.child(SMALL.apply(div()).text_color(cx.theme().muted)
            .child(format!("Results for “{}” · Select records to compare or cite. Each database has its own snapshot.", self.text)))
            .child(div().flex().flex_1().min_h_0().gap_2()
                .child(passages)
                .child(div().w(px(392.)).flex_none().child(coverage)))
            .into_any_element()
    }
}

fn review(proposal: &Proposal, cx: &mut Context<Shell>) -> Div {
    let models = proposal.plan().models();
    let shell = cx.entity();
    let mut body = column()
            .child(HEADING.text("Review search by meaning"))
            .child(div().debug_selector(|| "fleet-search-disclosure".into()).child(format!(
                "OpenAI · {} embedding requests · {}. Each model receives the exact text below once. Charges may apply. Database records, vectors and matches stay on this device.",
                models.len(), models.join(", "))))
            .child(div().debug_selector(|| "fleet-search-submission".into()).p_2().bg(cx.theme().deep).child(proposal.text().to_owned()));
    for (i, db) in proposal.plan().databases().iter().enumerate() {
        let mut item = column()
            .border_t_1()
            .border_color(cx.theme().line)
            .pt_2()
            .child(db.row.context_name())
            .child(SMALL.text(db.row.path.display().to_string()));
        match &db.result {
            Err(issue) => item = item.child(issue.reason().to_owned()),
            Ok(report) => {
                for index in &report.indexes {
                    item = item.child(results::index_summary(index));
                }
            }
        }
        body = body.child(item.child(control(
            &shell,
            format!("fleet-review-setup-{i}"),
            "Set up search by meaning",
            false,
            move |s, cx| s.meaning_setup(i, cx),
        )));
    }
    let bar = row().child(back(&shell)).child(div().flex_1());
    let bar = if models.is_empty() {
        bar.child("No compatible indexes ready. No text will be sent.")
    } else {
        bar.child(
            div().debug_selector(|| "fleet-search-send".into()).child(
                Button::new("fleet-search-send", "Send to OpenAI and search")
                    .kind(ButtonKind::Primary)
                    .on_click(cx.listener(|s, _, _, cx| s.approve_meaning(cx))),
            ),
        )
    };
    column()
        .min_h_0()
        .flex_1()
        .child(
            div()
                .id("fleet-review-models")
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .child(body),
        )
        .child(bar)
}

impl Shell {
    pub(super) fn mapping_setup(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        let Some(db) = tab.run.as_ref().and_then(|r| r.databases().get(i)) else {
            return;
        };
        let Some(report) = db.report.as_ref().and_then(|r| r.mapping.as_ref().ok()) else {
            return;
        };
        let settings = self.persist.store.clone();
        let panel = cx.new(|cx| {
            setup::mapping::MappingSetup::new(db.row.clone(), (**report).clone(), settings, cx)
        });
        cx.subscribe(&panel, |s, panel, e: &setup::Event, cx| {
            if matches!(s.fleet.investigation().map(|tab| &tab.page), Some(Page::Mapping(active)) if active == &panel) {
                s.finish_setup(e, cx);
            }
        }).detach();
        tab.page = Page::Mapping(panel);
    }

    pub(super) fn meaning_setup(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        let db = if let Page::Consent(p) = &tab.page {
            p.plan().databases()[i].clone()
        } else {
            let Some(db) = tab.run.as_ref().and_then(|r| r.databases().get(i)) else {
                return;
            };
            let Some(report) = &db.report else { return };
            meaning::Database {
                row: db.row.clone(),
                result: report.meaning.clone().map(|indexes| meaning::Report {
                    origin: report.origin.clone(),
                    indexes,
                }),
            }
        };
        let panel = cx.new(|_| setup::meaning::MeaningSetup::new(db, self.persist.store.clone()));
        cx.subscribe(&panel, |s, panel, e: &setup::Event, cx| {
            if matches!(s.fleet.investigation().map(|tab| &tab.page), Some(Page::Meaning(active)) if active == &panel) {
                s.finish_setup(e, cx);
            }
        }).detach();
        tab.page = Page::Meaning(panel);
    }

    fn finish_setup(&mut self, event: &setup::Event, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        tab.page = Page::Results;
        match event {
            setup::Event::Confirmed(key, mapping) => {
                tab.overrides.insert(key.clone(), mapping.clone());
                tab.notice = Some(
                    "Mapping choice ready. Search again to apply it to a fresh snapshot.".into(),
                );
            }
            setup::Event::Rerun(key) => {
                if tab.rows.iter().any(|row| &row.identity() == key) {
                    self.review_meaning(cx);
                } else {
                    tab.notice = Some("The setup database is no longer selected.".into());
                }
            }
            setup::Event::Cancel => {}
        }
        cx.notify();
    }
}
