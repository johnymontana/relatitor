//! A Fleet proposal borrows the destination's Studio review. Its author keeps
//! the original draft for remapping until the new vocabulary is verified.

use gpui::Context;
use relatitor_core::{
    explore::lines::CandidatePath,
    fleet::clarification::{Draft, Mapping, Preview},
    ontology::{Review, SaveError},
    session::{RunOptions, Session, SessionError},
    settings::{SettingsStore, StoreIdentity},
    shell::{DatabaseId, Mode},
};

use super::{Page, Shell, Slot, Studio, TAB, compare};

pub(super) type Refreshed = Result<Box<Preview>, String>;
const RESELECT: &str = "Ontology saved. Select the destination task again.";

/// A saved document is permanent even when refreshing the task fails.
pub(in crate::shell) enum TypeReview {
    Declined,
    DestinationClosed,
    Conflict(String),
    Saved(Result<Box<Preview>, String>),
}

type Return = Box<dyn FnOnce(&mut Shell, DatabaseId, TypeReview, &mut Context<Shell>)>;

pub(super) struct Proposal {
    pub(super) draft: Draft,
    pub(super) mapping: Mapping,
    done: Return,
}

impl Proposal {
    pub(super) fn summary(&self) -> String {
        let path = CandidatePath {
            from: self.draft.task.owner().name().into(),
            steps: vec![self.mapping.link.clone()],
        };
        format!(
            "{} · Wording in {} · Citation in {} · Excerpt in {}",
            path.words(),
            self.mapping.text,
            self.mapping.citation,
            self.mapping.excerpt
        )
    }

    pub(super) fn finish(
        self,
        shell: &mut Shell,
        id: DatabaseId,
        outcome: TypeReview,
        cx: &mut Context<Shell>,
    ) {
        if shell.route.is_showing(TAB) && shell.workspace().active_id() == Some(id) {
            shell.navigate(cx, |route| route.show_fleet());
        }
        (self.done)(shell, id, outcome, cx);
    }
}

impl Shell {
    /// Use the open destination's own snapshot. A declined proposal never
    /// appears in the editor or changes the author's clarification.
    pub(in crate::shell) fn review_clarification_types(
        &mut self,
        id: DatabaseId,
        draft: &Draft,
        mapping: &Mapping,
        done: impl FnOnce(&mut Shell, DatabaseId, TypeReview, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(reader) = self
            .workspace()
            .get(id)
            .filter(|db| db.mode() == Mode::ReadOnlySnapshot)
            .and_then(|db| db.session())
        else {
            done(
                self,
                id,
                TypeReview::Conflict("Open a snapshot of the destination first.".into()),
                cx,
            );
            return;
        };
        let available = match self.ontology.0.get(&id) {
            None | Some(Slot::Empty) => true,
            Some(Slot::Ready(studio)) => {
                !studio.pending && studio.valid() && studio.form.is_none() && !studio.unsaved(cx)
            }
            _ => false,
        };
        if !available {
            done(
                self,
                id,
                TypeReview::Conflict(
                    "Finish the current draft or review in Ontology first.".into(),
                ),
                cx,
            );
            return;
        }

        let read = draft.inspect(reader);
        let proposal = Box::new(Proposal {
            draft: draft.clone(),
            mapping: mapping.clone(),
            done: Box::new(done),
        });
        let mapping = mapping.clone();
        self.ontology.0.entry(id).or_insert(Slot::Empty);
        self.open_ontology_panel(
            id,
            Some(proposal),
            move || {
                let vocabulary = read
                    .wait()
                    .map_err(|e| e.to_string())?
                    .map_err(|_| "Select the destination task again.")?;
                let proposed = vocabulary.propose(&mapping)?;
                compare(
                    vocabulary.original().map(str::to_owned),
                    Ok(proposed.document().clone()),
                    false,
                )
            },
            cx,
        );
        self.activate_database(id, cx);
        self.select_tab(TAB, cx);
    }
}

impl Proposal {
    pub(super) fn check_destination(
        mode: Mode,
        studio: Option<&Studio>,
        cx: &Context<Shell>,
    ) -> Result<(), String> {
        if mode != Mode::ReadOnlySnapshot || studio.is_some_and(|studio| studio.unsaved(cx)) {
            return Err(
                "The destination or Studio draft changed. Review the proposal again.".into(),
            );
        }
        Ok(())
    }

    pub(super) fn closed(page: &Page) -> TypeReview {
        match page {
            Page::Recovery { message, .. } => TypeReview::Saved(Err(message.clone())),
            _ => TypeReview::DestinationClosed,
        }
    }

    pub(super) fn dismissed(page: &Page) -> TypeReview {
        match page {
            Page::Error(message) => TypeReview::Conflict(message.clone()),
            Page::Recovery { .. } => Self::closed(page),
            _ => TypeReview::Declined,
        }
    }

    pub(super) fn prepare(&self) -> TypeSave {
        TypeSave {
            draft: self.draft.clone(),
            mapping: self.mapping.clone(),
        }
    }

    pub(super) fn complete(
        self: Box<Self>,
        shell: &mut Shell,
        id: DatabaseId,
        saved: Result<Refreshed, SaveError>,
        cx: &mut Context<Shell>,
    ) {
        if let Ok(preview) = saved {
            shell.ontology.drop_for(id);
            self.finish(shell, id, TypeReview::Saved(preview), cx);
        } else if let Some(Slot::Panel(panel)) = shell.ontology.0.get_mut(&id) {
            panel.studio = None;
            panel.proposal = Some(self);
        }
    }

    pub(super) fn finish_closed(
        self,
        shell: &mut Shell,
        id: DatabaseId,
        saved: Result<Refreshed, SaveError>,
        cx: &mut Context<Shell>,
    ) {
        let outcome = match saved {
            Ok(_) | Err(SaveError::SavedWithoutHistory(_)) => {
                TypeReview::Saved(Err(RESELECT.into()))
            }
            Err(_) => TypeReview::DestinationClosed,
        };
        self.finish(shell, id, outcome, cx);
    }
}

pub(super) struct TypeSave {
    draft: Draft,
    mapping: Mapping,
}

impl TypeSave {
    pub(super) fn confirm(
        self,
        review: &Review,
        identity: &StoreIdentity,
        settings: &SettingsStore,
        options: RunOptions,
        reopen: impl FnOnce() -> Result<Session, SessionError>,
    ) -> (Result<Refreshed, SaveError>, Result<Session, SessionError>) {
        let saved = self
            .draft
            .confirm_types(self.mapping, review, identity, settings, options);
        let reopened = reopen();
        let saved = saved.map(|confirmed| {
            reopened
                .as_ref()
                .ok()
                .and_then(|reader| confirmed.refresh(reader).wait().ok()?.ok())
                .map(Box::new)
                .ok_or_else(|| RESELECT.into())
        });
        (saved, reopened)
    }
}
