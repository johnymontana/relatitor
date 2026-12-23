//! Explicit, local review of decision citations. Keep the search and its
//! selection intact, even when a context cannot be read.
use super::*;
use gpui::{FocusHandle, Role, Window};
use relatitor_core::fleet::impact;
use std::rc::Rc;

impl Pick {
    pub(super) fn is_decision(self, tab: &Investigation) -> bool {
        self.record(tab).node.labels.iter().any(|s| s == "Decision")
    }
}

impl Investigation {
    pub(super) fn references_button(&self, pick: Pick, suffix: &str, shell: &Entity<Shell>) -> Div {
        let run = self.results_id.clone();
        view::button(
            shell,
            format!("fleet-references-{suffix}"),
            |id| {
                Button::new(id, "Find references")
                    .disabled(self.busy() || self.stale || self.unavailable.contains_key(&pick.db))
            },
            move |s, window, cx| {
                if s.fleet
                    .investigation()
                    .is_some_and(|t| Arc::ptr_eq(&run, &t.results_id))
                {
                    s.find_references(Some(pick), window, cx);
                }
            },
        )
    }
}

impl Shell {
    pub(super) fn find_references(
        &mut self,
        pick: Option<Pick>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !showing(&self.route) {
            return;
        }
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if tab.busy() || tab.stale || !matches!(tab.page, Page::Results) {
            return;
        }
        let pick = pick.or_else(|| {
            let mut decisions = tab.selected.iter().copied().filter(|p| p.is_decision(tab));
            let first = decisions.next()?;
            decisions.next().is_none().then_some(first)
        });
        let Some(pick) = pick else {
            tab.notice = Some("Select one Decision or use Find references on a decision.".into());
            cx.notify();
            return;
        };
        let Ok(decision) = pick.reference(tab) else {
            tab.notice = Some("The original decision could not be verified.".into());
            cx.notify();
            return;
        };
        // Local search refreshed the Fleet selection before reading. Verify
        // against those snapshots, even if discovery saw an older checkpoint.
        let Some(run) = &tab.run else { return };
        let rows: Vec<_> = run.databases().iter().map(|db| db.row.clone()).collect();
        let withdrawn = tab.unavailable.keys().copied().collect::<Vec<_>>();
        let skipped = withdrawn.len();
        let settings = self.persist.store.as_ref().map(|s| s.store_path());
        let window = window.window_handle();
        self.schedule_search(
            SearchJob::Local {
                work: move |cancel: CancelToken| {
                    impact::find(&decision, &rows, &withdrawn, settings.as_deref(), &cancel)
                        .map(|report| (report, rows))
                },
                finish: move |tab: &mut Investigation,
                              result: Result<(impact::Report, Vec<Row>), String>,
                              cx: &mut Context<Self>| {
                    // Withdrawals are monotonic for a search. A new withdrawal
                    // while reading invalidates the count, even on path reuse.
                    if tab.unavailable.len() != skipped {
                        tab.notice = Some("Selection changed. Find references again.".into());
                        return;
                    }
                    match result {
                        Err(e) => tab.notice = Some(e),
                        Ok((report, rows)) => {
                            let focus = cx.focus_handle();
                            tab.page = Page::Impact(Review::new(
                                report,
                                &rows,
                                pick,
                                skipped,
                                focus.clone(),
                            ));
                            cx.defer(move |cx| {
                                let _ = window.update(cx, |_, window, cx| window.focus(&focus, cx));
                            });
                        }
                    }
                },
            },
            cx,
        );
    }
}

/// The measured list has one row per path, so even an unusually well
/// connected task doesn't put all of its evidence in one oversized row.
pub(super) struct Review {
    source: Pick,
    lines: Rc<Vec<Line>>,
    list: VirtualListState,
    pub(super) focus: FocusHandle,
    skipped: usize,
    summary: String,
    incomplete: bool,
}

enum Line {
    Context(String),
    Task(String),
    Evidence(String),
    Gap(String),
}

impl Review {
    fn new(
        report: impact::Report,
        rows: &[Row],
        pick: Pick,
        skipped: usize,
        focus: FocusHandle,
    ) -> Self {
        let incomplete = report.incomplete();
        let summary = format!(
            "{} active in scope · {} contexts · {}",
            report.active(),
            rows.len(),
            if incomplete {
                "Partial coverage"
            } else {
                "Checked citation paths"
            }
        );
        let source = &rows[pick.db];
        let mut lines = vec![
            Line::Context(report.reference),
            Line::Evidence(source.path.display().to_string()),
        ];
        if report.replacements.is_empty() {
            lines.push(Line::Gap("No confirmed replacement in this source. A status or mention alone cannot establish supersession.".into()));
        }
        lines.extend(report.replacements.into_iter().map(Line::Evidence));
        for group in report.contexts {
            let row = &rows[group.index];
            let count = group.tasks.len();
            let label =
                relatitor_core::fleet::context::source_label(group.index, &row.context_name());
            lines.push(Line::Context(format!(
                "{label} · {count} {}",
                if count == 1 { "task" } else { "tasks" }
            )));
            lines.push(Line::Evidence(row.path.display().to_string()));
            if let Some(issue) = group.issue {
                lines.push(Line::Gap(issue));
            }
            for task in group.tasks {
                lines.push(Line::Task(format!(
                    "{} · {}",
                    task.category.label(),
                    task.title
                )));
                lines.push(Line::Evidence(task.detail));
                lines.extend(task.paths.into_iter().map(Line::Evidence));
            }
        }
        Self {
            source: pick,
            list: VirtualListState::measured(lines.len()),
            lines: Rc::new(lines),
            focus,
            skipped,
            summary,
            incomplete,
        }
    }

    fn can_open(&self, tab: &Investigation) -> bool {
        !tab.busy() && !tab.stale && !tab.unavailable.contains_key(&self.source.db)
    }

    fn source_link(&self, tab: &Investigation, shell: &Entity<Shell>) -> Div {
        let lines = self.lines.clone();
        view::control(
            shell,
            "fleet-reference-source",
            "Open source in graph",
            !self.can_open(tab),
            move |s, cx| {
                if showing(&s.route)
                    && let Some(tab) = s.fleet.investigation()
                    && let Page::Impact(review) = &tab.page
                    && Rc::ptr_eq(&lines, &review.lines)
                    && review.can_open(tab)
                {
                    s.open_record(review.source, false, cx);
                }
            },
        )
    }

    pub(super) fn render(&self, tab: &Investigation, shell: &Entity<Shell>, cx: &App) -> Div {
        let changed = self.skipped != tab.unavailable.len();
        let lines = self.lines.clone();
        let list = VirtualList::new("fleet-reference-paths", &self.list, move |i, _, cx| {
            let line = div().id(("line", i)).w_full().py_1();
            match &lines[i] {
                Line::Context(name) => HEADING
                    .apply(line.pt_3())
                    .role(Role::Heading)
                    .aria_label(name.clone())
                    .child(name.clone()),
                Line::Task(name) => line
                    .pl_3()
                    .pt_2()
                    .role(Role::Label)
                    .aria_label(name.clone())
                    .child(name.clone()),
                Line::Evidence(detail) => SMALL
                    .apply(line.pl_6())
                    .role(Role::Label)
                    .text_color(cx.theme().muted)
                    .aria_label(detail.clone())
                    .child(detail.clone()),
                Line::Gap(issue) => line
                    .pl_3()
                    .role(Role::Status)
                    .text_color(cx.theme().warn)
                    .aria_label(issue.clone())
                    .child(issue.clone()),
            }
            .into_any_element()
        })
        .accessible(Role::List, "Decision references by context and task")
        .track_focus(&self.focus);
        let status = if changed {
            "Selection changed. Showing an earlier snapshot. Search again.".to_owned()
        } else {
            self.summary.clone()
        };
        let back = view::control(
            shell,
            "fleet-results-back",
            "Back to results",
            false,
            |s, _| {
                if let Some(tab) = s.fleet.investigation_mut()
                    && matches!(tab.page, Page::Impact(_))
                {
                    tab.cancel_check();
                    tab.page = Page::Results;
                    tab.notice = None;
                }
            },
        );
        let coverage = div()
            .id("coverage")
            .role(Role::Status)
            .when(changed || self.incomplete, |d| {
                d.text_color(cx.theme().warn)
            })
            .aria_label(status.clone())
            .child(status);
        column().flex_1().min_h_0()
            .child(row().child(back).child(HEADING.text("Decision references"))
                .child(div().flex_1()).child(self.source_link(tab, shell)))
            .child(coverage)
            .child(SMALL.text("Read-only · Each store has its own snapshot. Only explicit citations in the replacement release count toward active tasks."))
            .child(div().debug_selector(|| "fleet-reference-list".into()).flex_1().min_h_0().child(list))
    }
}
