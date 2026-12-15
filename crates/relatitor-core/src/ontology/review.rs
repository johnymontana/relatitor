//! One immutable review for both a new draft and a restore (issue #64).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::{Duration, SystemTime};

use super::{
    ConfirmedEdit, Document, GraphModel, Node, Problem, Property, Relationship, commit_checked,
};
use crate::fleet::references::Origin;
use crate::session::{RunOptions, SessionError};
use crate::settings::{OntologyVersion, SettingsError, SettingsStore, StoreIdentity};

/// The exact pair of documents shown for confirmation. Rebuilding the diff
/// from the editor at confirmation could write changes the person never saw.
pub struct Review {
    original: Option<String>,
    draft: Document,
    changes: Vec<String>,
    diff: String,
}

impl Review {
    /// Use the unmodified result of [super::get] for original. For a restore,
    /// parse the chosen history entry as the draft. No writer is acquired.
    pub fn new(original: Option<&str>, draft: Document) -> Result<Self, Vec<Problem>> {
        let stored = original.map(Document::parse).transpose()?;
        let changes = changes(stored.as_ref().map(Document::model), draft.model());
        // A large, wholly rewritten document may be shown as a coarser
        // replacement once the algorithm's time budget runs out.
        let diff = similar::TextDiff::configure()
            .timeout(Duration::from_millis(200))
            .diff_lines(original.unwrap_or_default(), draft.source())
            .unified_diff()
            .to_string();
        Ok(Self {
            original: original.map(str::to_owned),
            draft,
            changes,
            diff,
        })
    }

    /// Includes the type's metadata separately from its individual properties.
    /// A text-only change (for example a comment) won't survive Relate's
    /// normalization, so it needs no write and creates no history entry.
    pub fn changes(&self) -> &[String] {
        &self.changes
    }

    pub fn text_diff(&self) -> &str {
        &self.diff
    }

    pub fn original(&self) -> Option<&str> {
        self.original.as_deref()
    }

    /// Blocks. Follow the session handoff in [super::commit]. Archive only
    /// after the writer has rechecked the original and changed the ontology.
    /// The two stores cannot participate in one transaction, so report a
    /// post-commit archive failure separately and retain the original here.
    pub fn confirm(
        &self,
        id: &StoreIdentity,
        settings: &SettingsStore,
        options: RunOptions,
    ) -> Result<(), SaveError> {
        self.confirm_checked(id, settings, options, || Ok(()))
    }

    /// A Fleet type proposal belongs to the selected task's original store.
    /// Check before history access and again under the dedicated writer lease.
    pub fn confirm_for_task(
        &self,
        id: &StoreIdentity,
        settings: &SettingsStore,
        options: RunOptions,
        origin: &Origin,
    ) -> Result<(), SaveError> {
        self.confirm_checked(id, settings, options, || {
            origin.check_destination(&id.path, &settings.store_path())
        })
    }

    fn confirm_checked(
        &self,
        id: &StoreIdentity,
        settings: &SettingsStore,
        options: RunOptions,
        check_destination: impl Fn() -> Result<(), SessionError>,
    ) -> Result<(), SaveError> {
        if self.changes.is_empty() {
            return Err(SaveError::Unchanged);
        }
        check_destination().map_err(SaveError::Database)?;
        if self.original.is_some() {
            // Never replace a document when history is already unavailable.
            settings
                .ontology_versions(id)
                .map_err(SaveError::HistoryUnavailable)?;
        }
        commit_checked(
            &id.path,
            self.original(),
            ConfirmedEdit::Save(&self.draft),
            options,
            check_destination,
        )
        .map_err(SaveError::Database)?;
        if let Some(document) = &self.original {
            let version = OntologyVersion {
                at: SystemTime::now(),
                document: document.clone(),
            };
            settings
                .archive_ontology(id, version)
                .map_err(SaveError::SavedWithoutHistory)?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum SaveError {
    Unchanged,
    HistoryUnavailable(SettingsError),
    Database(SessionError),
    SavedWithoutHistory(SettingsError),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unchanged => f.write_str("There are no changes to the stored ontology."),
            Self::HistoryUnavailable(err) => write!(f, "Cannot keep the previous ontology. {err}"),
            Self::Database(err) => err.fmt(f),
            Self::SavedWithoutHistory(err) => write!(
                f,
                "Ontology saved. Could not keep the previous version. {err}"
            ),
        }
    }
}

impl std::error::Error for SaveError {}

// Keep keys structured so that e.g. a node and a relationship with the same
// id, or property names containing punctuation, cannot hide each other.
type Key = (&'static str, String, Option<String>);

#[derive(PartialEq)]
enum Definition {
    Metadata(Box<GraphModel>),
    Node(Box<Node>),
    Relationship(Box<Relationship>),
    Property(Box<Property>),
}

fn parts(model: &GraphModel) -> BTreeMap<Key, Definition> {
    let mut model = model.clone();
    let mut parts = BTreeMap::new();
    for (id, mut node) in std::mem::take(&mut model.nodes) {
        for (key, prop) in std::mem::take(&mut node.properties) {
            parts.insert(
                ("node", id.clone(), Some(key)),
                Definition::Property(Box::new(prop)),
            );
        }
        parts.insert(("node", id, None), Definition::Node(Box::new(node)));
    }
    for (id, mut rel) in std::mem::take(&mut model.relationships) {
        for (key, prop) in std::mem::take(&mut rel.properties) {
            parts.insert(
                ("relationship", id.clone(), Some(key)),
                Definition::Property(Box::new(prop)),
            );
        }
        parts.insert(
            ("relationship", id, None),
            Definition::Relationship(Box::new(rel)),
        );
    }
    parts.insert(
        ("document", "metadata".into(), None),
        Definition::Metadata(Box::new(model)),
    );
    parts
}

fn changes(before: Option<&GraphModel>, after: &GraphModel) -> Vec<String> {
    let before = before.map(parts).unwrap_or_default();
    let after = parts(after);
    let mut changes = Vec::new();
    for key @ (kind, id, name) in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
        let old = before.get(key);
        let new = after.get(key);
        if old == new {
            continue;
        }
        let mut label = format!("{kind} {id}");
        if let Some(name) = name {
            label.push('.');
            label.push_str(name);
        }
        use Definition::Property;
        changes.push(match (old, new) {
            (None, Some(Property(prop))) => format!("Added {label} · {}", prop.r#type),
            (Some(Property(prop)), None) => format!("Removed {label} · {}", prop.r#type),
            (Some(Property(from)), Some(Property(to))) if from.r#type != to.r#type => {
                format!("Changed {label} · {} → {}", from.r#type, to.r#type)
            }
            (None, _) => format!("Added {label}"),
            (_, None) => format!("Removed {label}"),
            _ => format!("Changed {label}"),
        });
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = include_str!("../../../../fixtures/src/ontology.yaml");

    #[test]
    fn fleet_writer_refuses_replacement_even_with_the_same_ontology() {
        use crate::engine::RelateEngine;
        use crate::session::{Location, Session};
        use std::fs::rename;

        for populated in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let settings = SettingsStore::at(temp.path());
            let options = RunOptions::background();
            let create = |name: &str| {
                let path = temp.path().join(name);
                drop(relate::Database::open(path.to_str().unwrap()).unwrap());
                let id = StoreIdentity::from_path(&path, None);
                if populated {
                    Review::new(None, Document::parse(SOURCE).unwrap())
                        .unwrap()
                        .confirm(&id, &settings, options)
                        .unwrap();
                }
                id
            };
            let id = create("selected.rl");
            let replacement = create("other.rl");
            let parked = temp.path().join("parked.rl");
            let open = |id: &StoreIdentity| {
                Session::open_snapshot(&RelateEngine, &Location::path(&id.path)).unwrap()
            };
            let read = |id: &StoreIdentity| super::super::get(&open(id), options).wait().unwrap();
            let before = read(&id);
            assert_eq!(before, read(&replacement));
            let origin = Origin::capture(&open(&id), Some(&settings.store_path())).unwrap();
            let draft = Document::parse(SOURCE.replace("A person.", "Changed.")).unwrap();
            let review = Review::new(before.as_deref(), draft).unwrap();
            // Swap immediately after the first successful check, before the
            // history read and writer open. The second check must refuse SET.
            let result = review.confirm_checked(&id, &settings, options, || {
                origin.check_destination(&id.path, &settings.store_path())?;
                if !parked.exists() {
                    rename(&id.path, &parked).unwrap();
                    rename(&replacement.path, &id.path).unwrap();
                }
                Ok(())
            });
            assert!(matches!(
                result,
                Err(SaveError::Database(SessionError::Unsupported { .. }))
            ));
            assert_eq!(read(&id), before);
            rename(&id.path, &replacement.path).unwrap();
            rename(&parked, &id.path).unwrap();
            assert_eq!(read(&id), before);
            assert!(settings.ontology_versions(&id).unwrap().is_empty());
            review
                .confirm_for_task(&id, &settings, options, &origin)
                .unwrap();
            assert_ne!(read(&id), before);
            assert_eq!(
                settings.ontology_versions(&id).unwrap().len(),
                usize::from(populated)
            );
        }
    }

    #[test]
    fn a_review_reports_both_structural_and_line_changes() {
        let original = Document::parse(SOURCE).unwrap();
        let mut edited = original.model().clone();
        edited.nodes["person"].properties["age"].r#type = super::super::Neo4jType::Float;
        edited.nodes["person"].properties.shift_remove("active");
        edited.relationships["knows"]
            .properties
            .insert("score".into(), Property::default());
        edited.relationships.shift_remove("lives_in");
        edited.nodes["city"].description = "A place.".into();
        let draft = Document::from_model(&edited).unwrap();
        let review = Review::new(Some(SOURCE), draft).unwrap();
        assert_eq!(
            review.changes(),
            [
                "Changed node city",
                "Removed node person.active · BOOLEAN",
                "Changed node person.age · INTEGER → FLOAT",
                "Added relationship knows.score · ANY",
                "Removed relationship lives_in",
            ]
        );
        assert!(
            review
                .text_diff()
                .contains("-    description: A city people live in.")
        );
        assert!(review.text_diff().contains("+    description: A place."));
        assert_eq!(review.original(), Some(SOURCE));
    }

    #[test]
    fn comments_alone_are_visible_but_cannot_replace_the_stored_model() {
        let draft = Document::parse(format!("{SOURCE}# only a comment\n")).unwrap();
        let review = Review::new(Some(SOURCE), draft).unwrap();
        assert!(review.changes().is_empty());
        assert!(review.text_diff().contains("+# only a comment"));
        let temp = tempfile::tempdir().unwrap();
        let settings = SettingsStore::at(temp.path());
        let id = StoreIdentity::new(temp.path().join("missing.rl"), None);
        assert!(matches!(
            review.confirm(&id, &settings, RunOptions::background()),
            Err(SaveError::Unchanged)
        ));
        assert!(!id.path.exists());
        assert!(settings.ontology_versions(&id).unwrap().is_empty());
    }
}
