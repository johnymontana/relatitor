//! Coverage and record choices. A position is valid within exactly one run.
//! Two paths to the same reference remain two separate observations.
use super::view::{back, control};
use super::*;
use relatitor_core::{
    fleet::references::compare_records,
    inspect::similar::DEFAULT_NEIGHBOURS,
    result::Value,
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

    fn record(self, tab: &Investigation) -> &Record {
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
        let mut route = format!("{kind} · {}", title(&trace.hit));
        for link in links {
            route.push_str(&format!(" {} {}", edge(link), title(&link.record)));
        }
        route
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

fn title(record: &Record) -> String {
    let label = record.node.labels.join(" · ");
    let id = record.node.id;
    let reference = record.reference.as_deref().unwrap_or("No reference");
    format!("{label} #{id} · {reference}")
}

fn comparison_status(
    id: impl Into<gpui::ElementId>,
    text: impl Into<gpui::SharedString>,
) -> impl IntoElement {
    let text = text.into();
    div()
        .id(id)
        .role(gpui::Role::Status)
        .aria_label(text.clone())
        .child(text)
}

pub(super) fn wording_property(record: &Record) -> Option<&str> {
    record
        .field
        .as_ref()
        .map(|f| f.property.as_str())
        .into_iter()
        .chain(["text", "body", "content", "summary", "result"])
        .chain(search::NAME_LIKE)
        .find(|key| record.text(key).is_some())
}

pub(super) fn index_summary(index: &meaning::Index) -> String {
    let summary = match &index.state {
        meaning::State::Ready => "Ready".into(),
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
        Err(meaning::Issue::NotRequested) => lines.push("Search by meaning not requested".into()),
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

fn link_text(link: &Link) -> String {
    let text = wording_property(&link.record)
        .and_then(|key| link.record.text(key))
        .map(|t| search::snippet(t, "", search::SNIPPET_WIDTH))
        .unwrap_or_default();
    format!("{} {} · {text}", edge(link), title(&link.record))
}

impl Investigation {
    pub(super) fn coverage(&self, i: usize, db: &Database, shell: &Entity<Shell>, cx: &App) -> Div {
        let state = match &db.state {
            State::Waiting | State::Reading if db.report.is_some() => "Searching selected fields…",
            State::Busy if db.report.is_some() => "Selected fields busy · Active writer",
            State::Stopped if db.report.is_some() => "Selected fields stopped",
            State::Failed(_) if db.report.is_some() => "Selected fields unavailable",
            State::Waiting => "Waiting",
            State::Reading => "Reading",
            State::Busy => "Busy · Active writer",
            State::Failed(_) => "Failed",
            State::Stopped => "Stopped",
            State::Empty if db.report.as_ref().is_some_and(|r| r.partial) => "0 matches · Partial",
            State::Empty => "0 matches",
            State::Partial => "Partial",
            State::Complete => "Complete",
        };
        let mut block = column()
            .debug_selector(move || format!("fleet-coverage-{i}"))
            .bg(cx.theme().raised)
            .p_3()
            .child(HEADING.text(format!("{} · {state}", db.row.context_name())))
            .child(SMALL.text(db.row.path.display().to_string()));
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
                    .map(|line| SMALL.text(line)),
            )
            .when(!report.omitted.is_empty(), |d| {
                d.child(self.field_picker(i, db, report, shell, cx))
            })
    }

    fn controls(&self, pick: Pick, shell: &Entity<Shell>) -> Div {
        let selected = self.selected.contains(&pick);
        let suffix = pick.suffix();
        row()
            .child(control(
                shell,
                format!("fleet-inspect-{suffix}"),
                "Show in graph",
                self.busy() || self.unavailable.contains_key(&pick.db),
                move |s, cx| s.inspect_evidence(pick, cx),
            ))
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
    }

    pub(super) fn passage(
        &self,
        db: usize,
        h: usize,
        hit: &Hit,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> Div {
        let pick = Pick {
            db,
            hit: h,
            position: Position::Match,
        };
        let trace = &hit.trace;
        let mut block = column()
            .p_3()
            .border_b_1()
            .border_color(cx.theme().line)
            .debug_selector(move || format!("fleet-hit-{db}-{h}"))
            .child(
                row()
                    .child(HEADING.text(format!("{} · {}", hit.context, title(&trace.hit))))
                    .child(div().flex_1())
                    .child(self.controls(pick, shell)),
            )
            .child(
                SMALL
                    .apply(div())
                    .text_color(cx.theme().muted)
                    .child(hit.origin.path().display().to_string()),
            )
            .child(hit.passage.clone())
            .children(hit.reasons.iter().map(|r| {
                SMALL
                    .apply(div())
                    .text_color(cx.theme().accent)
                    .child(reason(r))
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

    pub(super) fn comparison(&self, shell: &Entity<Shell>, cx: &App) -> Div {
        let groups = compare_records(self.selected.iter().map(|pick| {
            let node = pick.reference(self).ok().and_then(|r| r.snapshot_node());
            (node, pick.record(self).reference.as_deref())
        }));
        let count = groups.len();
        let total = self.selected.len();
        let summary = format!(
            "{count} record{} · {total} occurrence{}",
            if count == 1 { "" } else { "s" },
            if total == 1 { "" } else { "s" }
        );
        let mut records = column();
        for (i, group) in groups.into_iter().enumerate() {
            let pick = self.selected[group.occurrences[0]];
            let hit = pick.hit(self);
            let record = pick.record(self);
            let mut item = column()
                .gap_1()
                .p_3()
                .bg(cx.theme().raised)
                .debug_selector(move || format!("fleet-comparison-{i}"))
                .child(HEADING.text(format!("{} · {}", hit.context, title(record))))
                .child(SMALL.text(hit.origin.path().display().to_string()))
                .child(format!(
                    "Date · {}     Project · {}     Release · {}     Reference · {}",
                    record.date.as_deref().unwrap_or("—"),
                    record.project.as_deref().unwrap_or("—"),
                    record.release.as_deref().unwrap_or("—"),
                    record.reference.as_deref().unwrap_or("—")
                ));
            for (name, value) in &record.node.properties {
                if let Value::String(text) = value {
                    item = item.child(format!("{name} · {text}"));
                }
            }
            if group.occurrences.len() > 1 {
                item = item.child(comparison_status(
                    ("fleet-same-node", i),
                    "These occurrences reach the same node in this snapshot.",
                ));
            }
            if group.shared_reference
                && let Some(reference) = &record.reference
            {
                item = item.child(comparison_status(
                    ("fleet-shared-reference", i),
                    format!("Shared reference · Separate records name {reference}."),
                ));
            }
            for index in group.occurrences {
                item = item.child(self.occurrence(index, group.bound, shell, cx));
            }
            records = records.child(item);
        }
        let mut bar = row()
            .child(back(shell))
            .child(HEADING.text("Compare records"));
        if let Some((_, record)) = self.citation_record() {
            bar = bar.child(format!("Citation · {}", title(record)));
        }
        if let Some(task) = self.task_record() {
            bar = bar.child(format!("Task · {}", task.owner().name()));
        }
        bar = bar.child(control(
            shell,
            "fleet-clarify",
            "Add clarification…",
            self.busy() || self.stale || self.citation.is_none() || self.task.is_none(),
            Shell::start_clarification,
        ));
        let summary = comparison_status("fleet-record-count", summary);
        column().flex_1().min_h_0().child(bar).child(summary).child(
            div()
                .id("fleet-compare-records")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(records),
        )
    }

    fn occurrence(&self, i: usize, bound: bool, shell: &Entity<Shell>, cx: &App) -> Div {
        let pick = self.selected[i];
        let hit = pick.hit(self);
        let route = pick.route(self);
        let mut origin = column()
            .debug_selector(move || format!("fleet-origin-{i}"))
            .gap_1()
            .border_t_1()
            .border_color(cx.theme().line)
            .pt_1()
            .child(
                div()
                    .id(("fleet-route", i))
                    .role(gpui::Role::Heading)
                    .aria_label(route.clone())
                    .child(route),
            );
        if matches!(pick.position, Position::Match) {
            for path in &hit.trace.paths {
                if path.outcome == Outcome::Source
                    && let Some(link) = path.steps.last()
                {
                    origin = origin.child(format!("Source · {}", title(&link.record)));
                }
            }
        }
        let expanded = self.expanded_origins.contains(&pick);
        let cited = self.citation == Some(pick);
        let task = self.task == Some(pick);
        let buttons = row()
            .child(control(
                shell,
                format!("fleet-origin-details-{i}"),
                if expanded {
                    "Hide details"
                } else {
                    "Show details"
                },
                false,
                move |s, _| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        if expanded {
                            tab.expanded_origins.retain(|p| *p != pick);
                        } else {
                            tab.expanded_origins.push(pick);
                        }
                    }
                },
            ))
            .child(control(
                shell,
                format!("fleet-compare-inspect-{i}"),
                "Show in graph",
                self.unavailable.contains_key(&pick.db) || self.busy(),
                move |s, cx| s.inspect_evidence(pick, cx),
            ))
            .child(control(
                shell,
                format!("fleet-cite-{i}"),
                if cited {
                    "Clear citation"
                } else {
                    "Select for citation"
                },
                !bound || self.task.is_some_and(|task| task.db == pick.db),
                move |s, _| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        tab.citation = (!cited).then_some(pick);
                    }
                },
            ))
            .child(control(
                shell,
                format!("fleet-task-{i}"),
                if task { "Clear task" } else { "Select as task" },
                !bound || self.citation.is_some_and(|source| source.db == pick.db),
                move |s, _| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        tab.task = (!task).then_some(pick);
                    }
                },
            ));
        origin.child(buttons).when(expanded, |d| {
            let details = column()
                .debug_selector(move || format!("fleet-origin-passage-{i}"))
                .child(hit.passage.clone())
                .children(hit.reasons.iter().map(|r| SMALL.text(reason(r))));
            d.child(if let Position::Path(path, step) = pick.position {
                details.children(hit.trace.paths[path].steps[..=step].iter().map(link_text))
            } else {
                details
            })
        })
    }
}
