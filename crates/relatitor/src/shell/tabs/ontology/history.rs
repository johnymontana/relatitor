//! The editor stays intact behind the version list or immutable review.
//! A write is possible only on the final confirmation screen (#64).

pub(in crate::shell) mod clarification;
#[cfg(test)]
mod tests;
mod view;
pub(super) use view::{button, render};

use std::sync::Arc;

use gpui::{Context, ScrollHandle, Window, prelude::*};
use relatitor_core::{
    engine::RelateEngine,
    ontology::{self, Document, Review, Revision, RevisionComparison, SaveError},
    query::history::store_identity,
    session::RunOptions,
    shell::{DatabaseId, Mode, open_session_with_limits},
};

#[cfg(test)]
use super::TypeReview;
use super::{History, InvalidStored, Save, Shell, Slot, Studio, TAB};
use clarification::{Proposal, Refreshed};

enum SaveRequest {
    Studio,
    Clarification(Box<Proposal>),
}

enum SaveOutcome {
    StudioSaved,
    StudioFailed(SaveError, Option<Option<String>>),
    Clarification(Box<Proposal>, Result<Refreshed, SaveError>),
}

impl SaveOutcome {
    fn error(&self) -> Option<&SaveError> {
        match self {
            Self::StudioFailed(error, _) | Self::Clarification(_, Err(error)) => Some(error),
            _ => None,
        }
    }
}

pub(super) struct Panel {
    studio: Option<Box<Studio>>,
    invalid: Option<InvalidStored>,
    page: Page,
    scroll: ScrollHandle,
    proposal: Option<Box<Proposal>>,
}

enum Page {
    Loading,
    Versions(Versions),
    Compare {
        review: Arc<Review>,
        restoring: bool,
    },
    Error(String),
    // A settings failure after the database commit. Keep the previous
    // document available to copy before going back to the new one.
    Recovery {
        message: String,
        original: String,
    },
}

enum HistorySelection {
    Open,
    Refresh(Option<String>),
}

struct Versions {
    entries: Vec<Revision>,
    selected: Option<String>,
}

impl Versions {
    fn new(entries: Vec<Revision>, transition: HistorySelection) -> Self {
        let selected = match transition {
            HistorySelection::Open => entries.first().map(|entry| entry.id.clone()),
            HistorySelection::Refresh(previous) => {
                previous.filter(|id| entries.iter().any(|entry| entry.id == *id))
            }
        };
        Self { entries, selected }
    }

    fn selected(&self) -> Option<&Revision> {
        let selected = self.selected.as_deref()?;
        self.entries.iter().find(|entry| entry.id == selected)
    }

    fn position(&self, key: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.id == key)
    }

    fn navigation_target(&self, key: &str) -> Option<&str> {
        let last = self.entries.len().checked_sub(1)?;
        let selected = self.selected.as_deref().and_then(|id| self.position(id));
        let next = match key {
            "down" => selected.map_or(0, |i| (i + 1).min(last)),
            "up" => selected.map_or(last, |i| i.saturating_sub(1)),
            "home" => 0,
            "end" => last,
            _ => return None,
        };
        Some(&self.entries[next].id)
    }
}

impl Shell {
    pub(in crate::shell) fn on_save_ontology(
        &mut self,
        _: &Save,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(TAB, cx);
        if let Some(id) = self.workspace().active_id() {
            self.review_ontology(id, cx);
        }
    }

    pub(in crate::shell) fn on_ontology_history(
        &mut self,
        _: &History,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(TAB, cx);
        super::prepare(self, cx);
        if let Some(id) = self.workspace().active_id() {
            self.show_ontology_history(id, cx);
        }
    }

    pub(super) fn show_ontology_history(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(Slot::Loading(next)) = self.ontology.0.get_mut(&id) {
            *next = Some(super::AfterRead::History);
            return;
        }
        let Some(db) = self.workspace().get(id) else {
            return;
        };
        let identity = store_identity(db.database());
        let settings = self.persist.store.clone();
        let (original, transition) = match self.ontology.0.get(&id) {
            Some(Slot::Panel(Panel {
                page: Page::Versions(versions),
                studio,
                invalid,
                ..
            })) => (
                stored_source(studio.as_deref(), invalid.as_ref()),
                HistorySelection::Refresh(versions.selected.clone()),
            ),
            Some(Slot::InvalidStored(invalid)) => {
                (Some(invalid.source.clone()), HistorySelection::Open)
            }
            _ => (
                stored_source(self.ontology.get(id), None),
                HistorySelection::Open,
            ),
        };
        self.open_ontology_panel(
            id,
            None,
            move || {
                let settings = settings.ok_or("Local settings are unavailable.")?;
                let entries = ontology::history(&settings, &identity, original.as_deref())
                    .map_err(|err| err.to_string())?;
                Ok(Page::Versions(Versions::new(entries, transition)))
            },
            cx,
        );
    }

    fn select_revision(&mut self, id: DatabaseId, key: &str, cx: &mut Context<Self>) {
        if let Some(Slot::Panel(Panel {
            page: Page::Versions(versions),
            scroll,
            ..
        })) = self.ontology.0.get_mut(&id)
            && let Some(index) = versions.position(key)
        {
            versions.selected = Some(key.to_owned());
            scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    fn navigate_revisions(&mut self, id: DatabaseId, key: &str, cx: &mut Context<Self>) {
        if let Some(Slot::Panel(Panel {
            page: Page::Versions(versions),
            ..
        })) = self.ontology.0.get(&id)
            && let Some(target) = versions.navigation_target(key).map(str::to_owned)
        {
            self.select_revision(id, &target, cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn review_ontology(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(studio) = self.ontology.get(id) else {
            return;
        };
        if !studio.valid() || studio.editor.read(cx).text() != studio.draft.document().source() {
            return;
        }
        let draft = studio.draft.document().clone();
        let original = studio.original.clone();
        self.open_ontology_panel(id, None, move || compare(original, Ok(draft), false), cx);
    }

    fn review_restore(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(Slot::Panel(panel)) = self.ontology.0.get(&id) else {
            return;
        };
        let Page::Versions(versions) = &panel.page else {
            return;
        };
        let Some(entry) = versions
            .selected()
            .filter(|e| matches!(e.comparison, RevisionComparison::Available { .. }))
        else {
            return;
        };
        let source = entry.document.clone();
        let original = panel.studio.as_ref().and_then(|s| s.original.clone());
        self.open_ontology_panel(
            id,
            None,
            move || compare(original, Document::parse(source), true),
            cx,
        );
    }

    fn open_ontology_panel(
        &mut self,
        id: DatabaseId,
        proposal: Option<Box<Proposal>>,
        load: impl FnOnce() -> Result<Page, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.ontology.0.get_mut(&id) else {
            return;
        };
        // Cancel puts the same editor and its subscriptions back.
        let (studio, invalid) = match std::mem::replace(slot, Slot::Empty) {
            Slot::Ready(studio) if !studio.pending => (Some(studio), None),
            Slot::Panel(Panel {
                page: Page::Versions(_),
                studio,
                invalid,
                ..
            }) => (studio, invalid),
            Slot::InvalidStored(invalid) => (None, Some(invalid)),
            Slot::Empty => (None, None),
            other => {
                *slot = other;
                return;
            }
        };
        *slot = Slot::Panel(Panel {
            studio,
            invalid,
            page: Page::Loading,
            scroll: ScrollHandle::new(),
            proposal,
        });
        cx.notify();
        let pending = cx.background_spawn(async move { load() });
        cx.spawn(async move |this, cx| {
            let page = pending.await.unwrap_or_else(Page::Error);
            let _ = this.update(cx, |shell, cx| {
                if let Some(Slot::Panel(panel)) = shell.ontology.0.get_mut(&id) {
                    if let Page::Versions(versions) = &page
                        && let Some(index) = versions
                            .selected
                            .as_deref()
                            .and_then(|key| versions.position(key))
                    {
                        panel.scroll.scroll_to_item(index);
                    }
                    panel.page = page;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::shell) fn close_ontology_panel(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
    ) {
        let review = match self.ontology.0.get_mut(&id) {
            Some(Slot::Panel(panel)) => panel.proposal.take().map(|proposal| {
                let outcome = Proposal::closed(&panel.page);
                (proposal, outcome)
            }),
            _ => None,
        };
        self.ontology.drop_for(id);
        if let Some((proposal, outcome)) = review {
            proposal.finish(self, id, outcome, cx);
        }
    }

    fn dismiss_ontology_panel(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(Slot::Panel(panel)) = self.ontology.0.get_mut(&id) else {
            return;
        };
        if matches!(panel.page, Page::Loading) {
            return;
        }
        let proposal = panel.proposal.take().map(|proposal| {
            let outcome = Proposal::dismissed(&panel.page);
            (proposal, outcome)
        });
        match panel.page {
            _ if proposal.is_some() && panel.studio.is_none() => self.ontology.drop_for(id),
            Page::Error(_) if panel.studio.is_none() && panel.invalid.is_none() => {
                self.ontology.drop_for(id)
            }
            Page::Recovery { .. } => self.ontology.drop_for(id),
            _ => {
                let slot = if let Some(invalid) = panel.invalid.take() {
                    Slot::InvalidStored(invalid)
                } else {
                    panel.studio.take().map_or(Slot::Empty, Slot::Ready)
                };
                self.ontology.0.insert(id, slot);
            }
        }
        if let Some((proposal, outcome)) = proposal {
            proposal.finish(self, id, outcome, cx);
        }
        cx.notify();
    }

    fn confirm_ontology(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(Slot::Panel(panel)) = self.ontology.0.get_mut(&id) else {
            return;
        };
        let Page::Compare { review, .. } = &panel.page else {
            return;
        };
        if review.changes().is_empty() {
            return;
        }
        if let Some(reason) = self.composed.write_restriction(id) {
            panel.page = Page::Error(reason.into());
            cx.notify();
            return;
        }
        let review = Arc::clone(review);
        let Some(db) = self.route.workspace().get(id) else {
            return;
        };
        let mode = db.mode();
        if mode == Mode::Remote {
            panel.page = Page::Error("Saving an ontology needs a local writer lease. This remote connection is read-only.".into());
            cx.notify();
            return;
        }
        let Some(settings) = self.persist.store.clone() else {
            panel.page = Page::Error("Local settings are unavailable. Nothing was saved.".into());
            cx.notify();
            return;
        };
        if mode == Mode::Editing
            || self.serve.served_read_write(id)
            || self.query.get(id).is_some_and(|tab| tab.is_busy(cx))
        {
            panel.page = Page::Error(
                "Finish the active query, edit or read-write server before saving.".into(),
            );
            cx.notify();
            return;
        }
        let database = db.database().clone();
        if panel.proposal.is_some()
            && let Err(message) = Proposal::check_destination(mode, panel.studio.as_deref(), cx)
        {
            panel.page = Page::Error(message);
            cx.notify();
            return;
        }
        let Some(session) = self.route.workspace_mut().begin_session_change(id) else {
            return;
        };
        let request = panel
            .proposal
            .take()
            .map_or(SaveRequest::Studio, SaveRequest::Clarification);
        panel.page = Page::Loading;
        self.route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .set_mode(Mode::Editing);
        let mut options = RunOptions::from(&self.default_guardrails());
        let safe_mode = session.safe_mode();
        let limits = session.limit_choices();
        options.safe_mode = Some(safe_mode);
        cx.notify();
        let handoff = move || {
            drop(session);
            let identity = store_identity(&database);
            let reopen =
                move || open_session_with_limits(&RelateEngine, &database, mode, safe_mode, limits);
            (identity, reopen)
        };
        let original = review.original().unwrap_or_default().to_owned();
        cx.spawn(async move |this, cx| {
            let (outcome, reopened, identity) = match request {
                SaveRequest::Studio => {
                    let (saved, reopened, identity) = cx
                        .background_spawn(async move {
                            let (identity, reopen) = handoff();
                            let saved = review.confirm(&identity, &settings, options);
                            let reopened = reopen();
                            let saved = saved.map_err(|error| {
                                // Compare unsaved editor text against the fresh document next time.
                                let latest = match error {
                                    SaveError::Database(_) => {
                                        reopened.as_ref().ok().and_then(|reader| {
                                            relatitor_core::ontology::get(reader, options)
                                                .wait()
                                                .ok()
                                        })
                                    }
                                    _ => None,
                                };
                                (error, latest)
                            });
                            (saved, reopened, identity)
                        })
                        .await;
                    let outcome = match saved {
                        Ok(()) => SaveOutcome::StudioSaved,
                        Err((error, latest)) => SaveOutcome::StudioFailed(error, latest),
                    };
                    (outcome, reopened, identity)
                }
                SaveRequest::Clarification(proposal) => {
                    let save = proposal.prepare();
                    let (saved, reopened, identity) = cx
                        .background_spawn(async move {
                            let (identity, reopen) = handoff();
                            let (saved, reopened) =
                                save.confirm(&review, &identity, &settings, options, reopen);
                            (saved, reopened, identity)
                        })
                        .await;
                    (
                        SaveOutcome::Clarification(proposal, saved),
                        reopened,
                        identity,
                    )
                }
            };
            let mut result = Some(reopened);
            let unwanted = this
                .update(cx, |shell, cx| {
                    if matches!(
                        outcome.error(),
                        None | Some(SaveError::SavedWithoutHistory(_) | SaveError::Database(_))
                    ) {
                        shell.invalidate_fleet_ontology(identity, cx);
                    }
                    let unwanted = shell
                        .route
                        .workspace_mut()
                        .finish_open(id, result.take().unwrap());
                    shell.apply_save(id, outcome, original, cx);
                    cx.notify();
                    unwanted
                })
                .ok()
                .flatten()
                .or_else(|| result.and_then(Result::ok));
            // The database or the window closed while the writer was busy.
            if let Some(session) = unwanted {
                cx.background_spawn(async move { drop(session) }).detach();
            }
        })
        .detach();
    }
    fn apply_save(
        &mut self,
        id: DatabaseId,
        outcome: SaveOutcome,
        original: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(Slot::Panel(panel)) = self.ontology.0.get_mut(&id) {
            if let Some(error) = outcome.error() {
                panel.page = match error {
                    SaveError::SavedWithoutHistory(_) => Page::Recovery {
                        message: error.to_string(),
                        original,
                    },
                    _ => Page::Error(error.to_string()),
                };
            }
            match outcome {
                SaveOutcome::StudioSaved => self.ontology.drop_for(id),
                SaveOutcome::StudioFailed(_, latest) => {
                    if let (Some(studio), Some(original)) = (&mut panel.studio, latest) {
                        studio.original = original;
                    }
                }
                SaveOutcome::Clarification(proposal, saved) => {
                    proposal.complete(self, id, saved, cx);
                }
            }
        } else if let SaveOutcome::Clarification(proposal, saved) = outcome {
            proposal.finish_closed(self, id, saved, cx);
        }
    }
}

fn stored_source(studio: Option<&Studio>, invalid: Option<&InvalidStored>) -> Option<String> {
    invalid
        .map(|invalid| invalid.source.clone())
        .or_else(|| studio.and_then(|studio| studio.original.clone()))
}

fn compare(
    original: Option<String>,
    draft: Result<Document, Vec<super::Problem>>,
    restoring: bool,
) -> Result<Page, String> {
    draft
        .and_then(|draft| Review::new(original.as_deref(), draft))
        .map(|review| Page::Compare {
            review: Arc::new(review),
            restoring,
        })
        .map_err(|problems| {
            problems
                .into_iter()
                .map(|p| p.message)
                .collect::<Vec<_>>()
                .join("\n")
        })
}
