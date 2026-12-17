//! Search selected Fleet contexts. A preview never starts a reader.
//! Results belong to the frozen run and outlive setup and graph navigation.
pub(in crate::shell) mod clarification;
pub(in crate::shell) mod fields;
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
        Row, Status,
        context_search::{self, Database, Hit, Proposal, Reason, Report, Run, State, Target},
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
        .on_action(
            cx.listener(|s, _: &SearchLocal, _, cx| s.check_search(SearchRequest::Local, cx)),
        )
        .on_action(cx.listener(|s, _: &fields::SearchFields, _, cx| s.search_selected_fields(cx)))
        .on_action(
            cx.listener(|s, _: &ReviewMeaning, _, cx| s.check_search(SearchRequest::Review, cx)),
        )
        .on_action(cx.listener(|s, _: &Clarify, _, cx| s.start_clarification(cx)))
        .on_action(cx.listener(|s, _: &clarification::UseSelection, _, cx| s.use_selection(cx)))
        .on_action(cx.listener(|s, _: &clarification::RestoreSource, _, cx| s.restore_source(cx)))
        .on_action(cx.listener(|s, _: &StopSearch, _, cx| s.stop_search(cx)))
}

const REVIEW_AGAIN: &str = "Search changed. Review again before sending.";

enum SearchRequest {
    Local,
    Review,
    Send(Proposal),
}

enum SearchOutcome {
    Local(Vec<Target>),
    Disclosure(Proposal),
    Send(Run),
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
    fields: Option<fields::Picker>,
    run: Option<Run>,
    text: String,
    list: VirtualListState,
    entries: Vec<(usize, usize)>,
    coverage_list: VirtualListState,
    expanded_coverage: Vec<usize>,
    inspect_focus: Option<(Pick, gpui::FocusHandle)>,
    selected: Vec<Pick>,
    expanded_origins: Vec<Pick>,
    citation: Option<Pick>,
    task: Option<Pick>,
    graph: Option<DatabaseId>,
    notice: Option<String>,
    stale: bool,
    unavailable: HashMap<usize, Status>,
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
                if matches!(event, InputEvent::Changed)
                    && let Some(tab) = s.fleet.investigation_mut()
                {
                    tab.fields = None;
                    if tab.run.as_ref().is_some_and(Run::searching_fields) {
                        tab.stop();
                    }
                    if tab.pending_send.is_some() {
                        tab.cancel_check();
                        tab.notice = Some(REVIEW_AGAIN.into());
                    }
                    cx.notify();
                }
                if matches!(event, InputEvent::Submitted) {
                    s.check_search(SearchRequest::Local, cx);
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
                fields: None,
                run: None,
                text: String::new(),
                entries: vec![],
                coverage_list: VirtualListState::measured(0),
                expanded_coverage: vec![],
                inspect_focus: None,
                list: VirtualListState::measured(0),
                selected: vec![],
                expanded_origins: vec![],
                citation: None,
                task: None,
                graph: None,
                notice: None,
                stale: false,
                unavailable: HashMap::new(),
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
        let Some(Tool::Investigation(tab)) = &mut self.tool else {
            return;
        };
        let latest: HashMap<_, _> = self
            .table
            .snapshot()
            .rows
            .iter()
            .map(|row| (&row.path, row))
            .collect();
        for (i, old) in tab.rows.iter().enumerate() {
            let current = latest.get(&old.path);
            let writer = current.is_some_and(|row| row.status == Status::WriterActive);
            let lost = !self.table.selected().contains(&old.path)
                || !current.is_some_and(|row| row.same_store(old));
            if lost {
                if tab.fields.as_ref().is_some_and(|picker| picker.db == i) {
                    tab.fields = None;
                }
                // A returned path requires fresh selection, even if the
                // original file came back before the worker finished.
                tab.unavailable.insert(
                    i,
                    if writer {
                        Status::WriterActive
                    } else {
                        Status::Unknown
                    },
                );
            }
            if let Some(run) = &mut tab.run {
                if lost {
                    run.withdraw(i, writer);
                } else if from_watcher && let Some(row) = current {
                    run.observe_writer(i, row);
                }
            }
        }
        if tab.unavailable.len() == tab.rows.len() {
            tab.leave();
            tab.stale = true;
            tab.notice = Some(
                "Selection changed or source unavailable. Review the databases again in Fleet."
                    .into(),
            );
            return;
        }

        // The table can predate a worker's refresh. Compare file facts only
        // on watcher delivery, but check selection on every callback.
        let approval = match &tab.page {
            Page::Consent(p) => Some(p),
            _ => tab.pending_send.as_ref(),
        };
        if approval.is_some_and(|p| {
            !tab.unavailable.is_empty()
                || self.table.selected().len() != p.targets().len()
                || (from_watcher && !p.matches(&self.table.targets()))
        }) {
            tab.cancel_check();
            tab.page = Page::Results;
            tab.notice = Some(REVIEW_AGAIN.into());
        }
    }
}

impl Investigation {
    pub(super) fn busy(&self) -> bool {
        self.job.is_some() || self.run.as_ref().is_some_and(|run| run.pending() > 0)
    }

    fn cancel_check(&mut self) {
        self.pending_send = None;
        if let Some(token) = self.job.take() {
            token.cancel();
        }
    }

    fn stop(&mut self) {
        self.cancel_check();
        if let Some(run) = self.run.as_mut() {
            run.stop();
            self.sync();
        }
        self.poll = None;
        self.notice = Some("Stopped. Completed results are still available.".into());
    }

    pub(super) fn leave(&mut self) {
        self.fields = None;
        if self.busy() {
            self.stop();
        }
        if !matches!(self.page, Page::Compare | Page::Clarification(_)) {
            self.page = Page::Results;
        }
    }

    fn start(&mut self, result: Result<Run, String>, text: String, cx: &mut Context<Shell>) {
        let run = match result {
            Ok(run) => run,
            Err(e) => {
                self.notice = Some(e);
                return;
            }
        };
        self.selected.clear();
        self.expanded_origins.clear();
        self.citation = None;
        self.task = None;
        self.graph = None;
        self.inspect_focus = None;
        self.expanded_coverage.clear();
        self.coverage_list = VirtualListState::measured(run.databases().len());
        self.text = text;
        self.run = Some(run);
        self.sync();
        self.poll_results(None, cx);
    }

    fn poll_results(&mut self, focus: Option<usize>, cx: &mut Context<Shell>) {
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
                        if let Some(db) = focus {
                            tab.scroll_to_matches(db);
                        }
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

    fn scroll_to_matches(&self, db: usize) {
        if let Ok(at) = self.entries.binary_search(&(db, 0)) {
            self.list.scroll_to(at);
        }
    }

    fn sync(&mut self) {
        let Some(run) = &self.run else { return };
        self.entries.clear();
        for (db, result) in run.databases().iter().enumerate() {
            if let Some(report) = &result.report {
                self.entries
                    .extend((0..report.hits.len()).map(|hit| (db, hit)));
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

    fn check_search(&mut self, request: SearchRequest, cx: &mut Context<Self>) {
        if !showing(&self.route) {
            return;
        }
        self.fleet.check_investigation_selection(false);
        let Some(Tool::Investigation(tab)) = &mut self.fleet.tool else {
            return;
        };
        if tab.stale || !matches!(tab.page, Page::Results) {
            return;
        }
        if !matches!(request, SearchRequest::Local)
            && (!tab.unavailable.is_empty() || self.fleet.table.selected().len() != tab.rows.len())
        {
            tab.notice = Some(
                "Select the databases again in Fleet before reviewing search by meaning.".into(),
            );
            cx.notify();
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
        tab.fields = None;
        tab.notice = None;
        // Review the same checked files with the watcher's latest history.
        // Keep the original rows and completed results frozen.
        let selected = match &request {
            SearchRequest::Local => tab.rows.clone(),
            SearchRequest::Review => self.fleet.table.targets(),
            SearchRequest::Send(p) => {
                tab.pending_send = Some(p.clone());
                Vec::new()
            }
        };
        let overrides = tab.overrides.clone();
        let token = CancelToken::new();
        tab.job = Some(token.clone());
        let settings = self.persist.store.clone();
        let secrets = cx
            .try_global::<AppSecrets>()
            .cloned()
            .unwrap_or_else(AppSecrets::memory);
        let stop = token.clone();
        let query = text.clone();
        let client = tab.client.clone();
        let read = async move {
            match request {
                SearchRequest::Send(p) => {
                    let run = p
                        .submit(
                            settings.as_ref().map(|s| s.store_path()).as_deref(),
                            client,
                            stop,
                        )
                        .map_err(|_| REVIEW_AGAIN.to_owned())?;
                    Ok((SearchOutcome::Send(run), false))
                }
                SearchRequest::Local => {
                    let (targets, failed) =
                        context_search::refresh(selected, settings.as_ref(), &overrides);
                    Ok((SearchOutcome::Local(targets), failed))
                }
                SearchRequest::Review => {
                    let (targets, failed) =
                        context_search::refresh(selected, settings.as_ref(), &overrides);
                    let rows = targets.iter().map(|t| t.row.clone()).collect::<Vec<_>>();
                    let plan =
                        meaning::check(&rows, settings.as_ref(), secrets.secrets.as_ref(), &stop);
                    Ok((
                        SearchOutcome::Disclosure(Proposal::new(targets, &query, plan)?),
                        failed,
                    ))
                }
            }
        };
        cx.spawn(async move |this, cx| {
            if token.is_cancelled() {
                return;
            }
            let result = cx.background_spawn(read).await;
            this.update(cx, |s, cx| {
                s.fleet.check_investigation_selection(false);
                let settings = s.persist.store.as_ref().map(|store| store.store_path());
                if token.is_cancelled() || !showing(&s.route) {
                    return;
                }
                let Some(Tool::Investigation(tab)) = &mut s.fleet.tool else {
                    return;
                };
                tab.job = None;
                tab.pending_send = None;
                if tab.stale || !matches!(tab.page, Page::Results) {
                    return;
                }
                let (outcome, failed) = match result {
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
                if !matches!(outcome, SearchOutcome::Local(_))
                    && (!tab.unavailable.is_empty()
                        || s.fleet.table.selected().len() != tab.rows.len()
                        || text != tab.query.read(cx).text())
                {
                    tab.notice = Some(REVIEW_AGAIN.into());
                    cx.notify();
                    return;
                }
                match outcome {
                    SearchOutcome::Disclosure(p) => {
                        // A writer may have come and gone while preparing the disclosure.
                        if s.fleet
                            .table
                            .targets()
                            .iter()
                            .zip(p.targets())
                            .any(|(row, target)| row.saw_writer_since(&target.row))
                        {
                            tab.notice = Some(REVIEW_AGAIN.into());
                        } else {
                            tab.page = Page::Consent(p);
                        }
                    }
                    SearchOutcome::Send(run) => {
                        tab.start(Ok(run), text, cx);
                    }
                    SearchOutcome::Local(mut targets) => {
                        // A returned path still needs a new selection.
                        for (&i, status) in &tab.unavailable {
                            targets[i] = Target::from(tab.rows[i].clone());
                            targets[i].row.status = status.clone();
                        }
                        let run = Run::start(targets, settings.as_deref(), &text);
                        tab.start(run, text, cx);
                    }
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
        if tab.stale || proposal.plan().models().is_empty() {
            return;
        }
        if proposal.text() != tab.query.read(cx).text() {
            tab.notice = Some("The text changed. Review the new search before sending.".into());
            tab.page = Page::Results;
        } else if let Page::Consent(p) = std::mem::replace(&mut tab.page, Page::Results) {
            self.check_search(SearchRequest::Send(p), cx);
        }
        cx.notify();
    }
}
