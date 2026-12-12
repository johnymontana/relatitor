//! The editor's completion in the Query tab (issue #22).
//!
//! Each Query tab keeps a [`Completion`]: it loads the engine's functions and
//! procedures once (`SHOW FUNCTIONS`, `SHOW PROCEDURES`) when the tab is made.
//! Before each frame, [`sync`] builds the editor's
//! [`CompletionSource`] from the database's catalog in the workspace, those
//! routines and the parameter names (the Params rows and the statement's
//! `$names`), and pushes it into the editor when its fingerprint changed.
//! Push, never pull: the editor never reads the shell, which may be in the
//! middle of an update when the editor runs.

use std::sync::Arc;

use gpui::{AppContext as _, Context, Entity, Subscription};
use relatitor_core::cypher::{CompletionSource, Routines, load_routines};
use relatitor_core::query::parameter_names;
use relatitor_core::session::RunOptions;
use relatitor_core::shell::{DatabaseId, OpenDatabase};

use crate::query_runner::{QueryRunner, RunEvent};
use crate::shell::Shell;
use crate::ui::code_editor::CodeEditor;

/// Called once when a Query tab makes its editor. The editor gets its
/// completion source later, through [`sync`].
pub fn configure(editor: &mut CodeEditor, db: &OpenDatabase, cx: &mut Context<CodeEditor>) {
    let _ = (editor, db, cx);
}

/// What one Query tab keeps for completion: the engine's routines.
pub struct Completion {
    routines: Entity<QueryRunner<Routines>>,
    /// The routines, once loaded. A failed load leaves completion without
    /// functions and procedures, and nothing else changes.
    loaded: Option<Routines>,
    _subscriptions: Vec<Subscription>,
}

impl Completion {
    /// Starts loading the routines of `db`, with the session's own safe mode
    /// (so the store is not opened again) and the default timeout.
    pub fn new(db: &OpenDatabase, cx: &mut Context<Shell>) -> Self {
        let id = db.id();
        let routines = cx.new(|_| QueryRunner::<Routines>::new());
        let subscriptions =
            vec![
                cx.subscribe(&routines, move |shell, runner, event: &RunEvent, cx| {
                    if *event != RunEvent::Done {
                        return;
                    }
                    let loaded = runner.update(cx, |runner, _| runner.take_result());
                    if let Some(tab) = shell.query.get_mut(id) {
                        tab.completion.loaded = loaded;
                    }
                    cx.notify();
                }),
            ];
        if let Some(session) = db.session() {
            let options = RunOptions {
                safe_mode: session.safe_mode(),
                ..RunOptions::default()
            };
            let started = routines.update(cx, |runner, cx| {
                runner.start(cx, || load_routines(session, options))
            });
            if started.is_err() {
                log::warn!("completion: a new runner refused to start");
            }
        }
        Self {
            routines,
            loaded: None,
            _subscriptions: subscriptions,
        }
    }

    /// Whether the routines are still loading.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_loading(&self, cx: &gpui::App) -> bool {
        self.routines.read(cx).is_busy()
    }
}

/// Gives database `id`'s editor what completion offers now, if its Query tab
/// exists and the source changed. Cheap enough to run before every frame.
pub fn sync(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    ensure_catalog(shell, id, cx);
    let (Some(db), Some(tab)) = (shell.route().workspace().get(id), shell.query.get(id)) else {
        return;
    };
    let mut source = db
        .catalog()
        .catalog()
        .map(CompletionSource::from_catalog)
        .unwrap_or_default();
    if let Some(routines) = &tab.completion.loaded {
        source = source.with_routines(routines.clone());
    }
    let editor = tab.editor.read(cx);
    let mut names = parameter_names(editor.text());
    names.extend(tab.params.rows().iter().map(|row| {
        let name = row.name.read(cx).text().trim();
        name.strip_prefix('$').unwrap_or(name).to_owned()
    }));
    let source = source.with_parameters(names);
    if editor.completion_fingerprint() == Some(source.fingerprint()) {
        return;
    }
    let editor = tab.editor.clone();
    editor.update(cx, |editor, cx| {
        editor.set_completion_source(Some(Arc::new(source)), cx)
    });
}

/// Makes sure the catalog of database `id` is loading or loaded, for the
/// labels, types and properties. A stand-in until the Overview offers this
/// to other tabs (issue #197); until then the catalog is the one the
/// Overview loaded, which it does when a database opens on it.
fn ensure_catalog(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let _ = (shell, id, cx);
}

#[cfg(test)]
mod tests;
