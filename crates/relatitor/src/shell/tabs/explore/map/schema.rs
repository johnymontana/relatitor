//! Schema patterns for the Map lens. Lines and the brush share one read
//! per snapshot. A failed read is distinct from a schema with no paths.

use std::time::SystemTime;

use gpui::{AnyElement, AppContext as _, Context, Entity, Subscription, div, prelude::*, px};
use relatitor_core::catalog::{SchemaPattern, load_schema_patterns};
use relatitor_core::session::RunOptions;
use relatitor_core::session::SessionError;
use relatitor_core::shell::DatabaseId;

use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::SMALL;

pub(super) enum Read {
    Idle,
    Pending(SystemTime),
    Finished(SystemTime, Result<Vec<SchemaPattern>, String>),
}

pub(super) struct Schema {
    runner: Entity<QueryRunner<Vec<SchemaPattern>>>,
    pub(super) read: Read,
    _subscription: Subscription,
}

impl Schema {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let runner = cx.new(|_| QueryRunner::new());
        let subscription = cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done
                && let Some(lens) = shell.map_lens_mut(id)
            {
                lens.schema.finish(cx);
            }
        });
        Self {
            runner,
            read: Read::Idle,
            _subscription: subscription,
        }
    }

    fn finish(&mut self, cx: &mut Context<Shell>) {
        let Read::Pending(snapshot) = self.read else {
            return;
        };
        let (state, result) = self
            .runner
            .update(cx, |r, _| (r.state().clone(), r.take_result()));
        cx.notify();
        let read = match (state, result) {
            (RunState::Finished { .. }, Some(patterns)) => Ok(patterns),
            (RunState::Failed(err), _) => Err(err.to_string()),
            (RunState::TimedOut { limit }, _) => Err(SessionError::TimedOut { limit }.to_string()),
            _ => {
                self.read = Read::Idle;
                return;
            }
        };
        self.read = Read::Finished(snapshot, read);
    }
}

pub(super) fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
        return;
    };
    let snapshot = session.snapshot_time();
    let Some(schema) = shell.explore.get_mut(id).map(|tab| &mut tab.map.schema) else {
        return;
    };
    if matches!(schema.read, Read::Pending(sent) | Read::Finished(sent, _) if sent == snapshot) {
        return;
    }
    if schema.runner.read(cx).is_busy() {
        schema.runner.update(cx, |r, cx| r.stop(cx));
        return;
    }
    let options = RunOptions::for_profile(&defaults);
    if schema
        .runner
        .update(cx, |r, cx| {
            r.start(cx, || load_schema_patterns(session, options))
        })
        .is_ok()
    {
        schema.read = Read::Pending(snapshot);
    }
}

/// Only expose a result for the snapshot the pickers are showing.
pub(super) fn patterns(shell: &Shell, id: DatabaseId) -> Option<Result<&[SchemaPattern], &str>> {
    let snapshot = shell.route.workspace().get(id)?.session()?.snapshot_time();
    match &shell.explore.get(id)?.map.schema.read {
        Read::Finished(sent, result) if *sent == snapshot => {
            Some(result.as_deref().map_err(String::as_str))
        }
        _ => None,
    }
}

pub(super) fn failure(why: &str, theme: &Theme) -> AnyElement {
    SMALL
        .apply(div())
        .debug_selector(|| "map-schema-failed".into())
        .p(px(8.))
        .text_color(theme.warn)
        .child(format!("Could not read the schema. {why}"))
        .into_any_element()
}
