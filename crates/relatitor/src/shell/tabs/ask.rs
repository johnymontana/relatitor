//! A thread belongs to an open database. Its tab and the global panel share
//! that thread, never the Query editor or its results (#61, ADR-0032).
mod correction;
mod preview;
#[cfg(test)]
mod tests;
mod view;
pub(in crate::shell) use view::{panel, render};

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler, Focusable, InteractiveElement, Task,
    Window, actions,
};
use relatitor_core::ask::{Answer, Conversation, Outcome, Turn};
use relatitor_core::graph::{
    GraphModel,
    result_view::graph_of,
    style::{Colouring, slot_map},
};
use relatitor_core::model::{ModelClient, ProviderClient};
use relatitor_core::provider::AskReadiness;
use relatitor_core::settings::{AiDataSwitches, ModelChoice};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, PreferencesState, Scope};

use super::query::views::table::ResultTable;
use crate::services::AppSecrets;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::shell::{Shell, keys, provider_settings::ProviderFocus};
use crate::ui::text_input::{InputEvent, TextInput};
use preview::SendIntent;

actions!(
    ask,
    [
        ExplainFailure,
        CancelCorrection,
        ReplaceInEditor,
        NewQuestion,
        SendQuestion,
        StopAsk,
        ToggleStarterSchema,
        ReviewContext,
        ReviewWrite
    ]
);

pub(in crate::shell) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(
        cx.listener(|this, _: &ExplainFailure, window, cx| this.explain_failure(window, cx)),
    )
    .on_action(
        cx.listener(|this, _: &CancelCorrection, window, cx| this.cancel_correction(window, cx)),
    )
    .on_action(
        cx.listener(|this, _: &ReplaceInEditor, window, cx| this.replace_in_editor(window, cx)),
    )
    .on_action(cx.listener(|this, _: &NewQuestion, _, cx| this.new_question(cx)))
    .on_action(cx.listener(|this, _: &StopAsk, _, cx| this.stop_ask(cx)))
    .on_action(cx.listener(|this, _: &SendQuestion, _, cx| this.send_question(cx)))
    .on_action(cx.listener(|this, _: &ReviewContext, _, cx| this.review_ask_context(cx)))
    .on_action(cx.listener(|this, _: &ReviewWrite, _, cx| this.review_ask_write(cx)))
}

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<ExplainFailure>(
        "query.explain_failure",
        "Explain a failed query in Ask",
        ActionScope::Sidebar,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<CancelCorrection>(
        "ask.cancel_correction",
        "Cancel the Query correction",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<ReplaceInEditor>(
        "ask.replace_in_editor",
        "Replace in editor with the checked correction",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<ToggleStarterSchema>(
        "ask.toggle_starter_schema",
        "Show or hide the schema behind Ask starter questions",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<ReviewContext>(
        "ask.review_context",
        "Review Ask context",
        ActionScope::Database,
        MapsTo::Relate("db.ontology.get · db.schema.* · SHOW INDEXES · MATCH"),
    ))?;
    registry.register(ActionEntry::new::<ReviewWrite>(
        "ask.review_write",
        "Review the generated write in edit mode",
        ActionScope::Database,
        MapsTo::Relate("EXPLAIN"),
    ))?;
    registry.register(ActionEntry::new::<NewQuestion>(
        "ask.new",
        "Ask a new question",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<StopAsk>(
        "ask.stop",
        "Stop Ask",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(
        ActionEntry::new::<SendQuestion>(
            "ask.send",
            "Send the question in Ask",
            ActionScope::Database,
            MapsTo::Relate("EXPLAIN"),
        )
        .shortcut(
            keys("cmd-enter", "ctrl-enter"),
            Some("AskComposer > TextInput"),
            keys("⌘↵", "Ctrl+Enter"),
        ),
    )
}

#[derive(Default)]
pub(in crate::shell) struct AskTabs {
    threads: HashMap<DatabaseId, Thread>,
    correction: Option<correction::Correction>,
    picking: bool,
    settings_return: Option<(DatabaseId, Scope)>,
    #[cfg(test)]
    client: Option<Arc<dyn ModelClient>>,
}

#[derive(Clone, Copy)]
enum Composer<'a> {
    Ordinary(&'a Thread),
    Correction(&'a correction::Correction),
}

impl<'a> Composer<'a> {
    fn thread(self) -> &'a Thread {
        match self {
            Self::Ordinary(t) => t,
            Self::Correction(c) => &c.composer,
        }
    }
}

impl AskTabs {
    fn selected(&self, id: DatabaseId) -> Option<Composer<'_>> {
        self.correction(id)
            .map(Composer::Correction)
            .or_else(|| self.threads.get(&id).map(Composer::Ordinary))
    }

    fn composer(&self, id: DatabaseId) -> Option<&Thread> {
        self.selected(id).map(Composer::thread)
    }

    fn composer_mut(&mut self, id: DatabaseId) -> Option<&mut Thread> {
        self.composer_parts_mut(id).map(|(thread, _)| thread)
    }

    fn composer_parts_mut(
        &mut self,
        id: DatabaseId,
    ) -> Option<(&mut Thread, Option<&mut correction::Comparison>)> {
        if let Some(c) = self.correction.as_mut().filter(|c| c.id == id) {
            Some((&mut c.composer, Some(&mut c.comparison)))
        } else {
            Some((self.threads.get_mut(&id)?, None))
        }
    }

    pub fn showing_graph(&self, id: DatabaseId) -> bool {
        self.composer(id).is_some_and(|thread| thread.graph)
    }

    pub fn drop_for(&mut self, id: DatabaseId) {
        self.end_correction(id);
        self.threads.remove(&id);
    }
}

struct Running {
    turn: Turn,
    switches: Option<AiDataSwitches>,
    snapshot: std::time::SystemTime,
    saved_choice: Option<ModelChoice>,
    _timer: Task<()>,
}

struct Thread {
    field: Entity<TextInput>,
    conversation: Conversation,
    choice: Option<ModelChoice>,
    questions: Vec<String>,
    running: Option<Running>,
    review: Option<preview::Review>,
    answer: Option<Answer>,
    table: Option<Entity<ResultTable>>,
    graph: bool,
    expanded: Option<usize>,
    show_diagnostics: bool,
    show_starter_schema: bool,
    controls_scroll: gpui::ScrollHandle,
    notice: Option<String>,
}

impl Thread {
    fn ordinary(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let thread = Self::new(cx);
        cx.subscribe(&thread.field, move |shell, field, _: &InputEvent, cx| {
            if let Some(thread) = shell.ask.threads.get_mut(&id)
                && thread.field == field
            {
                // A sent question owns its text. Edits now belong to the next draft.
                thread.review = None;
                cx.notify();
            }
        })
        .detach();
        thread
    }

    fn new(cx: &mut Context<Shell>) -> Self {
        let field = cx.new(|cx| {
            TextInput::new(cx)
                .multiline()
                .placeholder("Ask about this database…")
        });
        Self {
            field,
            conversation: Conversation::default(),
            choice: None,
            questions: Vec::new(),
            running: None,
            review: None,
            answer: None,
            table: None,
            graph: false,
            expanded: None,
            show_diagnostics: false,
            show_starter_schema: false,
            controls_scroll: gpui::ScrollHandle::new(),
            notice: None,
        }
    }

    fn ready_text<'a>(&self, cx: &'a gpui::App) -> Option<&'a str> {
        let input = self.field.read(cx);
        let text = input.text().trim();
        (!input.composing() && !text.is_empty()).then_some(text)
    }

    /// Append even when some of the draft is selected. Use the composer's
    /// normal edit path for undo, caret reveal and input notifications.
    fn insert_starter(&self, question: &str, window: &mut Window, cx: &mut Context<Shell>) {
        window.focus(&self.field.focus_handle(cx), cx);
        self.field.update(cx, |input, cx| {
            if input.composing() {
                return;
            }
            let text = input.text();
            let end = text.encode_utf16().count();
            let separator = if text.is_empty() || text.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            input.replace_text_in_range(
                Some(end..end),
                &format!("{separator}{question}"),
                window,
                cx,
            );
        });
    }

    fn stop(&mut self) {
        self.review = None;
        if let Some(running) = self.running.take() {
            running.turn.cancel();
            self.notice = Some("Stopped.".into());
        }
    }
}

fn choice(shell: &Shell) -> Option<ModelChoice> {
    shell.provider.choice(shell.persist.store.as_ref())
}

fn sharing(shell: &Shell, id: DatabaseId) -> Option<AiDataSwitches> {
    let db = shell.route.workspace().get(id)?;
    let PreferencesState::Loaded(prefs) = db.preferences() else {
        return None;
    };
    Some(prefs.ai_data)
}

pub(in crate::shell) fn visible(shell: &Shell) -> bool {
    shell.route.is_showing(DatabaseTab::Ask) || shell.route.ask_open()
}

pub fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    let id = shell.route.workspace().active_id();
    let showing = visible(shell);
    shell.invalidate_correction();
    for (key, thread) in &mut shell.ask.threads {
        if id != Some(*key) {
            thread.stop();
        } else if !showing {
            thread.review = None;
        }
    }
    if !showing {
        if let Some(correction) = &mut shell.ask.correction {
            correction.composer.review = None;
        }
        return;
    }
    let Some(db) = shell
        .route
        .workspace()
        .active()
        .filter(|d| d.state() == &OpenState::Open)
    else {
        return;
    };
    let id = db.id();
    let replaced = db.session().is_some_and(|session| {
        shell
            .ask
            .threads
            .get(&id)
            .is_some_and(|t| !t.conversation.belongs_to(session))
    });
    if replaced {
        shell.ask.drop_for(id);
        shell.set_graph(id, DatabaseTab::Ask, GraphModel::new(), cx);
    }
    if shell.ask.correction(id).is_none() {
        let thread = shell
            .ask
            .threads
            .entry(id)
            .or_insert_with(|| Thread::ordinary(id, cx));
        if replaced {
            thread.notice = Some("The database session changed. Start a new question.".to_owned());
        }
    }
    if shell.ask.composer(id).is_some_and(|t| t.review.is_some()) {
        preview::refresh(shell, id, cx);
    }
}

impl Shell {
    pub(in crate::shell) fn prepare_ask_provider(&mut self, cx: &mut Context<Self>) {
        if !self.can_return_to_ask() {
            self.ask.settings_return = None;
        }
        let target = self
            .workspace()
            .active()
            .filter(|db| db.state() == &OpenState::Open && visible(self))
            .map(|db| db.id());
        self.prepare_provider(target, cx);
    }

    pub(in crate::shell) fn can_return_to_ask(&self) -> bool {
        self.route.scope() == Scope::Settings
            && self
                .ask
                .settings_return
                .is_some_and(|(id, _)| self.workspace().active_id() == Some(id))
    }

    fn open_ask_provider_settings(
        &mut self,
        id: DatabaseId,
        field: ProviderFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask
            .settings_return
            .get_or_insert((id, self.route.scope()));
        self.show_model_settings(cx);
        self.focus_provider_field(field, window, cx);
    }

    pub(in crate::shell) fn return_to_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_return_to_ask() {
            return;
        }
        let Some((id, scope)) = self.ask.settings_return.take() else {
            return;
        };
        self.navigate(cx, |route| {
            match scope {
                Scope::Database => route.show_database(),
                Scope::Fleet => route.show_fleet(),
                Scope::Settings => (),
            }
            if !route.is_showing(DatabaseTab::Ask) && !route.ask_open() {
                route.toggle_ask();
            }
        });
        if let Some(thread) = self.ask.composer(id) {
            window.focus(&thread.field.focus_handle(cx), cx);
        }
    }

    pub(in crate::shell) fn new_question(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.route.workspace().active_id() else {
            return;
        };
        if !visible(self) {
            self.select_tab(DatabaseTab::Ask, cx);
        }
        self.ask.end_correction(id);
        self.ask.threads.insert(id, Thread::ordinary(id, cx));
        self.set_graph(id, DatabaseTab::Ask, GraphModel::new(), cx);
        cx.notify();
    }

    fn toggle_starter_schema(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(thread) = self.ask.threads.get_mut(&id) {
            thread.show_starter_schema = !thread.show_starter_schema;
            cx.notify();
        }
    }

    pub(in crate::shell) fn stop_ask(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.route.workspace().active_id()
            && let Some(thread) = self.ask.composer_mut(id)
        {
            thread.stop();
            cx.notify();
        }
    }

    pub(in crate::shell) fn send_question(&mut self, cx: &mut Context<Self>) {
        if !visible(self) {
            self.select_tab(DatabaseTab::Ask, cx);
            return;
        }
        let (Some(id), Some(model)) = (self.workspace().active_id(), choice(self)) else {
            return;
        };
        let AskReadiness::Ready(model) = self.provider.readiness(id, Some(&model)) else {
            return;
        };
        let Some(secrets) = cx.try_global::<AppSecrets>() else {
            return;
        };
        let client = Arc::new(ProviderClient::new(model.provider, secrets.secrets.clone()));
        #[cfg(test)]
        let client = self.ask.client.clone().unwrap_or(client);
        self.start_question(model.clone(), client, cx);
    }

    fn start_question(
        &mut self,
        model: ModelChoice,
        client: Arc<dyn ModelClient>,
        cx: &mut Context<Self>,
    ) {
        let Some(db) = self.route.workspace().active() else {
            return;
        };
        let id = db.id();
        let Some(session) = db.session() else { return };
        let Some(switches) = sharing(self, id) else {
            return;
        };
        let options = self.ask_guardrails(id).run_options();
        let saved_choice = choice(self);
        let Some((thread, comparison)) = self.ask.composer_parts_mut(id) else {
            return;
        };
        let ordinary = comparison.is_none();
        let Some(intent) =
            thread.take_send_intent(ordinary, session, &model, switches, options, cx)
        else {
            return;
        };
        if let Some(comparison) = comparison
            && comparison.capture(&self.query, id, cx).is_none()
        {
            return;
        }
        let turn = match intent {
            SendIntent::Correction(review) => {
                let Ok(turn) = review.check(client) else {
                    return;
                };
                turn
            }
            SendIntent::Question(preview) => {
                if thread.choice.as_ref() != Some(&model) {
                    thread.conversation = Conversation::default();
                    thread.questions.clear();
                }
                thread.choice = Some(model);
                thread.field.update(cx, |input, cx| input.set_text("", cx));
                thread.questions.push(preview.question().text.clone());
                thread.table = None;
                thread.graph = false;
                preview.start(client)
            }
        };
        thread.expanded = None;
        thread.show_diagnostics = false;
        thread.answer = None;
        thread.notice = None;
        let owner = thread.field.entity_id();
        let timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(25))
                    .await;
                if !this
                    .update(cx, |shell, cx| shell.poll_ask(id, owner, cx))
                    .unwrap_or(false)
                {
                    break;
                }
            }
        });
        thread.running = Some(Running {
            turn,
            switches: ordinary.then_some(switches),
            snapshot: session.snapshot_time(),
            saved_choice,
            _timer: timer,
        });
        if ordinary {
            self.set_graph(id, DatabaseTab::Ask, GraphModel::new(), cx);
        }
        cx.notify();
    }

    pub(in crate::shell) fn review_ask_write(&mut self, cx: &mut Context<Self>) {
        let Some(db) = self.route.workspace().active() else {
            return;
        };
        let id = db.id();
        let Some(answer) = self
            .ask
            .composer(id)
            .and_then(|thread| thread.answer.as_ref())
        else {
            return;
        };
        if !matches!(answer.outcome, Ok(Outcome::NeedsApproval))
            || !db
                .session()
                .is_some_and(|s| answer.conversation.belongs_to(s))
        {
            return;
        }
        let Some(draft) = answer.trace.final_draft().cloned() else {
            return;
        };
        let options = answer.trace.options;
        self.ask.end_correction(id);
        self.activate_database(id, cx);
        self.switch_edit(
            Some(crate::shell::edit::review::Proposal::Ask(draft, options)),
            cx,
        );
    }

    fn open_ask_in_query(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(answer) = self.ask.threads.get(&id).and_then(|t| t.answer.as_ref()) else {
            return;
        };
        let Some(draft) = answer.trace.final_draft().cloned() else {
            return;
        };
        let namespace = answer.trace.options.namespace;
        self.open_in_query(id, draft.statement, draft.params, cx);
        self.set_query_namespace(id, namespace, cx);
    }

    fn poll_ask(&mut self, id: DatabaseId, owner: gpui::EntityId, cx: &mut Context<Self>) -> bool {
        let switches = sharing(self, id);
        let current = choice(self);
        let session = self
            .route
            .workspace()
            .active()
            .filter(|db| db.id() == id)
            .and_then(|db| db.session());
        let Some((thread, comparison)) = self
            .ask
            .composer_parts_mut(id)
            .filter(|(t, _)| t.field.entity_id() == owner)
        else {
            return false;
        };
        let Some(running) = thread.running.as_mut() else {
            return false;
        };
        let Some(session) = session.filter(|s| {
            s.snapshot_time() == running.snapshot
                && running.switches.is_none_or(|sent| Some(sent) == switches)
                && running.saved_choice == current
        }) else {
            thread.stop();
            cx.notify();
            return false;
        };
        let before = running.turn.progress();
        let Some(answer) = running.turn.try_take(session) else {
            if running.turn.progress() != before {
                cx.notify();
            }
            return true;
        };
        thread.running = None;
        thread.conversation = answer.conversation.clone();
        let mut graph = None;
        if let Ok(Outcome::Rows(rows)) = &answer.outcome {
            let db = self.route.workspace().get(id).expect("active session");
            let prefs = match db.preferences() {
                PreferencesState::Loaded(p) => Some(p.as_ref()),
                _ => None,
            };
            let colouring = Colouring::Auto.resolve(db.is_composed());
            graph = Some(graph_of(&rows.graph(), prefs, colouring).model);
            let weak = cx.entity().downgrade();
            let table = cx.new(|cx| ResultTable::new(rows.clone(), id, weak, cx));
            if let Some(colours) = db.label_colours() {
                table.update(cx, |table, cx| {
                    table.set_slots(std::rc::Rc::new(slot_map(colours)), cx)
                });
            }
            thread.table = Some(table);
        } else if answer.outcome.is_err() {
            thread.expanded = Some(answer.trace.attempts.len());
        }
        if let Some(comparison) = comparison
            && let Some(draft) = answer.trace.final_draft()
        {
            comparison.complete(draft);
        }
        thread.answer = Some(answer);
        if let Some(graph) = graph {
            self.set_graph(id, DatabaseTab::Ask, graph, cx);
        }
        cx.notify();
        false
    }
}
