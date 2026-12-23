//! Coverage and record choices. A position is valid within exactly one run.
//! Two paths to the same reference remain two separate observations.
mod comparison;
use super::view::control;
use super::*;
use relatitor_core::{
    inspect::similar::DEFAULT_NEIGHBOURS,
    search::{self, SearchSource},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    Match,
    Path(usize, usize),
    Neighbour(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Pick {
    pub(super) db: usize,
    hit: usize,
    position: Position,
}

impl Pick {
    fn suffix(self) -> String {
        let prefix = format!("{}-{}", self.db, self.hit);
        match self.position {
            Position::Match => prefix,
            Position::Path(path, step) => format!("{prefix}-path-{path}-{step}"),
            Position::Neighbour(i) => format!("{prefix}-near-{i}"),
        }
    }

    fn hit(self, tab: &Investigation) -> &Hit {
        &tab.run.as_ref().unwrap().databases()[self.db]
            .report
            .as_ref()
            .unwrap()
            .hits[self.hit]
    }

    pub(super) fn record(self, tab: &Investigation) -> &Record {
        let trace = &self.hit(tab).trace;
        match self.position {
            Position::Match => &trace.hit,
            Position::Path(p, step) => &trace.paths[p].steps[step].record,
            Position::Neighbour(i) => &trace.neighbours[i].record,
        }
    }

    // An intermediate step has its own route. Do not call it a source or
    // include links beyond the record the user actually selected.
    fn route(self, tab: &Investigation) -> String {
        let trace = &self.hit(tab).trace;
        let (kind, links) = match self.position {
            Position::Match => ("Direct hit", &[][..]),
            Position::Path(p, step) => {
                let path = &trace.paths[p];
                let kind = if step + 1 == path.steps.len() {
                    outcome_text(path.outcome)
                } else {
                    "Mapped step"
                };
                (kind, &path.steps[..=step])
            }
            Position::Neighbour(i) => ("Nearby record", &trace.neighbours[i..=i]),
        };
        let mut route = format!("{kind} · {}", trace.hit.title());
        for link in links {
            route.push_str(&format!(" {} {}", edge(link), link.record.title()));
        }
        route
    }

    fn source(self, tab: &Investigation) -> String {
        let hit = self.hit(tab);
        let mut lines = Vec::new();
        if matches!(self.position, Position::Match) {
            for path in &hit.trace.paths {
                if path.outcome == Outcome::Source
                    && let Some(link) = path.steps.last()
                {
                    lines.push(link.record.title());
                }
            }
        }
        if let Some(reference) = &self.record(tab).reference {
            lines.push(reference.clone());
        }
        lines.push(hit.origin.path().display().to_string());
        lines.join(" · ")
    }

    pub(super) fn reference(self, tab: &Investigation) -> Result<RecordRef, Issue> {
        let hit = self.hit(tab);
        match self.position {
            Position::Match => hit.reference(),
            Position::Path(p, step) => hit.source_reference(p, step),
            Position::Neighbour(i) => hit.neighbour_reference(i),
        }
    }
}

pub(super) fn index_summary(index: &meaning::Index) -> String {
    let summary = match &index.state {
        meaning::State::Ready => "Ready".into(),
        meaning::State::Unavailable(meaning::Issue::Unchecked(reason)) => {
            format!("Unchecked · {reason}")
        }
        meaning::State::Unavailable(issue) => format!("Unavailable · {}", issue.reason()),
        meaning::State::Complete(hits) => format!(
            "{} leads · limit {DEFAULT_NEIGHBOURS}{}",
            hits.len(),
            if hits.len() >= DEFAULT_NEIGHBOURS {
                " · Capped"
            } else {
                ""
            }
        ),
    };
    format!(
        "{} · {} · {summary}{}",
        index.choice.title(),
        index.model().unwrap_or("Model unknown"),
        if index.sparse {
            " · Sparse vectors"
        } else {
            ""
        }
    )
}

fn coverage_lines(report: &Report) -> Vec<String> {
    let mut lines = vec![];
    for read in &report.text {
        let source = match &read.source {
            SearchSource::Scan(s) => format!("{}.{}", s.label, s.property),
            SearchSource::Index(i) => format!(
                "{} · {} ({})",
                i.index,
                i.labels.join(", "),
                i.properties.join(", ")
            ),
        };
        let status = match &read.matches {
            Ok(count) => format!(
                "{count} matches · limit {}{}",
                read.limit,
                if read.capped { " · Capped" } else { "" }
            ),
            Err(reason) => format!("Failed · {reason}"),
        };
        lines.push(format!("Text · {source} · {status}"));
    }
    if report.text.is_empty() {
        lines.push("Text unavailable · No matching search fields".into());
    }
    match &report.meaning {
        Err(meaning::Issue::NotRequested) => {
            lines.push("Search by meaning not requested · Readiness unchecked".into());
            lines.push(match report.vector_indexes {
                0 => "No vector index".into(),
                1 => "1 vector index".into(),
                n => format!("{n} vector indexes"),
            });
        }
        Err(meaning::Issue::Unchecked(reason)) => {
            lines.push(format!("Search by meaning unchecked · {reason}"))
        }
        Err(issue) => lines.push(format!(
            "Search by meaning unavailable · {}",
            issue.reason()
        )),
        Ok(indexes) => lines.extend(
            indexes
                .iter()
                .map(|i| format!("Meaning · {}", index_summary(i))),
        ),
    }
    let checked = report
        .hits
        .iter()
        .filter(|h| h.graph_error.is_none())
        .count();
    lines.push(if report.hits.is_empty() {
        "Graph · No matches to follow".into()
    } else {
        format!(
            "Graph · Checked connections for {checked} of {} matches",
            report.hits.len()
        )
    });
    if let Err(e) = &report.mapping {
        lines.push(format!("Mapping unavailable · {e}"));
    }
    if let Some(e) = &report.mapping_issue {
        lines.push(format!("Saved mapping unavailable · {e}"));
    }
    lines
}

fn reason(r: &Reason) -> String {
    match r {
        Reason::Text { field, index, .. } => format!(
            "Local text · {}.{} · {}",
            field.label,
            field.property,
            index.as_deref().unwrap_or("Contains")
        ),
        Reason::Meaning {
            index,
            model,
            rank,
            score,
        } => format!("Semantic lead · {model} · {index} · rank {rank} in this index · {score:.3}"),
    }
}

fn outcome_text(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Source => "Mapped source",
        Outcome::MissingText => "Missing source text",
        Outcome::MissingLink => "Missing source link",
        Outcome::UnknownRoles => "Source unverified · Generic connections only",
        Outcome::Cycle => "Cycle · Source unverified",
    }
}

fn edge(link: &Link) -> String {
    let kind = &link.relationship.rel_type;
    if link.forward {
        format!("—{kind}→")
    } else {
        format!("←{kind}—")
    }
}

pub(super) fn link_text(link: &Link) -> String {
    let text = link
        .record
        .wording_property(&[])
        .and_then(|key| link.record.text(key))
        .map(|t| search::snippet(t, "", search::SNIPPET_WIDTH))
        .unwrap_or_else(|| "Wording unavailable".into());
    format!("{} {} · {text}", edge(link), link.record.title())
}

impl Investigation {
    pub(super) fn coverage(
        &self,
        i: usize,
        db: &Database,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> impl IntoElement {
        use context_search::Scope::SelectedFields;
        let state = match (&db.scope, &db.state) {
            (SelectedFields, State::Waiting | State::Reading) => "Searching selected fields…",
            (SelectedFields, State::Busy) => "Selected fields busy · Active writer",
            (SelectedFields, State::Stopped) => "Selected fields stopped",
            (SelectedFields, State::Failed(_)) => "Selected fields unavailable",
            (_, State::Waiting) => "Waiting",
            (_, State::Reading) => "Reading",
            (_, State::Busy) => "Busy · Active writer",
            (_, State::Failed(_)) => "Failed",
            (_, State::Stopped) => "Stopped",
            (_, State::Empty | State::Partial) => "",
            (_, State::Complete) => "Complete",
        };
        let name = db.row.context_name();
        let mut summary = Vec::new();
        let count = db.report.as_ref().map_or(0, |r| r.hits.len());
        if let Some(report) = &db.report {
            summary.push(if count == 1 {
                "1 match".into()
            } else {
                format!("{count} matches")
            });
            if report.partial {
                summary.push("Partial".into());
            }
        }
        if !state.is_empty() {
            summary.push(state.into());
        }
        let summary = summary.join(" · ");
        let expanded = self.expanded_coverage.contains(&i);
        let toggle = if expanded {
            "Hide coverage"
        } else {
            "Show coverage"
        };
        let buttons = row()
            .child(view::button(
                shell,
                format!("fleet-coverage-toggle-{i}"),
                |id| Button::new(id, toggle).aria_label(format!("{toggle} for {name}")),
                move |s, _, _| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        if expanded {
                            tab.expanded_coverage.retain(|db| *db != i);
                        } else {
                            tab.expanded_coverage.push(i);
                        }
                    }
                },
            ))
            .when(count > 0, |d| d.child(Self::jump(i, &name, shell)));
        let mut block = column()
            .id(("fleet-coverage", i))
            .debug_selector(move || format!("fleet-coverage-{i}"))
            .w_full()
            .gap_1()
            .bg(cx.theme().raised)
            .border_b_1()
            .border_color(cx.theme().line)
            .p_2()
            .child(
                HEADING
                    .apply(div().id("title"))
                    .role(gpui::Role::Heading)
                    .aria_label(format!("{name} · {summary}"))
                    .truncate()
                    .child(name),
            )
            .child(SMALL.text(summary))
            .child(buttons);
        if !expanded {
            return block;
        }
        block = block.child(
            SMALL
                .apply(div().id("path"))
                .whitespace_nowrap()
                .overflow_x_scroll()
                .child(db.row.path.display().to_string()),
        );
        if let State::Failed(message) = &db.state {
            block = block.child(message.clone());
        }
        let Some(report) = &db.report else {
            return block.child("Text, graph and meaning · No results delivered");
        };
        let disabled = self.unavailable.contains_key(&i) || self.busy();
        block
            .child(
                row()
                    .child(control(
                        shell,
                        format!("fleet-search-map-{i}"),
                        "Evidence mapping",
                        disabled || report.mapping.is_err(),
                        move |s, cx| s.mapping_setup(i, cx),
                    ))
                    .child(control(
                        shell,
                        format!("fleet-search-setup-{i}"),
                        "Set up search by meaning",
                        disabled,
                        move |s, cx| s.meaning_setup(i, cx),
                    )),
            )
            .children(
                coverage_lines(report)
                    .into_iter()
                    .enumerate()
                    .map(|(j, line)| {
                        SMALL
                            .apply(div().id(("line", j)))
                            .role(gpui::Role::Label)
                            .aria_label(line.clone())
                            .child(line)
                    }),
            )
            .when(!report.omitted.is_empty(), |d| {
                d.child(self.field_picker(i, db, report, shell, cx))
            })
    }

    fn jump(db: usize, name: &str, shell: &Entity<Shell>) -> Div {
        let first = Pick {
            db,
            hit: 0,
            position: Position::Match,
        };
        view::button(
            shell,
            format!("fleet-jump-{db}"),
            |id| {
                Button::new(id, "Jump to match")
                    .aria_label(format!("Jump to first match in {name}"))
            },
            move |s, window, cx| {
                if let Some(tab) = s.fleet.investigation_mut() {
                    tab.scroll_to_matches(db);
                    let focus = cx.focus_handle();
                    window.focus(&focus, cx);
                    tab.inspect_focus = Some((first, focus));
                }
            },
        )
    }

    // A virtual row's implicit handle goes away while Explore is mounted.
    // Retain only the invoking control, including for a connected record.
    fn inspect_button(&self, pick: Pick, selector: String, shell: &Entity<Shell>) -> Div {
        let focus = self.inspect_focus.as_ref().filter(|(p, _)| *p == pick);
        view::button(
            shell,
            selector,
            |id| {
                Button::new(id, "Show in graph")
                    .disabled(self.busy() || self.unavailable.contains_key(&pick.db))
                    .when_some(focus, |b, (_, focus)| b.track_focus(focus))
            },
            move |s, window, cx| {
                if let Some(tab) = s.fleet.investigation_mut() {
                    tab.inspect_focus = window.focused(cx).map(|focus| (pick, focus));
                }
                s.open_record(pick, false, cx);
            },
        )
    }

    fn controls(&self, pick: Pick, shell: &Entity<Shell>) -> Div {
        let selected = self.selected.contains(&pick);
        let suffix = pick.suffix();
        let run = self.results_id.clone();
        row()
            .child(self.inspect_button(pick, format!("fleet-inspect-{suffix}"), shell))
            .when(pick.is_decision(self), |controls| {
                controls.child(self.references_button(pick, &suffix, shell))
            })
            .child(control(
                shell,
                format!("fleet-select-{suffix}"),
                if selected { "Deselect" } else { "Select" },
                false,
                move |s, _| {
                    let Some(tab) = s.fleet.investigation_mut() else {
                        return;
                    };
                    if let Some(at) = tab.selected.iter().position(|i| *i == pick) {
                        tab.selected.remove(at);
                        tab.expanded_origins.retain(|p| *p != pick);
                        if tab.citation == Some(pick) {
                            tab.citation = None;
                        }
                        if tab.task == Some(pick) {
                            tab.task = None;
                        }
                    } else {
                        tab.selected.push(pick);
                    }
                },
            ))
            .child(view::button(
                shell,
                format!("fleet-retrievals-{suffix}"),
                |id| {
                    Button::new(id, "Retrievals")
                        .aria_label(format!(
                            "Recorded retrievals for {}",
                            pick.record(self).title()
                        ))
                        .disabled(
                            self.busy() || self.stale || self.unavailable.contains_key(&pick.db),
                        )
                },
                move |s, window, cx| {
                    if s.fleet
                        .investigation()
                        .is_some_and(|tab| Arc::ptr_eq(&run, &tab.results_id))
                    {
                        s.review_retrievals(pick, window, cx);
                    }
                },
            ))
    }

    pub(super) fn passage(
        &self,
        db: usize,
        h: usize,
        hit: &Hit,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> impl IntoElement {
        let pick = Pick {
            db,
            hit: h,
            position: Position::Match,
        };
        let trace = &hit.trace;
        let heading = format!("{} · {}", hit.context, trace.hit.title());
        let mut block = column()
            .id(gpui::ElementId::Name(format!("fleet-hit-{db}-{h}").into()))
            .w_full()
            .p_3()
            .border_b_1()
            .border_color(cx.theme().line)
            .debug_selector(move || format!("fleet-hit-{db}-{h}"))
            .child(
                row()
                    .child(
                        HEADING
                            .apply(div().id("title"))
                            .role(gpui::Role::Heading)
                            .aria_label(heading.clone())
                            .child(heading),
                    )
                    .child(div().flex_1())
                    .child(self.controls(pick, shell)),
            )
            .child(
                SMALL
                    .apply(div())
                    .text_color(cx.theme().muted)
                    .child(hit.origin.path().display().to_string()),
            )
            .child(
                div()
                    .id("passage")
                    .debug_selector(move || format!("fleet-passage-{db}-{h}"))
                    .role(gpui::Role::Label)
                    .aria_label(hit.passage.clone())
                    .child(hit.passage.clone()),
            )
            .children(hit.reasons.iter().enumerate().map(|(j, r)| {
                let method = reason(r);
                SMALL
                    .apply(div().id(("method", j)))
                    .role(gpui::Role::Label)
                    .aria_label(method.clone())
                    .debug_selector(move || format!("fleet-method-{db}-{h}-{j}"))
                    .text_color(cx.theme().accent)
                    .child(method)
            }));
        if let Some(error) = &hit.graph_error {
            return block.child(format!("Graph read failed · {error}"));
        }
        if let Some(issue) = &trace.mapping_issue {
            block = block.child(issue.clone());
        }
        for (p, path) in trace.paths.iter().enumerate() {
            block = block.child(
                div()
                    .debug_selector(move || format!("fleet-path-{db}-{h}-{p}"))
                    .child(outcome_text(path.outcome)),
            );
            for (step, link) in path.steps.iter().enumerate() {
                let pick = Pick {
                    position: Position::Path(p, step),
                    ..pick
                };
                block = block.child(
                    row()
                        .pl_3()
                        .child(div().flex_1().child(link_text(link)))
                        .child(self.controls(pick, shell)),
                );
            }
        }
        if trace.truncated {
            block = block.child("Source paths capped");
        }
        block = block.child(format!(
            "Nearby records · {}{}",
            trace.neighbours.len(),
            if trace.neighbours_truncated {
                " · Capped"
            } else {
                ""
            }
        ));
        for (i, link) in trace.neighbours.iter().enumerate() {
            let pick = Pick {
                position: Position::Neighbour(i),
                ..pick
            };
            block = block.child(
                row()
                    .pl_3()
                    .child(div().flex_1().child(link_text(link)))
                    .child(self.controls(pick, shell)),
            );
        }
        block
    }

    /// The caller chooses a property and exact excerpt from this original,
    /// never from the shortened matching passage.
    pub(in crate::shell::home) fn citation_record(&self) -> Option<(RecordRef, &Record)> {
        let pick = self.citation?;
        Some((pick.reference(self).ok()?, pick.record(self)))
    }

    pub(in crate::shell::home) fn task_record(&self) -> Option<RecordRef> {
        self.task?.reference(self).ok()
    }

    pub(super) fn citation_route(&self) -> Option<String> {
        self.citation.map(|pick| pick.route(self))
    }
}
