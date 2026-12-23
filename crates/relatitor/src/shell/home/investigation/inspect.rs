//! Verify the exact snapshot used in Explore or in the destination review.
//! A previous local id, even with a matching path, cannot select a node.
use super::*;
use gpui::Focusable;
use relatitor_core::{
    fleet::retrievals::{Mapping as EventMapping, Recording},
    result::Value,
    session::SessionKind,
    shell::{DatabaseRef, Route},
};

pub(super) fn unavailable(issue: Issue) -> &'static str {
    match issue {
        Issue::Missing => "Source missing. Check whether the record or database moved.",
        Issue::Changed => "Source changed. Search again to review the current record.",
        Issue::Ambiguous => "Several records share this key. Choose the record again.",
        Issue::Unverifiable => {
            "Cannot verify the original file or a stable record key. Search again."
        }
    }
}

impl Shell {
    pub(super) fn open_record(&mut self, pick: Pick, destination: bool, cx: &mut Context<Self>) {
        self.open_bound_record(pick, destination, None, cx)
    }

    pub(super) fn open_bound_record(
        &mut self,
        pick: Pick,
        destination: bool,
        event: Option<(Recording, EventMapping)>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if tab.busy() || tab.unavailable.contains_key(&pick.db) {
            return;
        }
        let Ok(record) = pick.reference(tab) else {
            tab.notice = Some(unavailable(Issue::Unverifiable).into());
            return;
        };
        let Value::Node(node) = record.value() else {
            return;
        };
        let (node, label) = match &event {
            Some((recording, mapping)) => (recording.event_id().to_string(), mapping.event.clone()),
            None => (node.id.to_string(), record.owner().name().to_owned()),
        };
        let verify = {
            let target = record.clone();
            move |session: &relatitor_core::session::Session| match &event {
                Some((recording, mapping)) => recording.resolve(session, &target, mapping),
                None => target.resolve(session),
            }
        };
        let path = record.origin().path().to_path_buf();
        let database = DatabaseRef::from_path(&path);
        let existing = self.route.workspace().find(&path);
        let reuse = if let Some(id) = existing {
            let Some(session) = self
                .route
                .workspace()
                .get(id)
                .and_then(|db| db.session())
                .filter(|s| s.kind() == SessionKind::Snapshot)
            else {
                tab.notice =
                    Some(if destination {
                        "Finish any staged edits and open the destination as a read-only snapshot first."
                    } else {
                        "Open the database as a read-only snapshot to verify this record."
                    }.into());
                return;
            };
            Some((session.snapshot_time(), verify(session)))
        } else {
            None
        };
        let reselect = match &tab.page {
            Page::Clarification(form) if destination => form.destination_pending(),
            _ => None,
        };
        let token = CancelToken::new();
        tab.job = Some(Check::Local(token.clone()));
        tab.notice = Some(
            if destination {
                "Checking the destination task…"
            } else {
                "Checking the original record…"
            }
            .into(),
        );
        let stop = token.clone();
        let settings = self.persist.store.clone();
        let destination_record = reselect.map(|_| record.clone());
        let check = cx.background_spawn(async move {
            let problem = if destination {
                clarification::problem
            } else {
                unavailable
            };
            record.origin().check_path().map_err(problem)?;
            let mut opened = None;
            let (stamp, pending) = if let Some((stamp, pending)) = reuse {
                (Some(stamp), pending)
            } else {
                let (session, guardrails) = Self::read_snapshot(&database, settings.as_ref());
                let session = session.map_err(|_| {
                    if destination {
                        "Destination unavailable. Check for an active writer or a missing file."
                    } else {
                        "Source unavailable. Check for an active writer or a missing file."
                    }
                })?;
                let pending = verify(&session);
                opened = Some((session, guardrails));
                (None, pending)
            };
            let job = pending.cancel_token();
            stop.on_cancel(move || job.cancel());
            pending
                .wait()
                .map_err(|_| "Could not read the original record.")?
                .map_err(problem)?;
            Ok::<_, &'static str>((stamp, opened))
        });
        cx.spawn(async move |this, cx| {
            let (stamp, mut opened) = match check.await {
                Ok(result) => result,
                Err(message) => {
                    this.update(cx, |s, cx| {
                        if !token.is_cancelled()
                            && let Some(tab) = s.fleet.investigation_mut()
                        {
                            tab.job = None;
                            tab.notice = Some(message.into());
                            cx.notify();
                        }
                    })
                    .ok();
                    return;
                }
            };
            this.update(cx, |s, cx| {
                if token.is_cancelled() || !showing(&s.route) {
                    return;
                }
                let Some(tab) = s.fleet.investigation_mut() else {
                    return;
                };
                tab.job = None;
                cx.notify();
                if tab.unavailable.contains_key(&pick.db) {
                    tab.notice =
                        Some("The selected database changed. Select it again in Fleet.".into());
                    return;
                }
                if let Some(owner) = reselect
                    && !matches!(&tab.page, Page::Clarification(form)
                        if form.destination_pending() == Some(owner))
                {
                    return;
                }
                let workspace = s.route.workspace_mut();
                let current = workspace.find(&path);
                let id = match (current, existing, stamp) {
                    (Some(id), Some(old), Some(stamp))
                        if id == old
                            && workspace.get(id).and_then(|db| db.session()).is_some_and(
                                |session| {
                                    session.kind() == SessionKind::Snapshot
                                        && session.snapshot_time() == stamp
                                },
                            ) =>
                    {
                        id
                    }
                    (None, None, None) => {
                        let (session, guardrails) = opened.take().unwrap();
                        let id = workspace.begin_open(DatabaseRef::from_path(&path));
                        let unused = workspace.finish_open(id, Ok(session));
                        debug_assert!(unused.is_none());
                        if let Some(guardrails) = guardrails {
                            s.query.remember(id, guardrails);
                        }
                        id
                    }
                    _ => {
                        tab.notice = Some("The open snapshot changed. Try again.".into());
                        return;
                    }
                };
                tab.notice = None;
                tab.graph = Some(id);
                if existing.is_none() {
                    s.record_recent(path);
                }
                if destination {
                    s.route.show_fleet();
                    if let Some(tab) = s.fleet.investigation_mut()
                        && tab.task == Some(pick)
                    {
                        match &mut tab.page {
                            Page::Compare => tab.compose(id, cx),
                            Page::Clarification(form) if reselect.is_some() => {
                                form.reselect(
                                    id,
                                    destination_record.expect("verified destination"),
                                );
                            }
                            _ => {}
                        }
                    }
                } else {
                    s.open_search_hit(id, &node, &label, cx);
                }
            })
            .ok();
            if let Some(unused) = opened {
                cx.background_spawn(async move {
                    drop(unused);
                })
                .detach();
            }
        })
        .detach();
    }
}

pub(in crate::shell) fn back_to_results(shell: &Shell, cx: &mut Context<Shell>) -> Option<Div> {
    let id = shell.fleet.investigation()?.graph?;
    (shell.workspace().active_id() == Some(id)).then(|| {
        view::button(
            &cx.entity(),
            "fleet-graph-back",
            |id| Button::new(id, "Back to search"),
            |s, window, cx| {
                s.navigate(cx, Route::show_fleet);
                if let Some(tab) = s.fleet.investigation() {
                    if let Page::Retrievals(review) = &tab.page {
                        window.focus(&review.filter.read(cx).focus_handle(cx), cx);
                    } else if let Page::Impact(review) = &tab.page {
                        window.focus(&review.focus, cx);
                    } else if let Some((_, focus)) = &tab.inspect_focus {
                        window.focus(focus, cx);
                    }
                }
            },
        )
    })
}
