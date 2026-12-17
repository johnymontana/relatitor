//! A failure starts an isolated, temporary Ask draft shared by the rail and
//! tab. Returning to ordinary Ask restores the prior draft, answer and graph.
use super::{AskTabs, Context, DatabaseId, DatabaseTab, Focusable, Outcome, Shell, Thread, Window};
use relatitor_core::ask::failure_question;
use relatitor_core::shell::ResultSlot;
use std::time::SystemTime;

pub(super) struct Correction {
    pub id: DatabaseId,
    snapshot: SystemTime,
    previous: Option<Thread>,
    /// Current buffer at the time of the comparison, and its local diff.
    pub diff: Option<(String, String)>,
}

impl AskTabs {
    pub(super) fn correcting(&self, id: DatabaseId) -> bool {
        self.correction.as_ref().is_some_and(|c| c.id == id)
    }

    pub(in crate::shell) fn end_correction(&mut self, id: DatabaseId) {
        if self.correcting(id) {
            // Dropping this thread cancels the turn and its polling task.
            self.threads.remove(&id);
            if let Some(previous) = self.correction.take().and_then(|c| c.previous) {
                self.threads.insert(id, previous);
            }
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
                && matches!(db.result(), ResultSlot::Failed(_))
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
        let (Some(session), ResultSlot::Failed(failure)) = (db.session(), db.result()) else {
            return;
        };
        if !self.route.is_showing(DatabaseTab::Query)
            || self.query.get(id).is_none_or(|t| t.is_busy(cx))
        {
            return;
        }
        if !self.ask.correcting(id) {
            let question = failure_question(failure);
            let snapshot = session.snapshot_time();
            let thread = Thread::new(id, cx);
            thread.field.update(cx, |f, cx| f.set_text(&question, cx));
            let mut previous = self.ask.threads.insert(id, thread);
            if let Some(old) = &mut previous {
                old.stop();
            }
            self.ask.correction = Some(Correction {
                id,
                snapshot,
                previous,
                diff: None,
            });
        }
        self.ask.picking = false;
        if !self.route.ask_open() {
            self.route.toggle_ask();
        }
        window.focus(&self.ask.threads[&id].field.focus_handle(cx), cx);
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
        if self.ask.correcting(id) {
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
        let answer = self.ask.threads.get(&id)?.answer.as_ref()?;
        let tab = self.query.get(id)?;
        let (compared, _) = correction.diff.as_ref()?;
        if !matches!(answer.outcome, Ok(Outcome::Suggestion))
            || tab.is_busy(cx)
            || tab.editor.read(cx).text() != compared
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
