//! The Equals choices and picker summary both read a bounded list of values
//! and their counts. Each owns one read keyed by statement and snapshot.

use std::time::SystemTime;

use gpui::{AppContext as _, Context, Entity, Subscription};
use relatitor_core::explore::calendar::summary_rows;
use relatitor_core::explore::filter::CompiledFilter;
use relatitor_core::result::{ResultSet, Value};
use relatitor_core::session::{RunOptions, Session};
use relatitor_core::shell::DatabaseId;

use super::state::ExploreTab;
use crate::query_runner::{QueryRunner, RunEvent, RunState, run_statement};
use crate::shell::Shell;

pub(super) type Request = (CompiledFilter, SystemTime);
type Counts = Result<Vec<(Value, u64)>, String>;

pub(super) struct ValueCounts {
    runner: Entity<QueryRunner<ResultSet>>,
    running: Option<Request>,
    completed: Option<(Request, Counts)>,
    _subscriptions: [Subscription; 2],
}

impl ValueCounts {
    pub(super) fn new(
        id: DatabaseId,
        owner: fn(&mut ExploreTab) -> &mut Self,
        subject: &'static str,
        cx: &mut Context<Shell>,
    ) -> Self {
        let runner = cx.new(|_| QueryRunner::<ResultSet>::new());
        let subscriptions = [
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done
                    && let Some(tab) = shell.explore.get_mut(id)
                {
                    owner(tab).finish(subject, cx);
                }
            }),
        ];
        Self {
            runner,
            running: None,
            completed: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    pub(super) fn stop(&self, cx: &mut Context<Shell>) {
        if self.is_busy(cx) {
            self.runner.update(cx, |r, cx| r.stop(cx));
        }
    }

    pub(super) fn result_for(&self, request: &Request) -> Option<&Counts> {
        let (key, result) = self.completed.as_ref()?;
        (key == request).then_some(result)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn latest(&self) -> Option<&Counts> {
        self.completed.as_ref().map(|(_, result)| result)
    }

    pub(super) fn ensure(
        &mut self,
        wanted: Option<Request>,
        session: Option<&Session>,
        options: RunOptions,
        cx: &mut Context<Shell>,
    ) {
        let (Some(wanted), Some(session)) = (wanted, session) else {
            self.stop(cx);
            return;
        };
        if self.running.as_ref() == Some(&wanted) {
            return;
        }
        if self.is_busy(cx) {
            self.stop(cx);
            return;
        }
        if self.result_for(&wanted).is_some() {
            return;
        }
        let compiled = &wanted.0;
        if self
            .runner
            .update(cx, |r, cx| {
                run_statement(
                    r,
                    session,
                    compiled.statement.clone(),
                    compiled.params.clone(),
                    options,
                    cx,
                )
            })
            .is_ok()
        {
            self.running = Some(wanted);
            cx.notify();
        }
    }

    fn finish(&mut self, subject: &str, cx: &mut Context<Shell>) {
        let (state, result) = self
            .runner
            .update(cx, |r, _| (r.state().clone(), r.take_result()));
        let Some(key) = self.running.take() else {
            return;
        };
        cx.notify();
        let outcome = match (state, result) {
            (RunState::Finished { .. }, Some(rows)) => Ok(summary_rows(&rows.rows)),
            (RunState::Failed(err), _) => Err(format!("{err}.")),
            (RunState::TimedOut { limit }, _) => Err(format!(
                "The {subject} ran past the statement timeout ({} s).",
                limit.as_secs().max(1)
            )),
            _ => return,
        };
        self.completed = Some((key, outcome));
    }
}
