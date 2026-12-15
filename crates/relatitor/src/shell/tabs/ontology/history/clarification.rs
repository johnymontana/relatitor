//! A Fleet proposal borrows the destination's Studio review. Its author keeps
//! the original draft for remapping until the new vocabulary is verified.

use gpui::Context;
use relatitor_core::{
    explore::lines::CandidatePath,
    fleet::{
        clarification::{Draft, Mapping, Preview},
        references::Origin,
    },
    session::Session,
    settings::SettingsStore,
    shell::{DatabaseId, Mode},
};

use super::{Shell, Slot, TAB, compare};

/// A saved document is permanent even when refreshing the task fails.
#[cfg_attr(not(test), allow(dead_code))] // Consumed by the Fleet clarification form.
pub(in crate::shell) enum TypeReview {
    Declined,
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
    #[cfg_attr(not(test), allow(dead_code))] // Entry point for the Fleet clarification form.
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
                studio.valid() && studio.form.is_none() && !studio.unsaved(cx)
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

/// Saving changed the file stamp. Rebind only the complete key and exact
/// expected record, then let preview re-read and verify them and the mapping.
pub(super) fn refresh(
    reader: &Session,
    settings: &SettingsStore,
    mut draft: Draft,
    mapping: Mapping,
) -> Result<Box<Preview>, String> {
    const RESELECT: &str = "Ontology saved. Select the destination task again.";
    let task = &draft.task;
    let origin = Origin::capture(reader, Some(&settings.store_path())).map_err(|_| RESELECT)?;
    if task.key().is_empty()
        || task.origin().path() != origin.path()
        || task.origin().check_path().is_err()
    {
        return Err(RESELECT.into());
    }
    let keys = task.key().keys().cloned().collect::<Vec<_>>();
    draft.task = origin
        .record(task.owner().clone(), task.value().clone(), &keys)
        .map_err(|_| RESELECT)?;
    draft
        .preview(reader, mapping)
        .wait()
        .map_err(|err| err.to_string())?
        .map(Box::new)
        .map_err(|_| RESELECT.into())
}
