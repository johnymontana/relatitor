//! Proposed meanings come from the stored descriptions. Only observed text
//! and directed pairs can be confirmed, including for a manual correction.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{MAX_STEPS, require_snapshot};
use crate::catalog::{self, Catalog, PropertyEntry, SchemaPattern};
use crate::engine::EngineSession;
use crate::ontology::{self, GraphModel, Neo4jType, Node, RelationshipTarget, StoredDocument};
use crate::session::{CancelToken, Params, Pending, RunOptions, Session, SessionError};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub label: String,
    pub property: String,
}

impl Field {
    pub fn new(label: &str, property: &str) -> Self {
        Self {
            label: label.into(),
            property: property.into(),
        }
    }
}

/// From the preceding role to the next text field. Forward follows the
/// relationship from start to end. The inverse is an explicit user choice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub rel_type: String,
    pub forward: bool,
    pub source: Field,
}

/// A reusable template. No local record ids, paths, excerpts or document text.
/// Reconfirm after a change to the document, even if its version did not move.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mapping {
    pub claim: Field,
    pub steps: Vec<Step>,
    ontology_digest: Option<[u8; 32]>,
}

#[derive(Clone, Debug)]
pub struct Suggestion {
    pub mapping: Mapping,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Includes mixed fields for generic search. Read only their string values.
    pub fields: Vec<Field>,
    pub patterns: Vec<SchemaPattern>,
    pub suggestions: Vec<Suggestion>,
    pub gaps: Vec<String>,
    properties: BTreeMap<String, Vec<PropertyEntry>>,
    ontology_digest: Option<[u8; 32]>,
}

impl Report {
    /// Confirm a suggestion, correct it or define roles on an unfamiliar store.
    /// An empty path identifies a claim with no known source role.
    pub fn confirm(&self, claim: Field, steps: Vec<Step>) -> Result<Mapping, String> {
        let mapping = Mapping {
            claim,
            steps,
            ontology_digest: self.ontology_digest,
        };
        self.validate(&mapping)?;
        Ok(mapping)
    }

    pub fn validate(&self, mapping: &Mapping) -> Result<(), String> {
        if mapping.steps.len() > MAX_STEPS {
            return Err(format!("Choose at most {MAX_STEPS} source links."));
        }
        self.check_field(&mapping.claim)?;
        let mut current = &mapping.claim.label;
        for step in &mapping.steps {
            self.check_field(&step.source)?;
            self.check_link(current, step)?;
            current = &step.source.label;
        }
        if self.ontology_digest != mapping.ontology_digest {
            return Err("The stored ontology changed. Review the roles again.".into());
        }
        Ok(())
    }

    fn check_field(&self, field: &Field) -> Result<(), String> {
        let Field { label, property } = field;
        let Some(entry) = self
            .properties
            .get(label)
            .and_then(|props| props.iter().find(|p| &p.name == property))
        else {
            return Err(format!("No observed property {label}.{property}."));
        };
        let observed = catalog::base_types(&entry.types);
        if observed != ["STRING"] {
            return Err(format!(
                "{label}.{property} needs STRING. Observed {}.",
                observed.join(", ")
            ));
        }
        Ok(())
    }

    fn check_link(&self, current: &str, step: &Step) -> Result<(), String> {
        let kind = &step.rel_type;
        if kind.eq_ignore_ascii_case("MENTIONS") {
            return Err("MENTIONS gives context only. Choose a source relationship.".into());
        }
        let target = step.source.label.as_str();
        let (from, to) = if step.forward {
            (current, target)
        } else {
            (target, current)
        };
        if !self
            .patterns
            .iter()
            .any(|p| p.from == from && p.rel_type == *kind && p.to == to)
        {
            return Err(format!(
                "No observed ({from})-[:{kind}]->({to}). Check the endpoints and direction."
            ));
        }
        Ok(())
    }
}

/// Only called for a requested read, never by discovery or grouping.
pub fn inspect(session: &Session) -> Pending<Report> {
    let kind = session.kind();
    session.submit(move |engine, cancel| {
        require_snapshot(kind)?;
        read_mapping(engine, cancel)
    })
}

pub(in crate::fleet) fn inspect_catalog(
    session: &Session,
    catalog: &Catalog,
    document: Result<Arc<StoredDocument>, SessionError>,
) -> Pending<Report> {
    let kind = session.kind();
    let properties = catalog
        .labels
        .iter()
        .map(|label| (label.name.clone(), label.properties.clone()))
        .collect();
    session.submit(move |engine, cancel| {
        require_snapshot(kind)?;
        let patterns = catalog::observed_patterns(engine, &RunOptions::background(), cancel)?;
        Ok(interpret(properties, patterns, document?.as_ref()))
    })
}

pub(super) fn read_mapping(
    engine: &mut dyn EngineSession,
    cancel: &CancelToken,
) -> Result<Report, SessionError> {
    let options = RunOptions::background();
    let properties =
        catalog::read_properties(|s| engine.run(s, &Params::new(), &options, cancel))?.nodes;
    read_with_properties(engine, cancel, properties)
}

fn read_with_properties(
    engine: &mut dyn EngineSession,
    cancel: &CancelToken,
    properties: BTreeMap<String, Vec<PropertyEntry>>,
) -> Result<Report, SessionError> {
    let options = RunOptions::background();
    let patterns = catalog::observed_patterns(engine, &options, cancel)?;
    let yaml = ontology::read(engine, &options, cancel)?;
    let document = yaml.map_or(StoredDocument::Absent, StoredDocument::parse);
    Ok(interpret(properties, patterns, &document))
}

fn interpret(
    properties: BTreeMap<String, Vec<PropertyEntry>>,
    patterns: Vec<SchemaPattern>,
    document: &StoredDocument,
) -> Report {
    let mut report = Report {
        properties,
        patterns,
        ..Report::default()
    };
    for (label, entries) in &report.properties {
        for entry in entries {
            if catalog::base_types(&entry.types).contains(&"STRING") {
                report.fields.push(Field::new(label, &entry.name));
            }
        }
    }
    match document {
        StoredDocument::Absent => report
            .gaps
            .push("No stored ontology. Browse the observed graph or define roles.".into()),
        StoredDocument::PreviewDisabled => report.gaps.push(
            "Ontology preview is disabled. Browse the observed graph or define roles.".into(),
        ),
        StoredDocument::Valid(doc) => {
            report.ontology_digest = Some(Sha256::digest(doc.source().as_bytes()).into());
            report.suggest(doc.model());
        }
        StoredDocument::Invalid { source, problems } => {
            report.ontology_digest = Some(Sha256::digest(source.as_bytes()).into());
            let detail = problems.first().map_or("", |e| e.message.as_str());
            report
                .gaps
                .push(format!("Invalid stored ontology. {detail}"));
        }
    }
    report
}

// Deliberately narrow cues. Ambiguous or missing descriptions stay available
// for manual interpretation. A label or relationship name alone never suffices.
fn describes(description: &str, cues: &[&str]) -> bool {
    let lower = description.to_lowercase();
    let mut words = lower.split(|c: char| !c.is_alphanumeric());
    !words
        .clone()
        .any(|w| matches!(w, "not" | "never" | "no" | "unrelated" | "without"))
        && words.any(|w| cues.contains(&w))
}

const CLAIM: &[&str] = &["claim", "observation"];

pub(in crate::fleet) fn endpoint<'a>(
    model: &'a GraphModel,
    end: &RelationshipTarget,
) -> Option<(&'a str, &'a Node)> {
    let (id, node) = if end.node.is_empty() {
        model
            .nodes
            .iter()
            .find(|(id, n)| n.labels.identifier.as_deref().unwrap_or(id) == end.label)?
    } else {
        model.nodes.get_key_value(&end.node)?
    };
    let label = node.labels.identifier.as_deref().unwrap_or(id);
    // A single observed pair cannot prove a conjunction of endpoint labels.
    (node.labels.implied.is_empty() && (end.label.is_empty() || end.label == label))
        .then_some((label, node))
}

impl Report {
    fn wording(&self, label: &str, node: &Node) -> Result<(Field, String), String> {
        let mut fields = node.properties.iter().filter(|(id, p)| {
            let key = p.name.as_deref().unwrap_or(id);
            matches!(key, "text" | "body" | "summary" | "content" | "result")
                || describes(&p.description, CLAIM)
        });
        let Some((id, prop)) = fields.next() else {
            return Err(format!("{label} has no declared wording field."));
        };
        if fields.next().is_some() || !node.labels.implied.is_empty() {
            return Err(format!(
                "Confirm the wording field and required labels for {label}."
            ));
        }
        let key = prop.name.as_deref().unwrap_or(id);
        if !prop.description.trim().is_empty()
            && !describes(
                &prop.description,
                &[
                    "claim",
                    "observation",
                    "wording",
                    "content",
                    "text",
                    "body",
                    "summary",
                    "message",
                    "decision",
                    "result",
                ],
            )
        {
            return Err(format!(
                "Review the description of {label}.{key}. {}",
                prop.description
            ));
        }
        if prop.r#type != Neo4jType::String {
            return Err(format!(
                "{label}.{key} declares {}. Choose a STRING field.",
                prop.r#type
            ));
        }
        let field = Field::new(label, key);
        self.check_field(&field)?;
        let reason = format!(
            "{label}.{} is declared and observed as STRING. {} {}",
            key, node.description, prop.description
        );
        Ok((field, reason.trim_end().into()))
    }

    fn suggest(&mut self, model: &GraphModel) {
        for (id, node) in &model.nodes {
            if !describes(&node.description, CLAIM)
                && !node
                    .properties
                    .values()
                    .any(|p| describes(&p.description, CLAIM))
            {
                continue;
            }
            let label = node.labels.identifier.as_deref().unwrap_or(id);
            let (claim, reason) = match self.wording(label, node) {
                Ok(pair) => pair,
                Err(gap) => {
                    self.gaps.push(gap);
                    continue;
                }
            };
            let mut reasons = vec![reason];
            let mut steps = Vec::new();
            let mut current = label;
            while steps.len() < MAX_STEPS {
                let mut links = model.relationships.values().filter(|r| {
                    !r.r#type.eq_ignore_ascii_case("MENTIONS")
                        && describes(
                            &r.description,
                            &["source", "extracted", "cites", "citation"],
                        )
                        && endpoint(model, &r.from).is_some_and(|(from, _)| from == current)
                });
                let Some(link) = links.next() else { break };
                let Some((next, target)) = endpoint(model, &link.to) else {
                    self.gaps.push(format!(
                        "Check the required endpoint labels of {}.",
                        link.r#type
                    ));
                    break;
                };
                if links.next().is_some()
                    || target.description.trim().is_empty()
                    || next == label
                    || steps.iter().any(|step: &Step| step.source.label == next)
                {
                    self.gaps.push(format!(
                        "Confirm the source of {current}. Its path is ambiguous."
                    ));
                    break;
                }
                let (source, reason) = match self.wording(next, target) {
                    Ok(pair) => pair,
                    Err(gap) => {
                        self.gaps.push(gap);
                        break;
                    }
                };
                let step = Step {
                    rel_type: link.r#type.clone(),
                    forward: true,
                    source,
                };
                if let Err(gap) = self.check_link(current, &step) {
                    self.gaps.push(gap);
                    break;
                }
                reasons.push(format!(
                    "Observed ({current})-[:{}]->({next}). {}",
                    link.r#type, link.description
                ));
                reasons.push(reason);
                steps.push(step);
                current = next;
            }
            if steps.len() == MAX_STEPS {
                self.gaps.push(format!("Suggestion limited to {MAX_STEPS} links. Check for further sources at {current}."));
            }
            if steps.is_empty() {
                self.gaps
                    .push(format!("No verified source role for {label}."));
            }
            let mapping = Mapping {
                claim,
                steps,
                ontology_digest: self.ontology_digest,
            };
            self.suggestions.push(Suggestion { mapping, reasons });
        }
        if self.suggestions.is_empty() {
            self.gaps.push(
                "No unambiguous claim or observation with observed text. Browse or define roles."
                    .into(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_document_keeps_observed_fields_and_directions() {
        let fields = BTreeMap::from([(
            "Check".into(),
            vec![PropertyEntry {
                name: "summary".into(),
                types: vec!["STRING NOT NULL".into()],
                mandatory: None,
            }],
        )]);
        let link = SchemaPattern::new("Log", "REPORTS", "Check");
        let report = interpret(
            fields,
            vec![link.clone()],
            &StoredDocument::parse("nodes: [".into()),
        );
        assert!(report.gaps[0].contains("Invalid stored ontology"));
        assert!(report.suggestions.is_empty());
        assert_eq!(report.fields, [Field::new("Check", "summary")]);
        assert_eq!(report.patterns, [link]);
    }
}
