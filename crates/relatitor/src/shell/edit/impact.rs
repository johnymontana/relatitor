//! A detach count belongs to either the held bulk proposal or one Review
//! revision. Dropping its owner cancels the read, even on lease replacement.
use super::{Lease, Shell};
use crate::theme::ActiveTheme;
use gpui::{AppContext as _, Context, Div, div, prelude::*, px};
use relatitor_core::{
    edit::{
        Stage,
        bulk::{DetachImpact, Targets},
        endpoint_example,
    },
    session::{CancelToken, RunOptions, SessionError},
    shell::OpenDatabase,
};

pub(super) struct Preview {
    pub revision: u64,
    cancel: CancelToken,
    outcome: Option<Result<DetachImpact, SessionError>>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Preview {
    pub fn start(
        db: &OpenDatabase,
        stage: &Stage,
        proposed: Option<&Targets>,
        options: RunOptions,
        slot: fn(&mut Lease) -> Option<&mut Preview>,
        cx: &mut Context<Shell>,
    ) -> Option<Self> {
        let pending = stage.detach_impact(db.session()?, proposed, options)?;
        let id = db.id();
        let revision = stage.revision();
        let cancel = pending.cancel_token();
        let preview = Self {
            revision,
            cancel: cancel.clone(),
            outcome: None,
        };
        let wait = cx.background_spawn(async move { pending.wait() });
        cx.spawn(async move |shell, cx| {
            let result = wait.await;
            shell
                .update(cx, |shell, cx| {
                    if let Some(lease) = shell.edits.0.get_mut(&id)
                        && lease.stage.revision() == revision
                        && let Some(current) = slot(lease)
                        && current.finish(revision, &cancel, result)
                    {
                        cx.notify();
                    }
                })
                .ok();
        })
        .detach();
        Some(preview)
    }

    fn finish(
        &mut self,
        revision: u64,
        cancel: &CancelToken,
        result: Result<DetachImpact, SessionError>,
    ) -> bool {
        // A different scope or lease may have exactly the same revision.
        if cancel.is_cancelled() || self.revision != revision {
            return false;
        }
        self.outcome = Some(result);
        true
    }

    pub fn known(&self) -> Option<&DetachImpact> {
        self.outcome.as_ref()?.as_ref().ok()
    }

    pub fn loading(&self) -> bool {
        self.outcome.is_none()
    }

    pub fn ready(&self, revision: u64) -> bool {
        self.revision == revision && !self.loading()
    }

    pub fn row(&self, review: bool, cx: &gpui::App) -> Div {
        let id = if review {
            "review-impact"
        } else {
            "bulk-impact"
        };
        let row = div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_none()
            .debug_selector(move || id.into());
        let impact = match &self.outcome {
            None => return row.child("Counting additional incident relationships…"),
            Some(Err(e)) => {
                return row
                    .text_color(cx.theme().danger)
                    .child(format!("Incident relationship count unknown · {e}"));
            }
            Some(Ok(impact)) => impact,
        };
        let count = impact.incident();
        let mut summary = format!("{count} additional incident relationships");
        if review {
            summary = format!(
                "{} nodes · {} direct relationship deletes · {summary}",
                impact.nodes, impact.direct
            );
        }
        let details = impact.by_type.iter().map(|(kind, (n, ends))| {
            let label = format!("{id}-{kind}-{n}");
            div()
                .debug_selector(move || label.clone())
                .child(format!("{n} {kind} (e.g. {})", endpoint_example(*ends)))
        });
        let nodes = impact.nodes;
        row.child(
            div()
                .debug_selector(move || format!("{id}-{nodes}-{count}"))
                .child(summary),
        )
        .when(!impact.by_type.is_empty(), |row| {
            row.child(
                div()
                    .id(id)
                    .flex()
                    .flex_wrap()
                    .gap_x_3()
                    .max_h(px(64.))
                    .overflow_y_scroll()
                    .children(details),
            )
        })
    }
}

#[test]
fn detach_impact_rejects_late_results_even_at_the_same_revision() {
    let pending = || Preview {
        revision: 4,
        cancel: CancelToken::new(),
        outcome: None,
    };
    let old = pending();
    let late = old.cancel.clone();
    drop(old);
    let mut new = pending();
    let active = new.cancel.clone();
    assert!(!new.finish(4, &late, Ok(DetachImpact::default())));
    assert!(!new.finish(3, &active, Ok(DetachImpact::default())));
    assert!(!new.ready(4));
    let timeout = SessionError::TimedOut {
        limit: std::time::Duration::from_secs(1),
    };
    assert!(new.finish(4, &active, Err(timeout.clone())));
    assert!(!new.finish(4, &late, Ok(DetachImpact::default())));
    assert_eq!(new.outcome, Some(Err(timeout)));
    assert!(new.ready(4));
    assert!(!new.ready(5));
}
