//! The namespace pill's list and the engine settings viewer (issue #35), and
//! the `SHOW` actions.
//!
//! When a database's Query tab is made, [`NamespaceState::new`] loads the
//! namespaces the store reports (`SHOW DATABASES`) and the engine's settings
//! (`SHOW SETTINGS`) in one job on the session's thread
//! ([`relatitor_core::query::show::load`]), with the default timeout and the
//! session's own safe mode. Until it ends, or when it fails, the pill offers
//! every namespace the app knows. App sessions open with the ontology preview
//! on (ADR-0035), so the store lists `system_ontologies`, and the pill says the
//! preview is on.
//!
//! The settings viewer ([`settings_viewer`]) is a second section of the same
//! popover: read-only, with a search field.
//!
//! The actions `show.databases`, `show.indexes`, `show.constraints`,
//! `show.functions` and `show.procedures` load their statement into the Query
//! tab and run it under the tab's guardrails; `show.settings` opens the
//! popover on the settings viewer (ADR-0007). The statements are the core's
//! constants ([`ShowCommand`]); the app builds no Cypher.

pub(in crate::shell) mod settings_viewer;

use gpui::{
    Action, AppContext as _, Context, Entity, Focusable as _, InteractiveElement, Subscription,
    Window, actions,
};
use relatitor_core::query::RunKind;
use relatitor_core::query::show::{
    self, EngineSetting, NamespaceChoice, NamespaceEntry, ShowCommand,
};
use relatitor_core::session::{Params, RunOptions, SessionError};
use relatitor_core::shell::{DatabaseId, OpenDatabase};

pub use settings_viewer::settings_section;

use super::state::ToolbarPopover;
use crate::icons::Icon;
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::ui::text_input::TextInput;

actions!(
    show,
    [
        /// `SHOW DATABASES`: the namespaces the store has.
        ShowDatabases,
        /// `SHOW SETTINGS`: the engine's settings, in the settings viewer.
        ShowSettings,
        /// `SHOW INDEXES`.
        ShowIndexes,
        /// `SHOW CONSTRAINTS`.
        ShowConstraints,
        /// `SHOW FUNCTIONS`.
        ShowFunctions,
        /// `SHOW PROCEDURES`.
        ShowProcedures,
    ]
);

/// Registers the `SHOW` actions. Listed in `shell::registry::PROVIDERS`. None
/// has a shortcut; the shortcut map is issue #36.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    fn entry<A: Action + Default>(id: &'static str, command: ShowCommand) -> ActionEntry {
        ActionEntry::new::<A>(
            id,
            command.title(),
            ActionScope::Database,
            MapsTo::Relate(command.statement()),
        )
    }
    r.register(entry::<ShowDatabases>(
        "show.databases",
        ShowCommand::Databases,
    ))?;
    r.register(entry::<ShowSettings>(
        "show.settings",
        ShowCommand::Settings,
    ))?;
    r.register(entry::<ShowIndexes>("show.indexes", ShowCommand::Indexes))?;
    r.register(entry::<ShowConstraints>(
        "show.constraints",
        ShowCommand::Constraints,
    ))?;
    r.register(entry::<ShowFunctions>(
        "show.functions",
        ShowCommand::Functions,
    ))?;
    r.register(entry::<ShowProcedures>(
        "show.procedures",
        ShowCommand::Procedures,
    ))
}

/// What the namespaces and settings load gives.
type Loaded = (Vec<NamespaceEntry>, Vec<EngineSetting>);

/// One database's namespaces and engine settings, kept in its Query tab.
pub struct NamespaceState {
    runner: Entity<QueryRunner<Loaded>>,
    /// The namespaces the store reported, in its order. `None` until the load
    /// ends, and after it fails.
    pub entries: Option<Vec<NamespaceEntry>>,
    /// The engine's settings, in the engine's order. Empty until the load
    /// ends.
    pub settings: Vec<EngineSetting>,
    /// The settings viewer's search field.
    pub search: Entity<TextInput>,
    /// Why the load failed.
    pub error: Option<SessionError>,
    _subscriptions: Vec<Subscription>,
}

impl NamespaceState {
    /// The namespaces and settings of `db`, loading at once.
    pub fn new(db: &OpenDatabase, cx: &mut Context<Shell>) -> Self {
        let id = db.id();
        let runner = cx.new(|_| QueryRunner::<Loaded>::new());
        let search = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Search settings")
                .leading_icon(Icon::Search)
                .clearable(true)
        });
        let subscriptions = vec![
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    loaded(shell, id, cx);
                }
            }),
            // The list follows the search as it is typed.
            cx.observe(&search, |_, _, cx| cx.notify()),
        ];
        if let Some(session) = db.session() {
            let options = RunOptions::background(session.safe_mode());
            let refused = runner.update(cx, |runner, cx| {
                runner.start(cx, || show::load(session, options))
            });
            if refused.is_err() {
                log::warn!("namespaces: a new runner refused to start");
            }
        }
        Self {
            runner,
            entries: None,
            settings: Vec::new(),
            search,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// Whether the load is still running.
    pub fn is_loading(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    /// The text in the settings search field.
    pub fn needle<'a>(&self, cx: &'a gpui::App) -> &'a str {
        self.search.read(cx).text()
    }

    /// What the popover's settings viewer draws.
    pub fn viewer<'a>(&'a self, cx: &'a gpui::App) -> settings_viewer::SettingsViewer<'a> {
        settings_viewer::SettingsViewer {
            settings: &self.settings,
            error: self.error.as_ref(),
            loading: self.is_loading(cx),
            search: &self.search,
            needle: self.needle(cx),
            max_height: settings_viewer::LIST_HEIGHT,
        }
    }
}

/// What the namespace pill offers: the namespaces the store reported, or
/// every one the app knows before the load ends or when it failed.
pub fn choices(state: &NamespaceState) -> Vec<NamespaceChoice> {
    show::namespace_choices(state.entries.as_deref(), &state.settings)
}

/// The load ended: keep what it read, or why it failed.
fn loaded(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.query.get_mut(id) else {
        return;
    };
    let state = &mut tab.namespaces;
    let (run, result) = state.runner.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    match (run, result) {
        (RunState::Finished { .. }, Some((entries, settings))) => {
            state.entries = Some(entries);
            state.settings = settings;
            state.error = None;
        }
        (RunState::Failed(err), _) => state.error = Some(err),
        (RunState::TimedOut { limit }, _) => state.error = Some(SessionError::TimedOut { limit }),
        (RunState::Cancelled, _) => state.error = Some(SessionError::Cancelled),
        _ => return,
    }
    cx.notify();
}

/// `element` with the handlers of the `SHOW` actions for database `id`. On
/// the Query tab's root element, so they act on the Query tab showing.
pub fn on_actions<E: InteractiveElement>(el: E, id: DatabaseId, cx: &mut Context<Shell>) -> E {
    el.on_action(cx.listener(move |shell, _: &ShowDatabases, _, cx| {
        shell.run_show(id, ShowCommand::Databases, cx)
    }))
    .on_action(cx.listener(move |shell, _: &ShowSettings, window, cx| {
        shell.show_engine_settings(id, window, cx)
    }))
    .on_action(cx.listener(move |shell, _: &ShowIndexes, _, cx| {
        shell.run_show(id, ShowCommand::Indexes, cx)
    }))
    .on_action(cx.listener(move |shell, _: &ShowConstraints, _, cx| {
        shell.run_show(id, ShowCommand::Constraints, cx)
    }))
    .on_action(cx.listener(move |shell, _: &ShowFunctions, _, cx| {
        shell.run_show(id, ShowCommand::Functions, cx)
    }))
    .on_action(cx.listener(move |shell, _: &ShowProcedures, _, cx| {
        shell.run_show(id, ShowCommand::Procedures, cx)
    }))
}

impl Shell {
    /// Loads `command`'s statement into database `id`'s Query tab and runs it
    /// under the tab's guardrails. A statement already running refuses it, as
    /// Run does, and the editor keeps the new text.
    pub(crate) fn run_show(
        &mut self,
        id: DatabaseId,
        command: ShowCommand,
        cx: &mut Context<Shell>,
    ) {
        self.open_in_query(id, command.statement().to_owned(), Params::new(), cx);
        self.run_query(id, RunKind::Run, cx);
    }

    /// Opens database `id`'s namespace popover, where the settings viewer is,
    /// with the focus in its search field.
    pub(crate) fn show_engine_settings(
        &mut self,
        id: DatabaseId,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        tab.popover = Some(ToolbarPopover::Namespace);
        tab.guardrail_error = None;
        let handle = tab.namespaces.search.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
