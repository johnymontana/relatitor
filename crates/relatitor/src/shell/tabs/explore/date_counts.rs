//! Map and Time share the chart counts. The date popover uses the same
//! reader with its own cache so it can browse another year independently.

use gpui::{AppContext as _, Context, Entity, Subscription};
use relatitor_core::explore::ProfileState;
use relatitor_core::explore::frame::filter_error_words;
use relatitor_core::explore::time::{Ask, Basis, TimeLensState};
use relatitor_core::result::ResultSet;
use relatitor_core::session::{RunOptions, Session};
use relatitor_core::settings::Lens;
use relatitor_core::shell::{DatabaseId, OpenState};

use super::state::{ExploreTab, date_point};
use crate::query_runner::{QueryRunner, RunEvent, RunState, run_statement};
use crate::shell::Shell;

#[derive(Clone, Copy)]
pub(super) enum Demand {
    Months,
    Charts,
}

/// Before a Time or Map brush frame, settle the date property for the
/// filter, keep or drop counts for the basis, and start the next count
/// the lens needs. Stop any count still running for something else.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, demand: Demand, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let point = date_point(shell, id);
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let Some(session) = db.session() else {
        return;
    };
    let frame = &db.explore().frame;
    // A deferred request can outlive the lens that scheduled it.
    if !matches!(
        (frame.lens, demand),
        (Lens::Map, Demand::Months) | (Lens::Time, Demand::Charts)
    ) {
        return;
    }
    let ProfileState::Loaded(_, profile) = db.explore().profile_state() else {
        return;
    };
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let lens = &mut tab.time;
    if lens.state.reconcile(
        frame.date_path().map(|path| path.date),
        frame.filter().map(|f| f.label.as_str()),
        profile,
    ) {
        cx.notify();
    }
    let Some(property) = lens.state.property() else {
        lens.read.stop(cx);
        return;
    };
    if frame.rejects_dates(property) {
        lens.refused = true;
        shell.remove_explore_chip(id, relatitor_core::explore::frame::ChipKind::Dates, cx);
        return;
    }
    let basis = frame.time_basis(session.snapshot_time(), property, point.as_deref());
    lens.read.ensure(
        &mut lens.state,
        basis,
        demand,
        session,
        RunOptions::for_profile(&defaults),
        cx,
    );
}

pub(super) struct CountReader {
    runner: Entity<QueryRunner<ResultSet>>,
    running: Option<(Ask, Basis)>,
    _subscriptions: [Subscription; 2],
}

impl CountReader {
    pub(super) fn new(
        id: DatabaseId,
        owner: fn(&mut ExploreTab) -> (&mut Self, &mut TimeLensState),
        cx: &mut Context<Shell>,
    ) -> Self {
        let runner = cx.new(|_| QueryRunner::<ResultSet>::new());
        let subscriptions = [
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done
                    && let Some(tab) = shell.explore.get_mut(id)
                {
                    let (reader, counts) = owner(tab);
                    reader.finish(counts, cx);
                }
            }),
        ];
        Self {
            runner,
            running: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    fn stop(&self, cx: &mut Context<Shell>) {
        self.runner.update(cx, |r, cx| r.stop(cx));
    }

    pub(super) fn ensure(
        &mut self,
        counts: &mut TimeLensState,
        basis: Basis,
        demand: Demand,
        session: &Session,
        options: RunOptions,
        cx: &mut Context<Shell>,
    ) {
        if counts.rebase(basis.clone()) {
            cx.notify();
        }
        let next = match demand {
            Demand::Months => counts.months_ask(),
            Demand::Charts => counts.next_ask(),
        };
        if self.is_busy(cx) {
            if !self
                .running
                .as_ref()
                .is_some_and(|(ask, old)| Some(ask) == next.as_ref() && old == &basis)
            {
                self.stop(cx);
            }
            return;
        }
        let Some(ask) = next else { return };
        let compiled = match ask.statement(&basis) {
            Ok(compiled) => compiled,
            Err(err) => {
                counts.fail(ask, filter_error_words(&err));
                cx.notify();
                return;
            }
        };
        if self
            .runner
            .update(cx, |r, cx| {
                run_statement(r, session, compiled.statement, compiled.params, options, cx)
            })
            .is_ok()
        {
            self.running = Some((ask, basis));
            cx.notify();
        }
    }

    /// A stopped count is asked for again by the next frame. A completion
    /// from a previous filter or snapshot must never fill the current cache.
    fn finish(&mut self, counts: &mut TimeLensState, cx: &mut Context<Shell>) {
        let (state, result) = self
            .runner
            .update(cx, |r, _| (r.state().clone(), r.take_result()));
        let Some((ask, basis)) = self.running.take() else {
            return;
        };
        if counts.basis() == Some(&basis) {
            take_count(counts, ask, state, result);
        }
        cx.notify();
    }
}

/// Keep the result or failure with the count that produced it.
pub(super) fn take_count(
    counts: &mut TimeLensState,
    ask: Ask,
    state: RunState,
    result: Option<ResultSet>,
) {
    match (state, result) {
        (RunState::Finished { .. }, Some(rows)) => counts.store(&ask, &rows.rows),
        (RunState::Failed(err), _) => counts.fail(ask, err.to_string()),
        (RunState::TimedOut { limit }, _) => counts.fail(
            ask,
            format!(
                "The count ran past the statement timeout ({} s).",
                limit.as_secs()
            ),
        ),
        _ => {}
    }
}
