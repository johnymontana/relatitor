//! The ontology studio's graph, source positions and graph edits (#63).
//! Every proposal produces another validated draft. It never touches the store.

use std::ops::Range;

use super::{
    Document, GraphModel, Labels, Neo4jType, Node, Position, Problem, Relationship,
    RelationshipTarget,
};
use crate::graph::{self, GraphNode, GraphRelationship, Selection, style};
use crate::settings::LabelColours;
use saphyr::{LoadableYamlNode, MarkedYaml, SafelyIndex};

/// Spec IDs are stable across label and type renames. They never enter the
/// data inspector, even if a user chooses a numeric type ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Node(String),
    Relationship(String),
}

impl Type {
    pub fn selection(&self) -> Selection {
        match self {
            Self::Node(id) => Selection::of_nodes([format!("node:{id}")]),
            Self::Relationship(id) => Selection {
                relationships: vec![format!("edge:{id}")],
                ..Default::default()
            },
        }
    }

    pub fn from_selection(selection: &Selection) -> Option<Self> {
        match (
            selection.nodes.as_slice(),
            selection.relationships.as_slice(),
        ) {
            ([n], []) => Some(Self::Node(n.strip_prefix("node:")?.into())),
            ([], [r]) => Some(Self::Relationship(r.strip_prefix("edge:")?.into())),
            _ => None,
        }
    }

    pub fn name<'a>(&'a self, model: &'a GraphModel) -> Option<&'a str> {
        match self {
            Self::Node(id) => Some(
                model
                    .nodes
                    .get(id)?
                    .labels
                    .identifier
                    .as_deref()
                    .unwrap_or(id),
            ),
            Self::Relationship(id) => Some(&model.relationships.get(id)?.r#type),
        }
    }

    pub fn properties<'a>(&self, model: &'a GraphModel) -> Vec<(&'a str, Neo4jType)> {
        let props = match self {
            Self::Node(id) => model.nodes.get(id).map(|n| &n.properties),
            Self::Relationship(id) => model.relationships.get(id).map(|r| &r.properties),
        };
        props
            .into_iter()
            .flatten()
            .map(|(k, p)| (k.as_str(), p.r#type))
            .collect()
    }
}

#[derive(Debug, Clone)]
struct Span {
    entry: Type,
    key: Range<usize>,
    end: usize,
}

/// Source ranges are built once for the validated text. The graph and text
/// share the same type ID even for repeated captions and self-loops.
#[derive(Debug, Clone)]
pub struct Draft {
    document: Document,
    spans: Vec<Span>,
}

impl Draft {
    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn parse(source: String) -> Result<Self, Vec<Problem>> {
        Document::parse(source).map(Self::new)
    }

    pub fn new(document: Document) -> Self {
        let mut spans = Vec::new();
        let source = document.source();
        let mut offsets: Vec<_> = source.char_indices().map(|(at, _)| at).collect();
        offsets.push(source.len());
        let byte = |n: usize| offsets.get(n).copied().unwrap_or(source.len());
        if let Ok(docs) = MarkedYaml::load_from_str(source)
            && let Some(root) = docs.first()
        {
            for section in ["nodes", "relationships"] {
                let Some(map) = root.get(section).and_then(|s| s.data.as_mapping()) else {
                    continue;
                };
                for (key, value) in map {
                    let Some(id) = key.data.as_str() else {
                        continue;
                    };
                    spans.push(Span {
                        entry: if section == "nodes" {
                            Type::Node(id.into())
                        } else {
                            Type::Relationship(id.into())
                        },
                        key: byte(key.span.start.index())..byte(key.span.end.index()),
                        end: byte(value.span.end.index()),
                    });
                }
            }
        }
        Self { document, spans }
    }

    pub fn at(&self, offset: usize) -> Option<Type> {
        self.spans
            .iter()
            .find(|s| (s.key.start..s.end).contains(&offset))
            .map(|s| s.entry.clone())
    }

    pub fn key(&self, entry: &Type) -> Option<Range<usize>> {
        self.spans
            .iter()
            .find(|s| &s.entry == entry)
            .map(|s| s.key.clone())
    }

    pub fn graph(&self, colours: Option<&LabelColours>) -> graph::GraphModel {
        let model = self.document.model();
        let nodes = model
            .nodes
            .iter()
            .map(|(id, n)| {
                let caption = n.labels.identifier.clone().unwrap_or_else(|| id.clone());
                let labels = vec![caption.clone()];
                GraphNode {
                    id: format!("node:{id}"),
                    caption,
                    slot: style::label_slot(colours, &labels),
                    labels,
                    size: graph::DEFAULT_NODE_SIZE,
                    pinned: None,
                    amount: None,
                }
            })
            .collect();
        // A valid spec can also describe a type without named endpoints.
        // Keep it editable in YAML, without inventing nodes to connect.
        let endpoint = |end: &RelationshipTarget| {
            let key = model
                .nodes
                .get_key_value(&end.node)
                .or_else(|| {
                    model.nodes.iter().find(|(_, n)| {
                        !end.label.is_empty() && n.labels.identifier.as_deref() == Some(&end.label)
                    })
                })?
                .0;
            Some(format!("node:{key}"))
        };
        let edges = model
            .relationships
            .iter()
            .filter_map(|(id, r)| {
                Some(GraphRelationship {
                    id: format!("edge:{id}"),
                    from: endpoint(&r.from)?,
                    to: endpoint(&r.to)?,
                    rel_type: r.r#type.clone(),
                    caption: r.r#type.clone(),
                    width: style::DEFAULT_REL_WIDTH,
                })
            })
            .collect();
        let mut graph = graph::GraphModel::new();
        graph
            .add(nodes, edges)
            .expect("IDs are distinct and both endpoints have a node");
        graph
    }

    /// Add a type with its initial name as the stable ID. Rename changes
    /// only the label or relationship type. References keep their meaning.
    pub fn edit(&self, edit: Edit) -> Result<(Self, Type), String> {
        let mut model = self.document.model().clone();
        let selected = match edit {
            Edit::Node(label) => {
                let label = name(&label)?;
                if model.nodes.contains_key(label) {
                    return Err("That node ID is already in use.".into());
                }
                model.nodes.insert(
                    label.into(),
                    Node {
                        labels: Labels {
                            identifier: Some(label.into()),
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                );
                Type::Node(label.into())
            }
            Edit::Relationship { from, to, kind } => {
                let kind = name(&kind)?;
                if model.relationships.contains_key(kind) {
                    return Err("That relationship ID is already in use.".into());
                }
                if !model.nodes.contains_key(&from) || !model.nodes.contains_key(&to) {
                    return Err("Choose two node types from this document.".into());
                }
                model.relationships.insert(
                    kind.into(),
                    Relationship {
                        r#type: kind.into(),
                        from: RelationshipTarget {
                            node: from,
                            ..Default::default()
                        },
                        to: RelationshipTarget {
                            node: to,
                            ..Default::default()
                        },
                        properties: Default::default(),
                        constraints: Default::default(),
                        extensions: Default::default(),
                        aliases: Vec::new(),
                        description: String::new(),
                        reference: String::new(),
                    },
                );
                Type::Relationship(kind.into())
            }
            Edit::Rename(entry, value) => {
                let value = name(&value)?;
                match &entry {
                    Type::Node(id) => {
                        let node = model.nodes.get_mut(id).ok_or(MISSING)?;
                        if let Some(old) = node.labels.identifier.replace(value.into()) {
                            for rel in model.relationships.values_mut() {
                                for end in [&mut rel.from, &mut rel.to] {
                                    if end.node.is_empty() && end.label == old {
                                        end.label = value.into();
                                    }
                                }
                            }
                        }
                    }
                    Type::Relationship(id) => {
                        model.relationships.get_mut(id).ok_or(MISSING)?.r#type = value.into()
                    }
                }
                entry
            }
            Edit::Property { entry, key, kind } => {
                let key = name(&key)?;
                let kind =
                    serde_json::from_value(serde_json::Value::String(kind.trim().to_uppercase()))
                        .map_err(|_| "Enter a property type such as STRING, INTEGER or DATE.")?;
                let props = match &entry {
                    Type::Node(id) => &mut model.nodes.get_mut(id).ok_or(MISSING)?.properties,
                    Type::Relationship(id) => {
                        &mut model.relationships.get_mut(id).ok_or(MISSING)?.properties
                    }
                };
                props.entry(key.into()).or_default().r#type = kind;
                entry
            }
        };
        self.document
            .updated(&model)
            .map(|doc| (Self::new(doc), selected))
            .map_err(|errors| {
                errors
                    .into_iter()
                    .map(|e| e.message)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
    }
}

const MISSING: &str = "Select an existing type.";

fn name(text: &str) -> Result<&str, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        Err("Enter a name.")
    } else {
        Ok(text)
    }
}

pub enum Edit {
    Node(String),
    Relationship {
        from: String,
        to: String,
        kind: String,
    },
    Rename(Type, String),
    Property {
        entry: Type,
        key: String,
        kind: String,
    },
}

impl Position {
    /// Map one-based Unicode positions to byte offsets for the code editor.
    pub fn offset(self, text: &str) -> usize {
        let start = if self.line <= 1 {
            0
        } else {
            text.match_indices('\n')
                .nth(self.line - 2)
                .map_or(text.len(), |(at, _)| at + 1)
        };
        let line = text[start..].split('\n').next().unwrap_or_default();
        start
            + line
                .char_indices()
                .nth(self.column.saturating_sub(1))
                .map_or(line.len(), |(at, _)| at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = include_str!("../../../../fixtures/src/ontology.yaml");

    #[test]
    fn selection_uses_document_ids_and_unicode_offsets_in_both_directions() {
        let draft = Draft::parse(SOURCE.replace("People", "ひと")).unwrap();
        let text = draft.document.source();
        let graph = draft.graph(None);
        assert_eq!(graph.nodes().len(), 3);
        assert_eq!(graph.relationships().len(), 3);
        for (entry, within, key) in [
            (Type::Node("person".into()), "age:", "person"),
            (Type::Relationship("knows".into()), "weight:", "knows"),
        ] {
            assert_eq!(draft.at(text.find(within).unwrap()), Some(entry.clone()));
            assert_eq!(
                Type::from_selection(&entry.selection()),
                Some(entry.clone())
            );
            assert_eq!(&text[draft.key(&entry).unwrap()], key);
        }
    }

    #[test]
    fn a_rename_keeps_label_only_endpoints_connected() {
        let draft = Draft::parse(SOURCE.replace("node: company", "label: Company")).unwrap();
        let (draft, _) = draft
            .edit(Edit::Rename(
                Type::Node("company".into()),
                "Employer".into(),
            ))
            .unwrap();
        assert_eq!(
            draft.document.model().relationships["works_at"].to.label,
            "Employer"
        );
        assert_eq!(draft.graph(None).relationships().len(), 3);
    }

    #[test]
    fn graph_edits_round_trip_into_a_new_graph() {
        let draft = Draft::parse(SOURCE.into()).unwrap();
        let (draft, book) = draft.edit(Edit::Node("Book".into())).unwrap();
        let (draft, _) = draft
            .edit(Edit::Rename(book.clone(), "Novel".into()))
            .unwrap();
        let (draft, edge) = draft
            .edit(Edit::Relationship {
                from: "person".into(),
                to: "Book".into(),
                kind: "READ".into(),
            })
            .unwrap();
        let (draft, _) = draft
            .edit(Edit::Property {
                entry: edge.clone(),
                key: "since".into(),
                kind: "integer".into(),
            })
            .unwrap();
        let (draft, _) = draft
            .edit(Edit::Property {
                entry: edge.clone(),
                key: "since".into(),
                kind: "date".into(),
            })
            .unwrap();
        let reparsed = Draft::parse(draft.document.source().into()).unwrap();
        assert_eq!(book.name(reparsed.document.model()), Some("Novel"));
        assert_eq!(
            edge.properties(reparsed.document.model()),
            [("since", Neo4jType::Date)]
        );
        assert_eq!(reparsed.graph(None).relationships().len(), 4);
        assert!(draft.edit(Edit::Node("Book".into())).is_err());
    }
}
