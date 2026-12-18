//! A failure starts an isolated, temporary Ask draft shared by the rail and
//! tab. The ordinary draft, answer and graph stay in their own thread.
use super::{AskTabs, Context, DatabaseId, DatabaseTab, Focusable, Outcome, Shell, Thread, Window};
use super::{InputEvent, TextInput};
use crate::shell::tabs::query::QueryTabs;
use gpui::Entity;
use relatitor_core::ask::{Draft, failure_question};
use std::time::SystemTime;

pub(super) struct Correction {
    pub id: DatabaseId,
    snapshot: SystemTime,
    pub composer: Thread,
    pub comparison: Comparison,
}

/// Compare against the editor at submission, even if it changed during EXPLAIN.
#[derive(Default)]
pub(super) struct Comparison {
    editor: String,
    diff: Option<String>,
}

impl Comparison {
    pub(super) fn capture(
        &mut self,
        query: &QueryTabs,
        id: DatabaseId,
        cx: &gpui::App,
    ) -> Option<()> {
        self.editor = query.get(id)?.editor.read(cx).text().to_owned();
        self.diff = None;
        Some(())
    }

    pub(super) fn complete(&mut self, draft: &Draft) {
        self.diff = Some(draft.correction_diff(&self.editor));
    }

    pub(super) fn diff(&self) -> Option<&str> {
        self.diff.as_deref()
    }
}

impl Correction {
    fn edited(&mut self, field: &Entity<TextInput>) {
        if self.composer.field == *field {
            self.composer.stop();
            self.composer.answer = None;
            self.comparison = Comparison::default();
        }
    }
}

impl AskTabs {
    pub(super) fn correction(&self, id: DatabaseId) -> Option<&Correction> {
        self.correction.as_ref().filter(|c| c.id == id)
    }

    pub(in crate::shell) fn end_correction(&mut self, id: DatabaseId) {
        if self.correction(id).is_some() {
            // Dropping the composer cancels its turn and both polling tasks.
            self.correction = None;
        }
    }
}

impl Shell {
    pub(in crate::shell) fn invalidate_correction(&mut self) {
        let Some(c) = &self.ask.correction else {
            return;
        };
        if !self.route.workspace().active().is_some_and(|db| {
            db.id() == c.id
                && db.query_failure().is_some()
                && db
                    .session()
                    .is_some_and(|s| s.snapshot_time() == c.snapshot)
        }) {
            self.ask.end_correction(c.id);
        }
    }

    pub(in crate::shell) fn explain_failure(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_correction();
        let Some(db) = self.route.workspace().active() else {
            return;
        };
        let id = db.id();
        let (Some(session), Some(failure)) = (db.session(), db.query_failure()) else {
            return;
        };
        if !self.route.is_showing(DatabaseTab::Query)
            || self.query.get(id).is_none_or(|t| t.is_busy(cx))
        {
            return;
        }
        let correction = self.ask.correction.get_or_insert_with(|| {
            let question = failure_question(failure);
            let snapshot = session.snapshot_time();
            let thread = Thread::new(cx);
            cx.subscribe(&thread.field, |shell, field, _: &InputEvent, cx| {
                if let Some(c) = &mut shell.ask.correction {
                    c.edited(&field);
                    cx.notify();
                }
            })
            .detach();
            thread.field.update(cx, |f, cx| f.set_text(&question, cx));
            if let Some(ordinary) = self.ask.threads.get_mut(&id) {
                ordinary.stop();
            }
            Correction {
                id,
                snapshot,
                composer: thread,
                comparison: Comparison::default(),
            }
        });
        self.ask.picking = false;
        if !self.route.ask_open() {
            self.route.toggle_ask();
        }
        window.focus(&correction.composer.field.focus_handle(cx), cx);
        cx.notify();
    }

    pub(in crate::shell) fn cancel_correction(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        if self.ask.correction(id).is_some() {
            self.ask.end_correction(id);
            self.select_tab(DatabaseTab::Query, cx);
            if let Some(tab) = self.query.get(id) {
                window.focus(&tab.editor.focus_handle(cx), cx);
            }
        }
    }

    /// The diff must still describe the exact editor text being replaced.
    pub(super) fn checked_replacement(&self, cx: &gpui::App) -> Option<&str> {
        let correction = self.ask.correction.as_ref()?;
        let id = correction.id;
        let answer = correction.composer.answer.as_ref()?;
        let tab = self.query.get(id)?;
        correction.comparison.diff()?;
        if !matches!(answer.outcome, Ok(Outcome::Suggestion))
            || tab.is_busy(cx)
            || tab.editor.read(cx).text() != correction.comparison.editor
        {
            return None;
        }
        Some(&answer.trace.final_draft()?.statement)
    }

    pub(in crate::shell) fn replace_in_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_correction();
        let Some(statement) = self.checked_replacement(cx).map(str::to_owned) else {
            return;
        };
        let Some(id) = self.workspace().active_id() else {
            return;
        };
        let Some(tab) = self.query.get(id) else {
            return;
        };
        // The provider has not seen the user's values. Keep these local
        // parameter rows instead of installing generated placeholders.
        let rows = tab.params.to_rows(cx);
        self.cancel_correction(window, cx);
        self.open_in_query_rows(id, statement, rows, cx);
    }
}
