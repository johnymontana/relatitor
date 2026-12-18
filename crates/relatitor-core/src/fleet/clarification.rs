//! A clarification crosses databases only as reviewed text (AF12–15, AF20–21).
//! The caller supplies the destination session. No operation here takes a lease,
//! saves an ontology, or writes the stage.

mod vocabulary;
pub use vocabulary::Vocabulary;

use std::sync::Arc;

use super::references::{Citation, Issue, Origin, RecordRef, TaskRef};
use crate::edit::{Change, ElementId, GroupPolicy, Precommit, Stage};
use crate::engine::EngineSession;
use crate::explore::lines::PathStep;
use crate::inspect::Neighbour;
use crate::ontology::{Review, SaveError};
use crate::result::{Map, Value};
use crate::session::{CancelToken, Pending, RunOptions, Session, SessionError};
use crate::settings::{SettingsStore, StoreIdentity};

/// The three approved values copied onto the new note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Wording,
    Reference,
    Excerpt,
}

impl Role {
    pub const ALL: [Self; 3] = [Self::Wording, Self::Reference, Self::Excerpt];

    pub fn title(self) -> &'static str {
        match self {
            Self::Wording => "Wording",
            Self::Reference => "Reference",
            Self::Excerpt => "Excerpt",
        }
    }
}

/// The step starts at the task. For (Note)-[:ABOUT]->(Task), forward is false.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub link: PathStep,
    fields: [String; Role::ALL.len()],
}

impl Mapping {
    pub fn new(link: PathStep, text: String, citation: String, excerpt: String) -> Self {
        let mut mapping = Self {
            link,
            fields: Default::default(),
        };
        *mapping.field_mut(Role::Wording) = text;
        *mapping.field_mut(Role::Reference) = citation;
        *mapping.field_mut(Role::Excerpt) = excerpt;
        mapping
    }

    pub fn field(&self, role: Role) -> &str {
        &self.fields[role as usize]
    }

    fn field_mut(&mut self, role: Role) -> &mut String {
        &mut self.fields[role as usize]
    }

    pub fn assigned_to(&self, name: &str) -> Option<Role> {
        Role::ALL
            .into_iter()
            .find(|&role| !name.is_empty() && self.field(role) == name)
    }

    fn fields(&self) -> [&str; 3] {
        Role::ALL.map(|role| self.field(role))
    }

    fn check_names(&self) -> Result<(), String> {
        let fields = self.fields();
        for (i, name) in fields.iter().enumerate() {
            if name.trim().is_empty() || fields[..i].contains(name) {
                return Err(
                    "Choose three distinct properties for wording, reference and excerpt.".into(),
                );
            }
        }
        Ok(())
    }
}

fn unsupported(message: impl Into<String>) -> SessionError {
    SessionError::Unsupported {
        message: message.into(),
    }
}

/// Keep this while reviewing or declining an independent ontology proposal.
/// After a save, select the task in the new snapshot and preview again.
#[derive(Clone, Debug)]
pub struct Draft {
    pub task: RecordRef,
    pub wording: String,
    pub citation: Citation,
}

impl Draft {
    pub fn inspect(&self, session: &Session) -> Pending<Result<Vocabulary, Issue>> {
        let separate = self.citation.separate_from(self.task.origin());
        self.task.checked(session, move |record, engine, cancel| {
            if !separate || !matches!(record.value(), Value::Node(_)) {
                return Ok(Err(Issue::Unverifiable));
            }
            Vocabulary::read(engine, cancel, record.owner().name()).map(Ok)
        })
    }

    /// Bind the immutable review to the chosen task, all its mapped notes and
    /// links, the exact document, and the three values the developer approved.
    pub fn preview(&self, session: &Session, mapping: Mapping) -> Pending<Result<Preview, Issue>> {
        let draft = self.clone();
        self.task.checked(session, move |record, engine, cancel| {
            draft.preview_on(record, mapping, engine, cancel)
        })
    }

    /// Run on a background thread after releasing the reader. Only a
    /// successful write grants one refresh on the reopened snapshot.
    pub fn confirm_types(
        self,
        mapping: Mapping,
        review: &Review,
        id: &StoreIdentity,
        settings: &SettingsStore,
        options: RunOptions,
    ) -> Result<SavedTypes, SaveError> {
        review.confirm_for_task(id, settings, options, self.task.origin())?;
        Ok(SavedTypes {
            draft: self,
            mapping,
            settings: settings.store_path(),
        })
    }

    fn preview_on(
        self,
        record: RecordRef,
        mapping: Mapping,
        engine: &mut dyn EngineSession,
        cancel: &CancelToken,
    ) -> Result<Result<Preview, Issue>, SessionError> {
        let draft = self;
        if !draft.citation.separate_from(record.origin())
            || !matches!(record.value(), Value::Node(_))
        {
            return Ok(Err(Issue::Unverifiable));
        }
        if draft.wording.trim().is_empty() {
            return Err(unsupported("Enter the clarification wording."));
        }
        let vocabulary = Vocabulary::read(engine, cancel, record.owner().name())?;
        vocabulary.validate(&mapping).map_err(unsupported)?;
        let target = TaskRef::read(record, mapping.link.clone(), engine, cancel)?;
        Ok(target.map(|target| Preview {
            draft,
            target,
            mapping,
            ontology: vocabulary.digest(),
            duplicates_reviewed: false,
        }))
    }
}

/// A confirmed proposal, consumed when the destination is reopened.
pub struct SavedTypes {
    draft: Draft,
    mapping: Mapping,
    settings: std::path::PathBuf,
}

impl SavedTypes {
    pub fn refresh(self, session: &Session) -> Pending<Result<Preview, Issue>> {
        let mut draft = self.draft;
        draft.task.clone().after_type_save(
            session,
            &self.settings,
            move |record, engine, cancel| {
                draft.task = record.clone();
                draft.preview_on(record, self.mapping, engine, cancel)
            },
        )
    }
}

#[derive(Clone, Debug)]
pub struct Preview {
    draft: Draft,
    target: TaskRef,
    mapping: Mapping,
    ontology: Option<[u8; 32]>,
    duplicates_reviewed: bool,
}

impl Preview {
    pub fn draft(&self) -> &Draft {
        &self.draft
    }

    pub fn target(&self) -> &TaskRef {
        &self.target
    }

    pub fn mapping(&self) -> &Mapping {
        &self.mapping
    }

    /// Same wording or same source may repeat earlier guidance. Show all
    /// mapped notes as well so the developer can check for other conflicts.
    pub fn duplicates(&self) -> impl Iterator<Item = &Neighbour> {
        self.target.notes().iter().filter(|note| {
            let same = |key: &str, text: &str| {
                matches!(note.node.properties.get(key), Some(Value::String(value)) if value == text)
            };
            same(self.mapping.field(Role::Wording), &self.draft.wording)
                || same(self.mapping.field(Role::Reference), self.draft.citation.reference())
        })
    }

    pub fn duplicates_reviewed(&self) -> bool {
        self.duplicates_reviewed
    }

    pub fn needs_duplicate_review(&self) -> bool {
        !self.duplicates_reviewed() && self.duplicates().next().is_some()
    }

    /// Only this immutable preview can receive the explicit acknowledgement.
    pub fn acknowledge_duplicates(&mut self) {
        self.duplicates_reviewed = true;
    }

    /// A new stage for the destination's existing edit review. Never append
    /// this proposal to an unrelated set of changes.
    pub fn stage(&self, session: &Session) -> Pending<Result<Stage, Issue>> {
        let editing = session.is_editor();
        let current = self.target.record().current(session);
        let preview = self.clone();
        session.submit(move |engine, cancel| {
            if !editing {
                return Err(unsupported("Enter edit mode in the destination first."));
            }
            let editor = match current.verify() {
                Ok(editor) => editor,
                Err(issue) => return Ok(Err(issue)),
            };
            let id = match preview.recheck(&editor, engine, cancel)? {
                Ok(id) => id,
                Err(issue) => return Ok(Err(issue)),
            };
            if preview.needs_duplicate_review() {
                return Err(unsupported(
                    "Review the existing notes with this wording or citation first.",
                ));
            }
            let mut stage = Stage::new();
            let note = stage.temporary_id();
            let edge = stage.temporary_id();
            let task = ElementId::Stored(id);
            let new = ElementId::Temporary(note);
            let map = &preview.mapping;
            let (start, end) = if map.link.forward {
                (task, new)
            } else {
                (new, task)
            };
            let citation = &preview.draft.citation;
            let properties = Map::from([
                (
                    map.field(Role::Wording).into(),
                    Value::String(preview.draft.wording.clone()),
                ),
                (
                    map.field(Role::Reference).into(),
                    Value::String(citation.reference().into()),
                ),
                (
                    map.field(Role::Excerpt).into(),
                    Value::String(citation.excerpt().into()),
                ),
            ]);
            stage.push_group_with(
                [
                    Change::CreateNode {
                        temporary: note,
                        labels: vec![map.link.to.clone()],
                        properties,
                    },
                    Change::CreateRelationship {
                        temporary: edge,
                        start,
                        end,
                        kind: map.link.rel_type.clone(),
                        properties: Map::new(),
                    },
                ],
                GroupPolicy {
                    indivisible: true,
                    exclusive: true,
                    precommit: Some(Arc::new(Lease { editor, preview })),
                },
            );
            Ok(Ok(stage))
        })
    }

    fn recheck(
        &self,
        editor: &Origin,
        engine: &mut dyn EngineSession,
        cancel: &CancelToken,
    ) -> Result<Result<i64, Issue>, SessionError> {
        let id = self.target.recheck_on(Ok(editor.clone()), engine, cancel)?;
        if id.is_ok() {
            let vocabulary = Vocabulary::read(engine, cancel, self.target.record().owner().name())?;
            if vocabulary.digest() != self.ontology || vocabulary.validate(&self.mapping).is_err() {
                return Ok(Err(Issue::Changed));
            }
        }
        Ok(id)
    }
}

/// Recheck on the same writer thread immediately before the transaction.
/// Even a second commit queued on this lease must see the first one's note.
#[derive(Debug)]
struct Lease {
    editor: Origin,
    preview: Preview,
}

impl Precommit for Lease {
    fn check(
        &self,
        engine: &mut dyn EngineSession,
        cancel: &CancelToken,
    ) -> Result<(), SessionError> {
        self.preview
            .recheck(&self.editor, engine, cancel)?
            .map(|_| ())
            .map_err(|_| {
                unsupported("Review the destination, task and notes again before committing.")
            })
    }
}
