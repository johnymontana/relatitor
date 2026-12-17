//! One immutable review for both a new draft and a restore (issue #64).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::{Duration, SystemTime};

use super::{
    ConfirmedEdit, Document, GraphModel, Node, Problem, Property, Relationship, commit_checked,
};
use crate::fleet::{context::OntologyName, references::Origin};
use crate::session::{RunOptions, SessionError};
use crate::settings::{OntologyVersion, SettingsError, SettingsStore, StoreIdentity};

/// A local archive row. A failed comparison never hides the original YAML.
pub struct Revision {
    pub id: String,
    pub archived: String,
    pub name: String,
    pub version: String,
    pub summary: Option<String>,
    pub document: String,
}

/// Read off the UI thread. Compare against the stored model, never the
/// unsaved editor. Only the chosen revision needs a full YAML diff.
pub fn history(
    settings: &SettingsStore,
    id: &StoreIdentity,
    current: Option<&str>,
) -> Result<Vec<Revision>, SettingsError> {
    let current = current.map(Document::parse).transpose();
    Ok(settings
        .ontology_revisions(id)?
        .into_iter()
        .map(|(key, entry)| {
            let draft = Document::parse(&entry.document).ok();
            let metadata = draft.as_ref().map(OntologyName::from);
            let summary = draft
                .as_ref()
                .zip(current.as_ref().ok())
                .map(|(draft, current)| {
                    summary(current.as_ref().map(Document::model), draft.model())
                });
            Revision {
                id: key,
                archived: chrono::DateTime::<chrono::Local>::from(entry.at)
                    .format("%Y-%m-%d %H:%M:%S%.3f")
                    .to_string(),
                name: metadata
                    .as_ref()
                    .and_then(|m| m.name.clone())
                    .unwrap_or_else(|| {
                        if draft.is_some() {
                            "Unnamed ontology"
                        } else {
                            "Unreadable ontology"
                        }
                        .into()
                    }),
                version: metadata
                    .and_then(|m| m.version)
                    .unwrap_or_else(|| "No version".into()),
                summary,
                document: entry.document,
            }
        })
        .collect())
}

fn summary(current: Option<&GraphModel>, draft: &GraphModel) -> String {
    let (details, _) = changes(current, draft);
    let Some(first) = details.first() else {
        return "Same model as current".into();
    };
    // A new node type is more useful than metadata or a generated type id.
    let mut label = draft
        .nodes
        .iter()
        .find(|(id, _)| current.is_none_or(|model| !model.nodes.contains_key(*id)))
        .map(|(id, node)| {
            format!(
                "Added node {}",
                node.labels.identifier.as_ref().unwrap_or(id)
            )
        })
        .unwrap_or_else(|| first.clone());
    if details.len() > 1 {
        label.push_str(&format!(" · {} more", details.len() - 1));
    }
    label
}

/// Indices into [Review::changes] by semantic change, independent of YAML
/// line differences. Each group retains the type and property order.
#[derive(Default)]
pub struct ChangeGroups {
    pub added: Vec<usize>,
    pub changed: Vec<usize>,
    pub removed: Vec<usize>,
}

/// The exact pair of documents shown for confirmation. Rebuilding the diff
/// from the editor at confirmation could write changes the person never saw.
pub struct Review {
    original: Option<String>,
    draft: Document,
    changes: Vec<String>,
    groups: ChangeGroups,
    diff: String,
}

impl Review {
    /// Use the unmodified result of [super::get] for original. For a restore,
    /// parse the chosen history entry as the draft. No writer is acquired.
    pub fn new(original: Option<&str>, draft: Document) -> Result<Self, Vec<Problem>> {
        let stored = original.map(Document::parse).transpose()?;
        let (changes, groups) = changes(stored.as_ref().map(Document::model), draft.model());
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
            groups,
            diff,
        })
    }

    /// Includes the type's metadata separately from its individual properties.
    /// A text-only change (for example a comment) won't survive Relate's
    /// normalization, so it needs no write and creates no history entry.
    pub fn changes(&self) -> &[String] {
        &self.changes
    }

    pub fn groups(&self) -> &ChangeGroups {
        &self.groups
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

fn changes(before: Option<&GraphModel>, after: &GraphModel) -> (Vec<String>, ChangeGroups) {
    let before = before.map(parts).unwrap_or_default();
    let after = parts(after);
    let mut changes = Vec::new();
    let mut groups = ChangeGroups::default();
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
        let (group, verb) = match (old, new) {
            (None, _) => (&mut groups.added, "Added"),
            (_, None) => (&mut groups.removed, "Removed"),
            _ => (&mut groups.changed, "Changed"),
        };
        group.push(changes.len());
        changes.push(match (old, new) {
            (None, Some(Property(prop))) | (Some(Property(prop)), None) => {
                format!("{verb} {label} · {}", prop.r#type)
            }
            (Some(Property(from)), Some(Property(to))) if from.r#type != to.r#type => {
                format!("{verb} {label} · {} → {}", from.r#type, to.r#type)
            }
            _ => format!("{verb} {label}"),
        });
    }
    (changes, groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = include_str!("../../../../fixtures/src/ontology.yaml");

    #[test]
    fn history_revisions_show_local_dates_milliseconds_and_semantic_changes() {
        use chrono::{Local, TimeZone};
        let temp = tempfile::tempdir().unwrap();
        let settings = SettingsStore::at(temp.path());
        let id = StoreIdentity::new(temp.path().join("example.rl"), None);
        let project = SOURCE
            .replace("nodes:", "nodes:\n  p:\n    label: Project")
            .replace("version: 1.0.0", "version: 1.0.1");
        let archive = |day, ms, document: &str| {
            let at = SystemTime::from(Local.with_ymd_and_hms(2026, 12, day, 17, 6, 12).unwrap())
                + Duration::from_millis(ms);
            settings
                .archive_ontology(
                    &id,
                    OntologyVersion {
                        at,
                        document: document.into(),
                    },
                )
                .unwrap();
        };
        archive(16, 301, SOURCE);
        archive(17, 301, SOURCE);
        archive(17, 302, &project);
        let versions = history(&settings, &id, Some(SOURCE)).unwrap();
        assert_eq!(versions[0].archived, "2026-12-17 17:06:12.302");
        assert_eq!(versions[1].archived, "2026-12-17 17:06:12.301");
        assert_eq!(versions[2].archived, "2026-12-16 17:06:12.301");
        assert_eq!(versions[0].name, "Relatitor basic fixture");
        assert_eq!(versions[0].version, "1.0.1");
        assert_eq!(
            versions[0].summary.as_deref(),
            Some("Added node Project · 1 more")
        );
        assert_eq!(
            versions[1].summary.as_deref(),
            Some("Same model as current")
        );
        // Even identical documents with an identical timestamp are distinct.
        archive(17, 302, &project);
        let again = history(&settings, &id, Some(SOURCE)).unwrap();
        assert_ne!(again[0].id, again[1].id);
        assert_eq!(again[1].id, versions[0].id);

        let invalid = "nodes: [";
        archive(17, 303, invalid);
        let mixed = history(&settings, &id, Some(SOURCE)).unwrap();
        assert_eq!(mixed[0].document, invalid);
        assert!(mixed[0].summary.is_none());
        assert!(mixed[1].summary.is_some());
        let unavailable = history(&settings, &id, Some(invalid)).unwrap();
        assert!(unavailable.iter().all(|row| row.summary.is_none()));
        assert_eq!(unavailable[1].version, "1.0.1");
    }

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
        assert_eq!(review.groups().added, [3]);
        assert_eq!(review.groups().changed, [0, 2]);
        assert_eq!(review.groups().removed, [1, 4]);
    }

    #[test]
    fn ontology_targets_count_a_first_document_as_additions_only() {
        let review = Review::new(None, Document::parse(SOURCE).unwrap()).unwrap();
        assert_eq!(
            review.groups().added,
            (0..review.changes().len()).collect::<Vec<_>>()
        );
        assert!(review.groups().removed.is_empty());
        assert!(review.groups().changed.is_empty());
    }

    #[test]
    fn comments_alone_are_visible_but_cannot_replace_the_stored_model() {
        let draft = Document::parse(format!("{SOURCE}# only a comment\n")).unwrap();
        let review = Review::new(Some(SOURCE), draft).unwrap();
        assert!(review.changes().is_empty());
        assert!(review.groups().added.is_empty());
        assert!(review.groups().changed.is_empty());
        assert!(review.groups().removed.is_empty());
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
