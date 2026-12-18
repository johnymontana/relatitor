//! One destination's available directed links and string fields. A type
//! approved in Ontology can be used before its first instance exists.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use super::{Mapping, PathStep, Role, unsupported};
use crate::catalog::{self, SchemaPattern};
use crate::engine::EngineSession;
use crate::fleet::evidence::mapping::endpoint;
use crate::ontology::{
    self, Document, GraphModel, Labels, Neo4jType, Node, PINNED_SCHEMA_URI,
    studio::{self, Edit},
};
use crate::session::{CancelToken, Params, RunOptions, SessionError};

#[derive(Clone, Debug)]
pub struct Vocabulary {
    pub task_label: String,
    /// Step from the task, with the available note properties in name order.
    pub links: BTreeMap<PathStep, BTreeSet<String>>,
    stored: Option<Document>,
}

impl Vocabulary {
    pub(super) fn read(
        engine: &mut dyn EngineSession,
        cancel: &CancelToken,
        task_label: &str,
    ) -> Result<Self, SessionError> {
        let options = RunOptions::background();
        let mut run = |s: &str| engine.run(s, &Params::new(), &options, cancel);
        let mut schema = catalog::read_properties(&mut run)?;
        catalog::read_constraints(run, &mut schema)?;
        let mut patterns = catalog::observed_patterns(engine, &options, cancel)?;
        // Two explicit endpoint constraints suffice even before the first link.
        for (kind, (from, to)) in &schema.endpoints {
            if !from.is_empty() && !to.is_empty() {
                patterns.push(SchemaPattern::new(from, kind, to));
            }
        }
        let stored = ontology::read(engine, &options, cancel)?
            .map(Document::parse)
            .transpose()
            .map_err(|_| unsupported("Validate the destination ontology first."))?;
        let mut fields = BTreeMap::<String, BTreeSet<String>>::new();
        for (label, properties) in &schema.nodes {
            let names = fields.entry(label.clone()).or_default();
            for entry in properties {
                if catalog::base_types(&entry.types) == ["STRING"] {
                    names.insert(entry.name.clone());
                }
            }
        }
        if let Some(doc) = &stored {
            let model = doc.model();
            for (id, node) in &model.nodes {
                let label = node.labels.identifier.as_ref().unwrap_or(id);
                let names = fields.entry(label.clone()).or_default();
                for (key, prop) in &node.properties {
                    let name = prop.name.as_ref().unwrap_or(key);
                    if !matches!(prop.r#type, Neo4jType::String | Neo4jType::Any) {
                        names.remove(name);
                    } else if !schema
                        .nodes
                        .get(label)
                        .is_some_and(|entries| entries.iter().any(|entry| entry.name == *name))
                    {
                        names.insert(name.clone());
                    }
                }
            }
            // A bad observed edge cannot authorize a direction the named
            // relationship explicitly excludes.
            patterns.retain(|p| !model.relationships.values().any(|r| r.r#type == p.rel_type));
            for rel in model.relationships.values() {
                if let (Some((from, _)), Some((to, _))) =
                    (endpoint(model, &rel.from), endpoint(model, &rel.to))
                {
                    patterns.push(SchemaPattern::new(from, &rel.r#type, to));
                }
            }
        }
        let mut links = BTreeMap::new();
        for pattern in patterns {
            if let Some((from, to)) = schema.endpoints.get(&pattern.rel_type)
                && ((!from.is_empty() && *from != pattern.from)
                    || (!to.is_empty() && *to != pattern.to))
            {
                continue;
            }
            for link in PathStep::from_pattern(&pattern, task_label) {
                if let Some(names) = fields.get(&link.to) {
                    links.insert(link, names.clone());
                }
            }
        }
        Ok(Self {
            task_label: task_label.into(),
            links,
            stored,
        })
    }

    pub fn original(&self) -> Option<&str> {
        self.stored.as_ref().map(Document::source)
    }

    pub(super) fn digest(&self) -> Option<[u8; 32]> {
        self.original()
            .map(|yaml| Sha256::digest(yaml.as_bytes()).into())
    }

    pub fn field_count_suffices(count: usize) -> bool {
        count >= Role::ALL.len()
    }

    pub fn preferred_link(&self) -> Option<&PathStep> {
        self.links
            .iter()
            .find(|(_, fields)| Self::field_count_suffices(fields.len()))
            .or_else(|| self.links.first_key_value())
            .map(|(link, _)| link)
    }

    /// Start each direction with just the conventional names present on that link.
    pub fn suggested(&self, link: &PathStep) -> Mapping {
        let fields = self.links.get(link);
        let eligible = |name: &str| {
            fields
                .and_then(|set| set.get(name))
                .cloned()
                .unwrap_or_default()
        };
        Mapping::new(
            link.clone(),
            eligible("text"),
            eligible("citation"),
            eligible("excerpt"),
        )
    }

    /// An empty name releases the property so another role can take it.
    pub fn assign(&self, mapping: &mut Mapping, role: Role, name: &str) -> bool {
        let Some(fields) = self.links.get(&mapping.link) else {
            return false;
        };
        if !name.is_empty()
            && (!fields.contains(name)
                || mapping.assigned_to(name).is_some_and(|owner| owner != role))
        {
            return false;
        }
        *mapping.field_mut(role) = name.into();
        true
    }

    pub fn validate(&self, mapping: &Mapping) -> Result<(), String> {
        mapping.check_names()?;
        let names = self
            .links
            .get(&mapping.link)
            .ok_or("Check the relationship type, direction and endpoints in the destination.")?;
        for field in mapping.fields() {
            if !names.contains(field) {
                return Err(format!(
                    "Choose an existing STRING property for {}.{field}.",
                    mapping.link.to
                ));
            }
        }
        Ok(())
    }

    /// A separate unsaved document. A first document describes just the
    /// selected task label and proposal. The caller presents the Studio diff
    /// against original() and follows its ordinary save and history flow.
    pub fn propose(&self, mapping: &Mapping) -> Result<studio::Draft, String> {
        mapping.check_names()?;
        let link = &mapping.link;
        if [link.to.as_str(), &link.rel_type]
            .into_iter()
            .chain(mapping.fields())
            .any(|name| name.trim() != name)
        {
            return Err("Remove surrounding spaces from the proposed names.".into());
        }
        let mut model = self
            .stored
            .as_ref()
            .map(|doc| doc.model().clone())
            .unwrap_or_else(|| GraphModel {
                schema: PINNED_SCHEMA_URI.into(),
                version: "1.0.0".into(),
                id: "schema-draft".into(),
                ..Default::default()
            });
        let mut tasks = model
            .nodes
            .iter()
            .filter(|(id, n)| n.labels.identifier.as_ref().unwrap_or(id) == &self.task_label);
        let task = match (tasks.next(), tasks.next()) {
            (Some((id, _)), None) => id.clone(),
            (None, None) if !model.nodes.contains_key(&self.task_label) => {
                model.nodes.insert(
                    self.task_label.clone(),
                    Node {
                        labels: Labels {
                            identifier: Some(self.task_label.clone()),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                );
                self.task_label.clone()
            }
            _ => return Err("Resolve the task type in Ontology first.".into()),
        };
        if model
            .nodes
            .iter()
            .any(|(id, n)| n.labels.identifier.as_ref().unwrap_or(id) == &link.to)
            || model
                .relationships
                .values()
                .any(|rel| rel.r#type == link.rel_type)
        {
            return Err("Choose a new label and relationship type for the proposal.".into());
        }
        let doc = Document::from_model(&model).map_err(|errors| {
            errors
                .into_iter()
                .map(|error| error.message)
                .collect::<Vec<_>>()
                .join("\n")
        })?;
        let (mut draft, note) = studio::Draft::new(doc).edit(Edit::Node(link.to.clone()))?;
        for key in mapping.fields() {
            draft = draft
                .edit(Edit::Property {
                    entry: note.clone(),
                    key: key.into(),
                    kind: "STRING".into(),
                })?
                .0;
        }
        let (from, to) = if link.forward {
            (task, link.to.clone())
        } else {
            (link.to.clone(), task)
        };
        draft
            .edit(Edit::Relationship {
                from,
                to,
                kind: link.rel_type.clone(),
            })
            .map(|(draft, _)| draft)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destination_fields_depend_on_the_link_and_each_property_has_one_role() {
        let link = PathStep {
            to: "Note".into(),
            rel_type: "ABOUT".into(),
            forward: false,
        };
        let other = PathStep {
            to: "Memo".into(),
            rel_type: "HAS".into(),
            forward: true,
        };
        let mut vocabulary = Vocabulary {
            task_label: "Task".into(),
            links: BTreeMap::from([
                (
                    link.clone(),
                    ["text", "citation", "excerpt"].map(String::from).into(),
                ),
                (other.clone(), ["body", "citation"].map(String::from).into()),
            ]),
            stored: None,
        };
        assert_eq!(vocabulary.preferred_link(), Some(&link));
        assert!(Vocabulary::field_count_suffices(
            vocabulary.links[&link].len()
        ));
        assert!(!Vocabulary::field_count_suffices(
            vocabulary.links[&other].len()
        ));
        let mut map = vocabulary.suggested(&link);
        vocabulary.validate(&map).unwrap();
        assert!(!vocabulary.assign(&mut map, Role::Wording, "body"));
        assert!(!vocabulary.assign(&mut map, Role::Wording, "citation"));
        assert_eq!(map.field(Role::Wording), "text");
        assert!(vocabulary.assign(&mut map, Role::Reference, ""));
        assert!(vocabulary.validate(&map).is_err());
        assert!(vocabulary.assign(&mut map, Role::Wording, "citation"));
        assert!(vocabulary.assign(&mut map, Role::Reference, "text"));
        vocabulary.validate(&map).unwrap();
        vocabulary.links.remove(&link);
        assert_eq!(vocabulary.preferred_link(), Some(&other));
        let mut map = vocabulary.suggested(&other);
        assert_eq!(map.fields(), ["", "citation", ""]);
        assert!(vocabulary.assign(&mut map, Role::Wording, "body"));
        assert!(!vocabulary.assign(&mut map, Role::Excerpt, "excerpt"));
        assert!(vocabulary.validate(&map).is_err());
    }
}
