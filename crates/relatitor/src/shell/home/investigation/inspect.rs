//! Verify against the exact snapshot that will be shown on Explore.
//! A previous local id, even with a matching path, cannot select a node.
use super::*;
use relatitor_core::{
    result::Value,
    session::SessionKind,
    shell::{DatabaseRef, Route},
};

fn unavailable(issue: Issue) -> &'static str {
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
    pub(super) fn inspect_evidence(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if tab.busy() || tab.stale {
            return;
        }
        let Ok(record) = pick.reference(tab) else {
            tab.notice = Some(unavailable(Issue::Unverifiable).into());
            return;
        };
        let Value::Node(node) = record.value() else {
            return;
        };
        let node = node.id.to_string();
        let label = record.owner().name().to_owned();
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
                    Some("Open the database as a read-only snapshot to verify this record.".into());
                return;
            };
            Some((session.snapshot_time(), record.resolve(session)))
        } else {
            None
        };
        let token = CancelToken::new();
        tab.job = Some(token.clone());
        tab.notice = Some("Checking the original record…".into());
        let stop = token.clone();
        let settings = self.persist.store.clone();
        let check = cx.background_spawn(async move {
            record.origin().check_path().map_err(unavailable)?;
            let mut opened = None;
            let (stamp, pending) = if let Some((stamp, pending)) = reuse {
                (Some(stamp), pending)
            } else {
                let (session, guardrails) = Self::read_snapshot(&database, settings.as_ref());
                let session = session.map_err(
                    |_| "Source unavailable. Check for an active writer or a missing file.",
                )?;
                let pending = record.resolve(&session);
                opened = Some((session, guardrails));
                (None, pending)
            };
            let job = pending.cancel_token();
            stop.on_cancel(move || job.cancel());
            pending
                .wait()
                .map_err(|_| "Could not read the original record.")?
                .map_err(unavailable)?;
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
                s.open_search_hit(id, &node, &label, cx);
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
        view::control(
            &cx.entity(),
            "fleet-graph-back",
            "Back to search",
            false,
            |s, cx| {
                s.navigate(cx, Route::show_fleet);
            },
        )
    })
}
