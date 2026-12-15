//! Search selected Fleet contexts. A preview never starts a reader.
//! Results belong to the frozen run and outlive setup and graph navigation.
pub(in crate::shell) mod clarification;
#[cfg(test)]
#[path = "tests/fleet_context_search_ui.rs"]
mod fleet_context_search_ui;
mod inspect;
mod results;
mod view;

use super::{Fleet, Shell, Tool, context, setup, showing};
use crate::{
    services::AppSecrets,
    shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    theme::ActiveTheme,
    typography::{HEADING, SMALL},
    ui::{
        button::{Button, ButtonKind},
        text_input::{InputEvent, TextInput},
        virtual_list::{VirtualList, VirtualListState},
    },
};
use gpui::{
    AnyElement, App, Context, Div, Entity, Subscription, Task, actions, div, prelude::*, px,
};
use relatitor_core::{
    fleet::{
        Row,
        context_search::{Database, Hit, Reason, Report, Run, State, Target},
        evidence::{Link, Mapping, Outcome, Record},
        meaning,
        references::{Issue, RecordRef},
    },
    model::{ModelClient, ProviderClient},
    session::CancelToken,
    settings::{ModelProvider, StoreIdentity},
    shell::DatabaseId,
};
use std::{collections::HashMap, sync::Arc, time::Duration};

pub(in crate::shell) use inspect::back_to_results;
use results::Pick;
use setup::{column, row};

actions!(
    fleet,
    [
        SearchContexts,
        SearchLocal,
        ReviewMeaning,
        StopSearch,
        Clarify
    ]
);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Fleet;
    let read = MapsTo::Relate("relate query --read-only");
    r.register(ActionEntry::new::<SearchContexts>(
        "fleet.search_contexts",
        "Search selected contexts…",
        Fleet,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<SearchLocal>(
        "fleet.search_local",
        "Search local text and connections",
        Fleet,
        read,
    ))?;
    r.register(ActionEntry::new::<ReviewMeaning>(
        "fleet.review_meaning",
        "Review search by meaning…",
        Fleet,
        read,
    ))?;
    r.register(ActionEntry::new::<Clarify>(
        "fleet.clarify",
        "Add a clarification to the selected task…",
        Fleet,
        read,
    ))?;
    r.register(ActionEntry::new::<StopSearch>(
        "fleet.stop_search",
        "Stop context search",
        Fleet,
        MapsTo::AppOnly,
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &SearchContexts, _, cx| s.fleet.search_contexts(cx)))
        .on_action(cx.listener(|s, _: &SearchLocal, _, cx| s.prepare_search(false, cx)))
        .on_action(cx.listener(|s, _: &ReviewMeaning, _, cx| s.prepare_search(true, cx)))
        .on_action(cx.listener(|s, _: &Clarify, _, cx| s.start_clarification(cx)))
        .on_action(cx.listener(|s, _: &StopSearch, _, cx| s.stop_search(cx)))
}

#[derive(Clone)]
struct Proposal {
    text: String,
    targets: Vec<Target>,
    plan: meaning::Plan,
}

impl Proposal {
    fn matches(&self, rows: &[Row]) -> bool {
        self.targets.len() == rows.len()
            && rows
                .iter()
                .zip(&self.targets)
                .all(|(row, target)| row.same_observation(&target.row))
    }
}

enum Page {
    Results,
    Consent(Proposal),
    Mapping(Entity<setup::mapping::MappingSetup>),
    Meaning(Entity<setup::meaning::MeaningSetup>),
    Compare,
    Clarification(Box<clarification::Form>),
}

pub(super) struct Investigation {
    rows: Vec<Row>,
    query: Entity<TextInput>,
    client: Arc<dyn ModelClient>,
    _input: Subscription,
    overrides: HashMap<StoreIdentity, Option<Mapping>>,
    page: Page,
    run: Option<Run>,
    text: String,
    list: VirtualListState,
    entries: Vec<(usize, Option<usize>)>,
    selected: Vec<Pick>,
    citation: Option<Pick>,
    task: Option<Pick>,
    graph: Option<DatabaseId>,
    notice: Option<String>,
    stale: bool,
    job: Option<CancelToken>,
    pending_send: Option<Proposal>,
    poll: Option<Task<()>>,
}

impl Drop for Investigation {
    fn drop(&mut self) {
        if let Some(token) = &self.job {
            token.cancel();
        }
    }
}

impl Fleet {
    pub(super) fn investigation(&self) -> Option<&Investigation> {
        match self.tool.as_ref()? {
            Tool::Investigation(tab) => Some(tab),
            _ => None,
        }
    }

    pub(super) fn investigation_mut(&mut self) -> Option<&mut Investigation> {
        match self.tool.as_mut()? {
            Tool::Investigation(tab) => Some(tab),
            _ => None,
        }
    }

    pub(super) fn search_contexts(&mut self, cx: &mut Context<Shell>) {
        if self.tool.is_some() {
            return;
        }
        let rows = self.selected_contexts();
        self.notice = None;
        if rows.is_empty() {
            self.notice = Some("Check the databases to search.".into());
        } else {
            let query = cx.new(|cx| {
                TextInput::new(cx)
                    .clearable(true)
                    .placeholder("Search these contexts")
            });
            let input = cx.subscribe(&query, |s, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Submitted) {
                    s.prepare_search(false, cx);
                }
            });
            let secrets = cx
                .try_global::<AppSecrets>()
                .cloned()
                .unwrap_or_else(AppSecrets::memory);
            self.tool = Some(Tool::Investigation(Box::new(Investigation {
                client: Arc::new(ProviderClient::new(ModelProvider::OpenAi, secrets.secrets)),
                rows,
                query,
                _input: input,
                overrides: HashMap::new(),
                page: Page::Results,
                run: None,
                text: String::new(),
                entries: vec![],
                list: VirtualListState::measured(0),
                selected: vec![],
                citation: None,
                task: None,
                graph: None,
                notice: None,
                stale: false,
                job: None,
                pending_send: None,
                poll: None,
            })));
        }
        cx.notify();
    }

    // A watcher update can remove a checked store or replace its file.
    // Never attach a late result or a previous approval to its replacement.
    pub(super) fn check_investigation_selection(&mut self, from_watcher: bool) {
        if self.investigation().is_none() {
            return;
        }
        let current = self.selected_contexts();
        let Some(tab) = self.investigation_mut() else {
            return;
        };
        if current.len() != tab.rows.len()
            || !current
                .iter()
                .zip(&tab.rows)
                .all(|(r, old)| r.same_store(old))
        {
            tab.leave();
            tab.stale = true;
            tab.notice = Some(
                "Selection changed or source unavailable. Review the databases again in Fleet."
                    .into(),
            );
        } else if from_watcher
            && match &tab.page {
                Page::Consent(p) => !p.matches(&current),
                _ => tab
                    .pending_send
                    .as_ref()
                    .is_some_and(|p| !p.matches(&current)),
            }
        {
            // Between updates the table can predate the worker's check.
            // A newer observation also invalidates Send while the worker
            // is returning its check to the UI thread.
            if tab.pending_send.is_some() {
                tab.stop();
            }
            tab.page = Page::Results;
            tab.notice = Some("Search changed. Review again before sending.".into());
        }
    }
}

impl Investigation {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some() || self.run.as_ref().is_some_and(|run| run.pending() > 0)
    }

    fn stop(&mut self) {
        self.pending_send = None;
        if let Some(token) = self.job.take() {
            token.cancel();
        }
        if let Some(run) = self.run.as_mut() {
            run.stop();
            self.sync();
        }
        self.poll = None;
        self.notice = Some("Stopped. Completed results are still available.".into());
    }

    pub(super) fn leave(&mut self) {
        if self.busy() {
            self.stop();
        }
        if !matches!(self.page, Page::Compare | Page::Clarification(_)) {
            self.page = Page::Results;
        }
    }

    fn start(
        &mut self,
        targets: Vec<Target>,
        text: String,
        approved: Option<(meaning::Plan, Arc<dyn ModelClient>)>,
        settings: Option<&std::path::Path>,
        cx: &mut Context<Shell>,
    ) {
        let run = match Run::start(targets, settings, &text, approved) {
            Ok(run) => run,
            Err(e) => {
                self.notice = Some(e);
                return;
            }
        };
        self.selected.clear();
        self.citation = None;
        self.task = None;
        self.graph = None;
        self.text = text;
        self.run = Some(run);
        self.sync();
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let more = this.update(cx, |s, cx| {
                    if !showing(&s.route) {
                        return false;
                    }
                    let Some(tab) = s.fleet.investigation_mut() else {
                        return false;
                    };
                    if let Some(run) = tab.run.as_mut()
                        && run.poll()
                    {
                        tab.sync();
                        cx.notify();
                    }
                    tab.busy()
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn sync(&mut self) {
        let Some(run) = &self.run else { return };
        self.entries.clear();
        for (db, result) in run.databases().iter().enumerate() {
            self.entries.push((db, None));
            if let Some(report) = &result.report {
                self.entries
                    .extend((0..report.hits.len()).map(|hit| (db, Some(hit))));
            }
        }
        self.list = VirtualListState::measured(self.entries.len());
    }
}

impl Shell {
    fn stop_search(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.fleet.investigation_mut()
            && tab.busy()
        {
            tab.stop();
            cx.notify();
        }
    }

    fn prepare_search(&mut self, semantic: bool, cx: &mut Context<Self>) {
        self.check_search(semantic, None, cx);
    }

    fn check_search(&mut self, semantic: bool, approved: Option<Proposal>, cx: &mut Context<Self>) {
        if !showing(&self.route) {
            return;
        }
        self.fleet.check_investigation_selection(false);
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if tab.stale || !matches!(tab.page, Page::Results) {
            return;
        }
        let text = tab.query.read(cx).text().to_owned();
        if text.trim().is_empty() {
            tab.notice = Some("Enter search text.".into());
            cx.notify();
            return;
        }
        if tab.busy() {
            tab.stop();
        }
        tab.notice = None;
        let selected = tab.rows.clone();
        let overrides = tab.overrides.clone();
        let token = CancelToken::new();
        tab.job = Some(token.clone());
        let settings = self.persist.store.clone();
        let secrets = cx
            .try_global::<AppSecrets>()
            .cloned()
            .unwrap_or_else(AppSecrets::memory);
        let stop = token.clone();
        tab.pending_send = approved.clone();
        let read = cx.background_spawn(async move {
            let rows = selected
                .iter()
                .map(|row| row.refreshed(settings.as_ref().map(|s| s.store_path())))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(p) = approved {
                if !p.matches(&rows) {
                    return Err("Search changed. Review again before sending.".to_owned());
                }
                return Ok((p.targets, Some(p.plan), false));
            }
            let saved = settings.as_ref().map(|s| s.fleet_preferences()).transpose();
            let failed = saved.is_err();
            let mut saved = saved.ok().flatten().unwrap_or_default();
            let targets = rows
                .iter()
                .cloned()
                .map(|row| {
                    let key = row.identity();
                    let mut check = row.clone();
                    let mut target = Target::from(row);
                    target.mapping = overrides.get(&key).cloned().unwrap_or_else(|| {
                        saved
                            .remove(&key)
                            .filter(|p| check.restore_context(&key, &p.context))
                            .and_then(|p| p.mapping)
                    });
                    target
                })
                .collect::<Vec<_>>();
            let plan = semantic
                .then(|| meaning::check(&rows, settings.as_ref(), secrets.secrets.as_ref(), &stop));
            Ok((targets, plan, failed))
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |s, cx| {
                s.fleet.check_investigation_selection(false);
                let settings = s.persist.store.as_ref().map(|store| store.store_path());
                if token.is_cancelled() || !showing(&s.route) {
                    return;
                }
                let Some(tab) = s.fleet.investigation_mut() else {
                    return;
                };
                tab.job = None;
                let sending = tab.pending_send.take().is_some();
                let (targets, plan, failed) = match result {
                    Ok(data) => data,
                    Err(message) => {
                        tab.notice = Some(message);
                        cx.notify();
                        return;
                    }
                };
                if failed {
                    tab.notice =
                        Some("Could not read saved mappings. Review generic results.".into());
                }
                if let Some(plan) = plan {
                    if text != tab.query.read(cx).text() {
                        tab.notice =
                            Some("The text changed. Review the new search before sending.".into());
                        cx.notify();
                        return;
                    }
                    if sending {
                        tab.start(
                            targets,
                            text,
                            Some((plan, tab.client.clone())),
                            settings.as_deref(),
                            cx,
                        );
                    } else {
                        tab.page = Page::Consent(Proposal {
                            text,
                            targets,
                            plan,
                        });
                    }
                } else {
                    tab.start(targets, text, None, settings.as_deref(), cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn approve_meaning(&mut self, cx: &mut Context<Self>) {
        if !showing(&self.route) {
            return;
        }
        self.fleet.check_investigation_selection(false);
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        let Page::Consent(proposal) = &tab.page else {
            return;
        };
        if tab.stale || proposal.plan.models().is_empty() {
            return;
        }
        if proposal.text != tab.query.read(cx).text() {
            tab.notice = Some("The text changed. Review the new search before sending.".into());
            tab.page = Page::Results;
        } else if let Page::Consent(p) = std::mem::replace(&mut tab.page, Page::Results) {
            self.check_search(true, Some(p), cx);
        }
        cx.notify();
    }
}
