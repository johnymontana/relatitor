//! The editor stays intact behind the version list or immutable review.
//! A write is possible only on the final confirmation screen (#64).

pub(in crate::shell) mod clarification;
#[cfg(test)]
mod tests;
mod view;
pub(super) use view::{button, render};

use std::sync::Arc;

use gpui::{Context, Window, prelude::*};
use relatitor_core::{
    engine::RelateEngine,
    ontology::{Document, Review, SaveError},
    query::history::store_identity,
    session::RunOptions,
    settings::OntologyVersion,
    shell::{DatabaseId, Mode, open_session_with_limits},
};

use super::{History, Save, Shell, Slot, Studio, TAB, TypeReview};
use clarification::Proposal;

pub(super) struct Panel {
    studio: Option<Box<Studio>>,
    page: Page,
    proposal: Option<Box<Proposal>>,
}

enum Page {
    Loading,
    Versions {
        entries: Vec<OntologyVersion>,
        selected: usize,
    },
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
        self.open_ontology_panel(
            id,
            None,
            move || {
                let settings = settings.ok_or("Local settings are unavailable.")?;
                let entries = settings
                    .ontology_versions(&identity)
                    .map_err(|err| err.to_string())?;
                Ok(Page::Versions {
                    entries,
                    selected: 0,
                })
            },
            cx,
        );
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
        let Page::Versions { entries, selected } = &panel.page else {
            return;
        };
        let Some(entry) = entries.get(*selected) else {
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
        let studio = match std::mem::replace(slot, Slot::Empty) {
            Slot::Ready(studio) if !studio.pending => Some(studio),
            Slot::Panel(Panel {
                page: Page::Versions { .. },
                studio,
                ..
            }) => studio,
            Slot::Empty => None,
            other => {
                *slot = other;
                return;
            }
        };
        *slot = Slot::Panel(Panel {
            studio,
            page: Page::Loading,
            proposal,
        });
        cx.notify();
        let pending = cx.background_spawn(async move { load() });
        cx.spawn(async move |this, cx| {
            let page = pending.await.unwrap_or_else(Page::Error);
            let _ = this.update(cx, |shell, cx| {
                if let Some(Slot::Panel(panel)) = shell.ontology.0.get_mut(&id) {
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
                let outcome = match &panel.page {
                    Page::Recovery { message, .. } => TypeReview::Saved(Err(message.clone())),
                    _ => TypeReview::DestinationClosed,
                };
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
            let outcome = match &panel.page {
                Page::Error(message) => TypeReview::Conflict(message.clone()),
                Page::Recovery { message, .. } => TypeReview::Saved(Err(message.clone())),
                _ => TypeReview::Declined,
            };
            (proposal, outcome)
        });
        match panel.page {
            _ if proposal.is_some() && panel.studio.is_none() => self.ontology.drop_for(id),
            Page::Error(_) if panel.studio.is_none() => self.ontology.drop_for(id),
            Page::Recovery { .. } => self.ontology.drop_for(id),
            _ => {
                let slot = panel.studio.take().map_or(Slot::Empty, Slot::Ready);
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
        let refresh = panel
            .proposal
            .as_ref()
            .map(|p| (p.draft.clone(), p.mapping.clone()));
        if refresh.is_some()
            && (mode != Mode::ReadOnlySnapshot
                || panel
                    .studio
                    .as_ref()
                    .is_some_and(|studio| studio.unsaved(cx)))
        {
            panel.page = Page::Error(
                "The destination or Studio draft changed. Review the proposal again.".into(),
            );
            cx.notify();
            return;
        }
        let Some(session) = self.route.workspace_mut().begin_session_change(id) else {
            return;
        };
        let mut proposal = panel.proposal.take();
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
        let pending = cx.background_spawn(async move {
            drop(session);
            let identity = store_identity(&database);
            let saved = if let Some((draft, _)) = &refresh {
                review.confirm_for_task(&identity, &settings, options, draft.task.origin())
            } else {
                review.confirm(&identity, &settings, options)
            };
            let reopened =
                open_session_with_limits(&RelateEngine, &database, mode, safe_mode, limits);
            // On a stale review, keep the unsaved editor text but compare it
            // against the fresh reader on the next attempt.
            let latest = if refresh.is_none() && matches!(saved, Err(SaveError::Database(_))) {
                reopened
                    .as_ref()
                    .ok()
                    .and_then(|reader| relatitor_core::ontology::get(reader, options).wait().ok())
            } else {
                None
            };
            let preview = refresh.filter(|_| saved.is_ok()).map(|(draft, mapping)| {
                reopened
                    .as_ref()
                    .map_err(|error| error.to_string())
                    .and_then(|reader| clarification::refresh(reader, &settings, draft, mapping))
            });
            (saved, reopened, review, latest, preview, identity)
        });
        cx.spawn(async move |this, cx| {
            let (saved, reopened, review, latest, preview, identity) = pending.await;
            let mut result = Some(reopened);
            let unwanted = this
                .update(cx, |shell, cx| {
                    if matches!(
                        saved,
                        Ok(()) | Err(SaveError::SavedWithoutHistory(_) | SaveError::Database(_))
                    ) {
                        shell.invalidate_fleet_ontology(identity, cx);
                    }
                    let unwanted = shell
                        .route
                        .workspace_mut()
                        .finish_open(id, result.take().unwrap());
                    if let Some(Slot::Panel(panel)) = shell.ontology.0.get_mut(&id) {
                        panel.proposal = proposal.take();
                        match saved {
                            Ok(()) => {
                                let proposal = panel.proposal.take();
                                shell.ontology.drop_for(id); // read back the normalized YAML
                                if let Some((proposal, preview)) = proposal.zip(preview) {
                                    proposal.finish(shell, id, TypeReview::Saved(preview), cx);
                                }
                            }
                            Err(err @ SaveError::SavedWithoutHistory(_)) => {
                                panel.page = Page::Recovery {
                                    message: err.to_string(),
                                    original: review.original().unwrap_or_default().into(),
                                };
                            }
                            Err(err) => {
                                if panel.proposal.is_some() {
                                    // A proposal only hides a clean studio. Read the new version
                                    // when it is next visited after a failed confirmation.
                                    panel.studio = None;
                                } else if let (Some(studio), Some(original)) =
                                    (&mut panel.studio, latest)
                                {
                                    studio.original = original;
                                }
                                panel.page = Page::Error(err.to_string());
                            }
                        }
                    } else if let Some(proposal) = proposal.take() {
                        let outcome = match saved {
                            Ok(()) | Err(SaveError::SavedWithoutHistory(_)) => TypeReview::Saved(
                                Err("Ontology saved. Select the destination task again.".into()),
                            ),
                            Err(_) => TypeReview::DestinationClosed,
                        };
                        proposal.finish(shell, id, outcome, cx);
                    }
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
