//! Document handling for the ontology service. The engine's public document
//! codec carries both the spec version and the validators behind db.ontology.set.
//! Using it here keeps validation independent of a database or a writer lease.

use std::path::Path;

use relate_ontology::{
    DocumentFormat, OntologyError, canonical_json, parse_ontology_document,
    parse_stored_ontology_document, render_ontology_document,
};
use saphyr::{LoadableYamlNode, MarkedYaml, Marker, SafelyIndex, YamlData};

// These are the published Ontology Graph Spec types that Relate re-exports.
// Property maps retain the order the person wrote them in.
pub(crate) use relate_ontology::IndexMap;
pub use relate_ontology::{
    Constraint, ConstraintType, CustomValue, GraphModel, Labels, MAX_SUPPORTED_SPEC_VERSION,
    Neo4jType, Node, PINNED_SCHEMA_URI, Property, Relationship, RelationshipTarget,
};

/// The decoder expands `must_exist` into EXISTS. Its property references are
/// document identifiers, which may differ from the keys stored in the graph.
pub(crate) fn required_keys<'a>(
    properties: &'a IndexMap<String, Property>,
    constraints: &'a IndexMap<String, Constraint>,
) -> impl Iterator<Item = &'a String> {
    constraints
        .values()
        .filter(|c| c.r#type == ConstraintType::Exists)
        .flat_map(|c| &c.properties)
        .map(|id| {
            properties
                .get(id)
                .and_then(|p| p.name.as_ref())
                .unwrap_or(id)
        })
}

/// One-based line and character column in the person's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl From<Marker> for Position {
    fn from(marker: Marker) -> Self {
        Self {
            line: marker.line(),
            column: marker.col() + 1,
        }
    }
}

/// An engine diagnostic or a file read failure. Keep unlocated problems
/// visible in the list even when the editor cannot mark a position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    pub position: Option<Position>,
}

fn unlocated(error: impl std::fmt::Display) -> Vec<Problem> {
    vec![Problem {
        message: error.to_string(),
        position: None,
    }]
}

/// Validated source and the typed model for that exact source. A graph edit
/// constructs a new document, so a failed edit leaves the old pair intact.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    source: String,
    model: GraphModel,
}

impl Document {
    /// Parse and validate YAML (or JSON). Relate's typed reader also checks
    /// the published schema, catching unknown members that set would discard.
    pub fn parse(source: impl Into<String>) -> Result<Self, Vec<Problem>> {
        let source = source.into();
        let model =
            parse_ontology_document(source.as_bytes()).map_err(|error| problems(&source, error))?;
        Ok(Self { source, model })
    }

    /// Read a file once into an unsaved, validated draft.
    pub fn from_file(path: &Path) -> Result<Self, Vec<Problem>> {
        let source = std::fs::read_to_string(path)
            .map_err(|error| unlocated(format!("{}: {error}", path.display())))?;
        Self::parse(source)
    }

    /// The original bytes as text, including comments, spacing and line endings.
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn model(&self) -> &GraphModel {
        &self.model
    }

    /// Write a new model in the engine's YAML notation and validate the result.
    pub fn from_model(model: &GraphModel) -> Result<Self, Vec<Problem>> {
        let json = canonical_json(model).map_err(unlocated)?;
        let yaml =
            render_ontology_document(json.as_bytes(), DocumentFormat::Yaml).map_err(unlocated)?;
        Self::parse(yaml)
    }

    /// Write a graph edit. Keep the source verbatim for a round trip and
    /// patch scalar changes in place where possible. Structural changes use
    /// the engine's YAML renderer, which expands shorthand and omits comments.
    pub fn updated(&self, model: &GraphModel) -> Result<Self, Vec<Problem>> {
        let before = canonical_json(&self.model).map_err(unlocated)?;
        let after = canonical_json(model).map_err(unlocated)?;
        if before == after {
            return Ok(self.clone());
        }
        if let Some(text) = patch_scalars(&self.source, &before, &after)
            && let Ok(doc) = Self::parse(text)
            && canonical_json(&doc.model).as_ref().ok() == Some(&after)
        {
            return Ok(doc);
        }
        Self::from_model(model)
    }
}

/// The typed reader returns the first failure and its path. For semantic
/// errors the engine's stored-document reader gives every issue in order,
/// one per line with a JSON pointer in parentheses (Relate 1.6.0).
fn problems(source: &str, error: OntologyError) -> Vec<Problem> {
    let path = match &error {
        OntologyError::UnsupportedSpecVersion { .. } => "/schema",
        OntologyError::Validation { path, .. } => path,
        OntologyError::Syntax { .. } => "/",
        // Only ask the YAML loader for positions once Relate's own depth
        // and alias checks have passed.
        _ => return unlocated(error),
    };
    let docs = match MarkedYaml::load_from_str(source) {
        Ok(docs) => docs,
        Err(scan) => {
            return vec![Problem {
                message: error.to_string(),
                position: Some((*scan.marker()).into()),
            }];
        }
    };
    let Some(root) = docs.first() else {
        return unlocated(error);
    };
    let locate = |path: &str| {
        let mut node = root;
        for segment in path.trim_start_matches('/').split('/') {
            let key = segment.replace("~1", "/").replace("~0", "~");
            let child = match node.data {
                YamlData::Sequence(_) => key.parse::<usize>().ok().and_then(|i| node.get(i)),
                _ => node.get(key),
            };
            let Some(child) = child else { break };
            node = child;
        }
        Some(node.span.start.into())
    };
    if let Err(OntologyError::StoredInvalid { rendered }) =
        parse_stored_ontology_document(source.as_bytes())
        && !rendered.starts_with("decode:")
    {
        return rendered
            .lines()
            .map(|line| Problem {
                message: line.to_owned(),
                position: line
                    .strip_suffix(')')
                    .and_then(|s| s.rsplit_once(" ("))
                    .and_then(|(_, path)| locate(path)),
            })
            .collect();
    }
    vec![Problem {
        message: error.to_string(),
        position: locate(path),
    }]
}

/// Compare the two typed models, walking the original YAML only where a
/// value changed. JSON scalar literals are valid in YAML too. Spans are
/// character indices, so collect changes before splicing in one pass.
fn patch_scalars(source: &str, before: &str, after: &str) -> Option<String> {
    type Json = serde_json::Value;
    type Edit = (usize, usize, String);

    fn collect(node: &MarkedYaml<'_>, a: &Json, b: &Json, edits: &mut Vec<Edit>) -> Option<()> {
        if a == b {
            return Some(());
        }
        match (a, b) {
            (Json::Object(old), Json::Object(new)) if old.len() == new.len() => {
                for (key, value) in old {
                    let changed = new.get(key)?;
                    if changed != value {
                        collect(node.get(key.as_str())?, value, changed, edits)?;
                    }
                }
            }
            _ if matches!(node.data, YamlData::Value(_)) && !b.is_object() && !b.is_array() => {
                edits.push((
                    node.span.start.index(),
                    node.span.end.index(),
                    b.to_string(),
                ));
            }
            _ => return None,
        }
        Some(())
    }

    let docs = MarkedYaml::load_from_str(source).ok()?;
    let mut edits = Vec::new();
    collect(
        docs.first()?,
        &serde_json::from_str(before).ok()?,
        &serde_json::from_str(after).ok()?,
        &mut edits,
    )?;
    edits.sort_by_key(|e| e.0);
    let mut text = String::new();
    let mut chars = source.chars();
    let mut cursor = 0;
    for (start, end, replacement) in edits {
        text.extend(chars.by_ref().take(start.checked_sub(cursor)?));
        chars.by_ref().take(end.checked_sub(start)?).for_each(drop);
        text.push_str(&replacement);
        cursor = end;
    }
    text.extend(chars);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = include_str!("../../../../fixtures/src/ontology.yaml");

    #[test]
    fn scalar_edits_keep_comments_order_and_unicode() {
        let source = SOURCE
            .replace("People,", "Pessoas é,")
            .replace("age:", "age: # keep");
        let doc = Document::parse(&source).unwrap();
        let mut model = doc.model().clone();
        model.name = "New: # title".into();
        model.nodes["person"].description = "Another".into();
        let updated = doc.updated(&model).unwrap();
        assert_eq!(
            updated.source(),
            source
                .replace("Relatitor basic fixture", "\"New: # title\"")
                .replace("A person.", "\"Another\"")
        );
    }

    #[test]
    fn semantic_problems_each_name_their_source_position() {
        let invalid = SOURCE
            .replace("node: company", "node: missing-company")
            .replace("node: city", "node: missing-city");
        let problems = Document::parse(invalid).unwrap_err();
        assert_eq!(problems.len(), 2, "{problems:?}");
        for (problem, (name, line)) in problems
            .iter()
            .zip([("missing-company", 52), ("missing-city", 62)])
        {
            assert!(problem.message.contains(name), "{problem:?}");
            assert_eq!(problem.position, Some(Position { line, column: 13 }));
        }
    }

    #[test]
    fn a_structural_edit_keeps_the_property_order_and_revalidates() {
        let doc = Document::parse(SOURCE).unwrap();
        let mut model = doc.model().clone();
        model.nodes["person"].properties.insert(
            "phone".into(),
            Property {
                r#type: Neo4jType::String,
                ..Default::default()
            },
        );
        let changed = doc.updated(&model).unwrap();
        let names: Vec<_> = changed.model().nodes["person"]
            .properties
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(names, ["id", "name", "age", "active", "phone"]);
        model.nodes.shift_remove("person");
        assert!(doc.updated(&model).is_err());
        assert_eq!(doc.source(), SOURCE);
    }

    #[test]
    fn invalid_documents_point_to_the_source() {
        let wrong_version = SOURCE.replace("1.2.0", "9.9.0");
        let errors = Document::parse(wrong_version).unwrap_err();
        assert_eq!(errors[0].position.unwrap().line, 4);
        let syntax = Document::parse("nodes:\n  x: [bad\n  : ]\n").unwrap_err();
        assert!(syntax[0].position.is_some());
        let invalid = SOURCE.replace("type: INTEGER", "type: INVALID");
        let errors = Document::parse(invalid).unwrap_err();
        assert_eq!(errors[0].position.unwrap().line, 15, "{errors:?}");
    }
}
