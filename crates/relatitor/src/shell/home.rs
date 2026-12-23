//! Fleet home (#77). The GPUI thread handles interaction and the current
//! snapshot. A single background watcher owns discovery while Fleet is visible.

pub(super) mod across;
pub(super) mod compare;
pub(super) mod compose;
pub(super) mod content;
pub(super) mod context;
pub(super) mod demo_workspace;
pub(super) mod investigation;
pub(super) mod maintenance;
pub(super) mod review;
mod setup;
pub(super) mod table;
mod view;

use gpui::{
    Context, Entity, Focusable, PathPromptOptions, Subscription, Task, actions, prelude::*, px,
};
use relatitor_core::fleet::{Row, Snapshot, Sources, Status, Watcher, table::Table};
use relatitor_core::settings::{FleetEdit, FleetPreferences, Guardrails, StoreIdentity};
use relatitor_core::shell::{Route, Scope};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Shell;
use super::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::virtual_list::VirtualListState;
pub use view::home;

actions!(fleet, [WatchFolder, Reveal, Compare, QueryAcross, Tag]);

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Fleet;
    use MapsTo::AppOnly;
    r.register(ActionEntry::new::<WatchFolder>(
        "fleet.watch_folder",
        "Watch a folder…",
        Fleet,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<Reveal>(
        "fleet.reveal",
        "Reveal the previewed database",
        Fleet,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<Compare>(
        "fleet.compare",
        "Compare selected databases",
        Fleet,
        MapsTo::Relate("db.schema.* · SHOW INDEXES · SHOW CONSTRAINTS · MATCH"),
    ))?;
    r.register(ActionEntry::new::<QueryAcross>(
        "fleet.query_across",
        "Query across selected databases",
        Fleet,
        AppOnly,
    ))?;
    r.register(ActionEntry::new::<Tag>(
        "fleet.tag",
        "Tag selected databases",
        Fleet,
        AppOnly,
    ))
}

pub fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    let this = context::on_actions(content::on_actions(this, cx), cx);
    let this = investigation::on_actions(this, cx);
    let this = demo_workspace::on_actions(this, cx);
    let this = review::on_actions(this, cx);
    let this = compose::on_actions(this, cx);
    maintenance::on_actions(across::on_actions(this, cx), cx)
        .on_action(cx.listener(|shell, _: &WatchFolder, _, cx| shell.watch_dialog(cx)))
        .on_action(cx.listener(|shell, _: &Reveal, _, cx| shell.reveal_preview(cx)))
        .on_action(
            cx.listener(|shell, _: &Compare, _, cx| shell.fleet.choose(Destination::Compare, cx)),
        )
        .on_action(
            cx.listener(|shell, _: &compare::SwitchToWriter, _, cx| {
                shell.switch_to_writer(None, cx)
            }),
        )
        .on_action(cx.listener(|shell, _: &QueryAcross, _, cx| {
            shell.fleet.choose(Destination::QueryAcross, cx)
        }))
        .on_action(cx.listener(|shell, _: &Tag, window, cx| {
            if shell.fleet.tool.is_none() {
                window.focus(&shell.fleet.tag.read(cx).focus_handle(cx), cx);
            }
        }))
}

pub fn showing(route: &Route) -> bool {
    route.scope() == Scope::Fleet
        || (route.scope() == Scope::Database && route.workspace().is_empty())
}

pub fn recent_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Destination {
    Compare,
    QueryAcross,
    CheckNames,
}

enum Tool {
    Demo(demo_workspace::Panel),
    Investigation(Box<investigation::Investigation>),
    Review(context::Review),
    Maintenance(Box<maintenance::Panel>),
    Compare(compare::CompareTab),
    QueryAcross(Box<across::QueryTab>),
    Compose(Box<compose::Panel>),
}

pub struct Fleet {
    demo_focus: gpui::FocusHandle,
    list_focus: gpui::FocusHandle,
    table: Table,
    list: VirtualListState,
    filter: Entity<TextInput>,
    tag: Entity<TextInput>,
    name: Entity<TextInput>,
    name_for: Option<Row>,
    // Consume each saved context on first sight. Subsequent observations
    // must use Table's live identity and request markers.
    saved: HashMap<StoreIdentity, FleetPreferences>,
    invalidated: HashSet<StoreIdentity>,
    checking: bool,
    review: review::Panel,
    _subscriptions: Vec<Subscription>,
    sources: Sources,
    limits: Guardrails,
    ready: bool,
    loading: bool,
    scanning: bool,
    watcher: Option<Watcher>,
    poll: Option<Task<()>>,
    folders_open: bool,
    notice: Option<String>,
    /// A frozen target list for the chosen tool (#79, #81). Discovery
    /// refreshes must never add databases to an action in progress.
    tool: Option<Tool>,
}

impl Fleet {
    pub fn new(window: &mut gpui::Window, cx: &mut Context<Shell>) -> Self {
        let list_focus = cx.focus_handle();
        let focused = cx.on_focus(&list_focus, window, |shell, _, cx| {
            shell.fleet.reveal_cursor();
            cx.notify();
        });
        let filter = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Filter by name, ontology, path, tag or status")
                .clearable(true)
        });
        let tag = cx.new(|cx| TextInput::new(cx).placeholder("Tag").clearable(true));
        let name = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Context name")
                .clearable(true)
        });
        let corrected = cx.subscribe(&name, |shell, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submitted) {
                shell.correct_name(false, cx);
            }
        });
        let changed = cx.subscribe(&filter, |shell, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Changed) {
                shell.fleet.table.filter(field.read(cx).text());
                shell.fleet.sync_list(cx);
                shell.fleet.reveal_cursor();
                cx.notify();
            }
        });
        let submitted = cx.subscribe(&tag, |shell, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submitted) {
                shell.change_tag(false, cx);
            }
        });
        Self {
            demo_focus: cx.focus_handle(),
            list_focus,
            table: Table::default(),
            list: VirtualListState::fixed(0, px(table::ROW_HEIGHT)),
            filter,
            tag,
            name,
            name_for: None,
            saved: HashMap::new(),
            invalidated: HashSet::new(),
            checking: false,
            review: review::Panel::default(),
            _subscriptions: vec![changed, submitted, corrected, focused],
            sources: Sources::default(),
            limits: Guardrails::default(),
            ready: false,
            loading: false,
            scanning: false,
            watcher: None,
            poll: None,
            folders_open: false,
            notice: None,
            tool: None,
        }
    }

    fn reveal_cursor(&self) {
        if let Some(index) = self.table.cursor() {
            self.list.reveal(index);
        }
    }

    fn sync_list(&mut self, cx: &mut Context<Shell>) {
        let preview = self.table.preview();
        self.review.sync(preview);
        if !preview
            .zip(self.name_for.as_ref())
            .is_some_and(|(row, before)| row.same_store(before))
        {
            self.name_for = preview.cloned();
            self.name.update(cx, |field, cx| {
                field.set_text(
                    preview
                        .and_then(|r| r.context.correction.as_deref())
                        .unwrap_or_default(),
                    cx,
                );
            });
        }
        self.list.set_count(self.table.entries().len());
    }

    fn replace(&mut self, mut snapshot: Snapshot, cx: &mut Context<Shell>) {
        // A snapshot in flight can still have the previous tags.
        for row in &mut snapshot.rows {
            let id = row.identity();
            if let Some(saved) = self.saved.remove(&id) {
                row.restore_context(&id, &saved.context);
            }
            row.tags = self.sources.tags.get(&id).cloned().unwrap_or_default();
        }
        if let Some(Tool::QueryAcross(query)) = &mut self.tool {
            query.refresh(&snapshot.rows);
        }
        let cursor = self.table.cursor();
        self.table.replace(snapshot);
        self.check_investigation_selection(true, cx);
        self.scanning = false;
        self.sync_list(cx);
        if self.table.cursor() != cursor {
            self.reveal_cursor();
        }
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Shell>) {
        if self.sources.recents.is_empty() && self.sources.watched_folders.is_empty() {
            self.watcher = None;
            self.poll = None;
            self.replace(Snapshot::default(), cx);
            return;
        }
        if let Some(watcher) = &self.watcher
            && watcher.update(self.sources.clone())
        {
            return;
        }
        match Watcher::start(self.sources.clone()) {
            Ok(watcher) => self.watcher = Some(watcher),
            Err(e) => {
                self.notice = Some(format!("Could not watch folders. {e}"));
                return;
            }
        }
        self.scanning = true;
        self.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                if this
                    .update(cx, |shell, cx| {
                        let fleet = &mut shell.fleet;
                        if let Some(next) = fleet.watcher.as_ref().and_then(Watcher::take_changed) {
                            shell.receive_fleet(next, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

pub fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    let fleet = &mut shell.fleet;
    if !showing(&shell.route) {
        if let Some(search) = fleet.investigation_mut() {
            search.leave();
        }
        fleet.review.reset();
        fleet.watcher = None;
        fleet.poll = None;
        return;
    }
    if !fleet.ready {
        if fleet.loading {
            return;
        }
        if let Some(store) = shell.persist.store.clone() {
            fleet.loading = true;
            let read =
                cx.background_spawn(
                    async move { (Sources::load(&store), store.fleet_preferences()) },
                );
            cx.spawn(async move |this, cx| {
                let (result, saved) = read.await;
                this.update(cx, |shell, cx| {
                    let fleet = &mut shell.fleet;
                    match saved {
                        Ok(mut prefs) => {
                            fleet.table.restore_reviews(prefs.iter_mut().filter_map(
                                |(id, saved)| {
                                    if id.store_id.is_some() {
                                        return None;
                                    }
                                    saved.review.take().map(|review| (id.path.clone(), review))
                                },
                            ));
                            fleet.saved = prefs;
                            fleet.sync_list(cx);
                        }
                        Err(e) => {
                            fleet.notice = Some(format!("Could not load Fleet preferences. {e}"))
                        }
                    }
                    match result {
                        Ok(sources) => fleet.sources = sources,
                        Err(e) => {
                            if let Some(store) = &shell.persist.store {
                                fleet.sources.settings_path = Some(store.store_path());
                                fleet.sources.watched_folders = store.load_app().watched_folders;
                            }
                            fleet.notice = Some(format!("Could not load Fleet tags. {e}"));
                        }
                    }
                    if let Some(store) = &shell.persist.store {
                        fleet.limits = store.load_app().default_guardrails;
                    }
                    fleet.loading = false;
                    fleet.ready = true;
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        fleet.ready = true;
    }
    let served = shell.serve.fleet_ports();
    if fleet.sources.served != served
        || fleet.sources.recents != shell.recents
        || (fleet.watcher.is_none()
            && (!fleet.sources.watched_folders.is_empty() || !shell.recents.is_empty()))
    {
        fleet.sources.recents = shell.recents.clone();
        fleet.sources.served = served;
        fleet.refresh(cx);
    }
}

impl Shell {
    fn receive_fleet(&mut self, snapshot: Snapshot, cx: &mut Context<Shell>) {
        let fleet = &mut self.fleet;
        let mut before = HashMap::new();
        for row in &fleet.table.snapshot().rows {
            if row.context.checked_at.is_some() {
                before.insert(row.identity(), row.context.state.clone());
            }
        }
        for row in &snapshot.rows {
            let id = row.identity();
            if let Some(saved) = fleet.saved.get(&id) {
                before.insert(id, saved.context.state.clone());
            }
        }
        fleet.replace(snapshot, cx);
        let changed: Vec<_> = fleet
            .table
            .snapshot()
            .rows
            .iter()
            .filter_map(|row| {
                let key = row.identity();
                let observed = row.context.checked_at.is_some()
                    && before
                        .get(&key)
                        .is_some_and(|prior| prior != &row.context.state);
                (observed || fleet.invalidated.contains(&key)).then_some(key)
            })
            .collect();
        for key in &changed {
            if fleet.invalidated.remove(key) {
                fleet.table.invalidate_ontology(key);
            }
        }
        if !changed.is_empty() {
            fleet.sync_list(cx);
            cx.notify();
            self.persist_contexts(changed.into_iter().map(|key| (key, FleetEdit::Check)), cx);
        }
    }

    fn watch_dialog(&mut self, cx: &mut Context<Shell>) {
        if !self.fleet.ready {
            return;
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Watch".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = chosen.await else {
                return;
            };
            this.update(cx, |shell, cx| match result {
                Ok(Some(paths)) => shell.change_folders(paths, false, cx),
                Ok(None) => (),
                Err(e) => {
                    shell.fleet.notice = Some(format!("Could not choose folders. {e}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn change_folders(&mut self, paths: Vec<PathBuf>, remove: bool, cx: &mut Context<Shell>) {
        let folders = &mut self.fleet.sources.watched_folders;
        for path in &paths {
            if remove {
                folders.retain(|p| p != path);
            } else if !folders.contains(path) {
                folders.push(path.clone());
            }
        }
        if let Some(store) = &self.persist.store {
            store.update_app(|app| app.watched_folders = folders.clone());
        }
        self.fleet.notice = None;
        self.fleet.refresh(cx);
        cx.notify();
    }

    fn change_tag(&mut self, remove: bool, cx: &mut Context<Shell>) {
        let fleet = &mut self.fleet;
        let tag = fleet.tag.read(cx).text().trim().to_owned();
        let mut paths = fleet.table.selected().clone();
        if paths.is_empty()
            && let Some(row) = fleet.table.preview()
        {
            paths.insert(row.path.clone());
        }
        if tag.is_empty() || paths.is_empty() {
            fleet.notice = Some("Select a database and enter a tag.".into());
            cx.notify();
            return;
        }
        for path in paths {
            let id = StoreIdentity::new(&path, None);
            let tags = fleet.sources.tags.entry(id.clone()).or_default();
            if remove {
                tags.retain(|t| t != &tag);
            } else if !tags.contains(&tag) {
                tags.push(tag.clone());
            }
            if let Some(store) = &self.persist.store {
                store.save_fleet_tags(&id, tags);
            }
        }
        fleet.tag.update(cx, |field, cx| field.set_text("", cx));
        fleet.notice = None;
        fleet.replace(fleet.table.snapshot().clone(), cx);
        if let Some(watcher) = &fleet.watcher {
            watcher.update(fleet.sources.clone());
        }
    }

    fn reveal_preview(&self, cx: &mut Context<Shell>) {
        if let Some(row) = self.fleet.table.preview() {
            cx.reveal_path(&row.path);
        }
    }

    fn fleet_is_open(&self, path: &Path) -> bool {
        self.workspace()
            .find(path)
            .and_then(|id| self.workspace().get(id))
            .is_some_and(|db| !db.state().is_failed())
    }

    fn open_preview(&mut self, cx: &mut Context<Shell>) {
        let Some(row) = self.fleet.table.preview() else {
            return;
        };
        // An editor in this window can itself be the writer. Reuse its
        // existing session without attempting a second open.
        if row.status == Status::WriterActive && !self.fleet_is_open(&row.path) {
            self.fleet.notice = Some(format!(
                "{} is locked by an active writer. Use the served endpoint if available, or close the writer to open the store.",
                row.name()
            ));
            cx.notify();
            return;
        }
        let path = row.path.clone();
        self.fleet.notice = None;
        self.open_recent(&path, cx);
    }
}

#[cfg(test)]
mod tests;
