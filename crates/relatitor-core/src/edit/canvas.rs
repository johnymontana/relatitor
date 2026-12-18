//! Turn a graph gesture into an independent candidate stage (#70). The
//! caller validates it against the writer and checks that the original
//! revision and database still match before accepting it. Nothing here
//! mutates the displayed graph or opens a store.

mod typed_create;
pub use typed_create::{PropertyKey, node_keys, property_rows, typed_properties};

use std::collections::BTreeSet;
use std::fmt;
use std::ops::Range;

use serde::de::{self, Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value as Json;

use super::{Change, ElementId, Stage, Target, TempId, fields};
use crate::graph::{GraphModel, Selection, bridge, result_view::truncate_caption};
use crate::query;
use crate::result::{Map, Value};

/// Field order follows the same form on native and child graph surfaces.
#[derive(Clone, Debug, PartialEq)]
pub enum Gesture {
    /// Labels (comma separated), properties (JSON object).
    CreateNode,
    /// Relationship type, properties. One endpoint can be a new node
    /// (None) with labels and properties in the last two fields.
    Connect {
        from: Option<String>,
        to: Option<String>,
    },
    /// No fields. Non-detaching deletion, edges first.
    Delete(Selection),
}

pub fn graph_id(id: ElementId) -> String {
    match id {
        ElementId::Stored(n) => n.to_string(),
        ElementId::Temporary(t) => format!("pending:{}", t.get()),
    }
}

/// Only canonical graph ids. Schema ids, signs, whitespace and numeric
/// aliases must never silently refer to an existing element.
pub fn parse_id(text: &str) -> Result<ElementId, String> {
    let id = if let Some(value) = text.strip_prefix("pending:") {
        value
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .map(|n| ElementId::Temporary(TempId(n)))
    } else {
        text.parse::<i64>()
            .ok()
            .filter(|n| *n >= 0)
            .map(ElementId::Stored)
    };
    id.filter(|id| graph_id(*id) == text)
        .ok_or_else(|| "Choose a node or relationship in this result.".into())
}

fn name(text: &str, what: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_control) {
        return Err(format!("Enter a {what} without control characters."));
    }
    Ok(text.to_owned())
}

// serde_json turns an integer outside i64 and u64 into an approximate
// float. After syntax validation inspect integer tokens in the original
// text, skipping strings and leaving explicit floats and exponents alone.
fn parse_json<'de, T: Deserialize<'de>>(text: &'de str) -> Result<T, serde_json::Error> {
    let value = serde_json::from_str(text)?;
    let mut quoted = false;
    let mut escaped = false;
    let tokens = text.split(|c| {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        }
        !quoted && matches!(c, '{' | '}' | '[' | ']' | ':' | ',')
    });
    for token in tokens.map(str::trim) {
        if matches!(token.as_bytes().first(), Some(b'-' | b'0'..=b'9'))
            && !token.contains(['.', 'e', 'E'])
            && token.parse::<i64>().is_err()
        {
            return Err(de::Error::custom("Use a signed 64-bit integer."));
        }
    }
    Ok(value)
}

fn property(json: &Json) -> Result<Value, String> {
    fn scalar(json: &Json) -> Result<(), String> {
        match json {
            Json::Null => Err(
                "Use Remove in the Inspector to remove a property. Null cannot be stored.".into(),
            ),
            Json::Object(_) | Json::Array(_) => {
                Err("Use a scalar value or a flat list of scalar values.".into())
            }
            _ => Ok(()),
        }
    }
    if let Json::Array(items) = json {
        for item in items {
            scalar(item)?;
        }
    } else {
        scalar(json)?;
    }
    let value = query::from_json(json);
    if !fields::editable(&value) {
        return Err("Vector properties are read-only.".into());
    }
    Ok(value)
}

/// Property names and values checked by the canvas editors. Only the
/// object parser and the typed rows can construct this map.
#[derive(Debug, PartialEq)]
pub struct Properties(Map);

fn insert(map: &mut Map, key: String, value: Value) -> Result<(), &'static str> {
    if map.insert(key, value).is_some() {
        return Err("Give each property only once.");
    }
    Ok(())
}

struct ParsedObject(Map);

// Deserialize entries in order so duplicate property names cannot silently
// replace each other before the user sees the candidate.
impl<'de> Deserialize<'de> for ParsedObject {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = ParsedObject;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut pairs: A) -> Result<ParsedObject, A::Error> {
                let mut map = Map::new();
                while let Some((key, json)) = pairs.next_entry::<String, Json>()? {
                    let key = name(&key, "property name").map_err(de::Error::custom)?;
                    let value = property(&json).map_err(de::Error::custom)?;
                    insert(&mut map, key, value).map_err(de::Error::custom)?;
                }
                Ok(ParsedObject(map))
            }
        }
        d.deserialize_map(Object)
    }
}

/// Keep the parser's line and column and the exact properties field. A
/// relationship to a new node has two independent JSON objects.
#[derive(Debug)]
pub enum FormError {
    Properties {
        field: usize,
        message: String,
        range: Option<Range<usize>>,
    },
    Message(String),
}

impl From<String> for FormError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl fmt::Display for FormError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Properties { message, .. } => {
                write!(f, "Check Properties (JSON object). {message}")
            }
            Self::Message(message) => f.write_str(message),
        }
    }
}

/// Recheck only the edited field, without building another candidate stage.
pub fn properties(field: usize, text: &str) -> Result<Properties, FormError> {
    if text.trim().is_empty() {
        return Ok(Properties(Map::new()));
    }
    parse_json::<ParsedObject>(text)
        .map(|object| Properties(object.0))
        .map_err(|error| FormError::Properties {
            field,
            message: error.to_string(),
            range: property_range(text, &error),
        })
}

/// serde_json counts bytes from one and reports a trailing comma at
/// the closing delimiter. Select the comma so Delete fixes the input.
fn property_range(text: &str, error: &serde_json::Error) -> Option<Range<usize>> {
    if !error.is_syntax() || error.line() == 0 || error.column() == 0 {
        return None;
    }
    let start = text
        .split_inclusive('\n')
        .take(error.line() - 1)
        .map(str::len)
        .sum::<usize>();
    let offset = text.floor_char_boundary(start + error.column() - 1);
    let ch = text[offset..].chars().next()?;
    let before = text[..offset].trim_end();
    if matches!(ch, '}' | ']') && before.ends_with(',') {
        return Some(before.len() - 1..before.len());
    }
    Some(offset..offset + ch.len_utf8())
}

/// A creation payload independent of both the popup and the writer lease.
#[derive(Debug)]
pub struct NewNode {
    labels: Vec<String>,
    properties: Properties,
}

impl NewNode {
    pub fn new(labels: &str, properties: Properties) -> Result<Self, FormError> {
        Ok(Self {
            labels: Self::labels(labels)?,
            properties,
        })
    }

    pub fn labels(labels: &str) -> Result<Vec<String>, FormError> {
        let mut names = Vec::new();
        if !labels.trim().is_empty() {
            let mut seen = BTreeSet::new();
            for label in labels.split(',') {
                let label = name(label, "label")?;
                if !seen.insert(label.clone()) {
                    return Err(FormError::Message("Give each label only once.".into()));
                }
                names.push(label);
            }
        }
        Ok(names)
    }

    fn change(self, temporary: TempId) -> Change {
        Change::CreateNode {
            temporary,
            labels: self.labels,
            properties: self.properties.0,
        }
    }
}

/// Keep the two id spaces distinct even if a relationship and a node have
/// the same stored id. A preview may still display a deletion struck through.
struct Current<'a> {
    graph: &'a GraphModel,
    created: BTreeSet<Target>,
    deleted: BTreeSet<Target>,
}

impl<'a> Current<'a> {
    fn new(stage: &Stage, graph: &'a GraphModel) -> Self {
        let mut current = Self {
            graph,
            created: BTreeSet::new(),
            deleted: BTreeSet::new(),
        };
        for c in stage.changes() {
            match c {
                Change::CreateNode { temporary, .. } => {
                    current
                        .created
                        .insert(Target::Node(ElementId::Temporary(*temporary)));
                }
                Change::CreateRelationship { temporary, .. } => {
                    current
                        .created
                        .insert(Target::Relationship(ElementId::Temporary(*temporary)));
                }
                Change::DeleteNode { id, .. } => {
                    current.deleted.insert(Target::Node(*id));
                }
                Change::DeleteRelationship { id } => {
                    current.deleted.insert(Target::Relationship(*id));
                }
                _ => {}
            }
        }
        current
    }

    fn check(&self, target: Target) -> Result<ElementId, String> {
        let id = match target {
            Target::Node(id) | Target::Relationship(id) => id,
        };
        if matches!(id, ElementId::Temporary(_)) && !self.created.contains(&target) {
            return Err("That pending element is no longer staged.".into());
        }
        if self.deleted.contains(&target) {
            return Err("That element is already marked for deletion.".into());
        }
        Ok(id)
    }

    fn node(&self, text: &str) -> Result<ElementId, String> {
        let id = parse_id(text)?;
        self.graph
            .node(text)
            .ok_or("That node is no longer in the graph.")?;
        self.check(Target::Node(id))
    }

    fn edge(&self, text: &str) -> Result<ElementId, String> {
        let id = parse_id(text)?;
        let edge = self
            .graph
            .relationship(text)
            .ok_or("That relationship is no longer in the graph.")?;
        self.check(Target::Relationship(id))?;
        self.node(&edge.from)?;
        self.node(&edge.to)?;
        Ok(id)
    }

    fn deletion(&self, stage: &Stage, selection: &Selection) -> Result<Vec<Change>, String> {
        if selection.is_empty() {
            return Err("Select a node or relationship to delete.".into());
        }
        let nodes = selection
            .nodes
            .iter()
            .map(|n| self.node(n))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let edges = selection
            .relationships
            .iter()
            .map(|r| self.edge(r))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let incident = |edge, start, end| {
            (nodes.contains(&start) || nodes.contains(&end))
                && !edges.contains(&edge)
                && !self.deleted.contains(&Target::Relationship(edge))
        };
        let reason = "Delete the incident relationships first, or select them with the node.";
        if !nodes.is_empty() {
            for rel in self.graph.relationships() {
                if incident(parse_id(&rel.id)?, parse_id(&rel.from)?, parse_id(&rel.to)?) {
                    return Err(reason.into());
                }
            }
            // Pending edges may be outside this result, for example after
            // switching tabs. They also need an explicit deletion.
            for change in stage.changes() {
                if let Change::CreateRelationship {
                    temporary,
                    start,
                    end,
                    ..
                } = change
                    && incident(ElementId::Temporary(*temporary), *start, *end)
                {
                    return Err(reason.into());
                }
            }
        }
        // An incident edge absent from the result must never be removed
        // implicitly. A non-detaching delete lets Relate reject it safely.
        Ok(edges
            .into_iter()
            .map(|id| Change::DeleteRelationship { id })
            .chain(
                nodes
                    .into_iter()
                    .map(|id| Change::DeleteNode { id, detach: false }),
            )
            .collect())
    }
}

/// Resolve keyboard input against this graph only. Never guess which of
/// several equal captions the person meant, even if one was selected.
pub fn endpoint(graph: &GraphModel, text: &str) -> Result<String, String> {
    let text = text.trim();
    if let Some(id) = text.strip_prefix('#') {
        return graph
            .node(id)
            .map(|n| n.id.clone())
            .ok_or_else(|| "No such ID in view.".into());
    }
    if text.is_empty() {
        return Err("Enter a caption or #ID.".into());
    }
    let mut matches = graph
        .nodes()
        .iter()
        .filter(|n| n.caption.eq_ignore_ascii_case(text));
    let Some(first) = matches.next() else {
        return Err("No matching caption in view. Enter the caption or #ID.".into());
    };
    if let Some(other) = matches.next() {
        return Err(format!(
            "Several nodes share that caption. Enter an ID such as #{} or #{}.",
            first.id, other.id
        ));
    }
    Ok(first.id.clone())
}

/// Identify a property editor by the exact clicked element, including the
/// id space. Captions are only for display and may be shared by many nodes.
pub fn property_target(
    stage: &Stage,
    graph: &GraphModel,
    element: &bridge::Target,
) -> Result<(Target, String), String> {
    let current = Current::new(stage, graph);
    match element {
        bridge::Target::Node { id } => {
            let target = Target::Node(current.node(id)?);
            Ok((target, node_description(graph.node(id).unwrap())))
        }
        bridge::Target::Relationship { id } => {
            let target = Target::Relationship(current.edge(id)?);
            let edge = graph.relationship(id).unwrap();
            let kind = truncate_caption(&edge.rel_type, 32);
            let mut description = format!("{kind} · relationship #{id}");
            if !edge.caption.is_empty() && edge.caption != edge.rel_type {
                description = format!("{} · {description}", truncate_caption(&edge.caption, 48));
            }
            Ok((target, description.replace(['\n', '\r'], " ")))
        }
    }
}

/// Pending elements have no store record for the inspector to load.
pub fn pending_properties(stage: &Stage, target: Target) -> Option<&Map> {
    stage.changes().find_map(|change| match change {
        Change::CreateNode { properties, .. } | Change::CreateRelationship { properties, .. }
            if change.target() == target =>
        {
            Some(properties)
        }
        _ => None,
    })
}

fn node_description(node: &crate::graph::GraphNode) -> String {
    let label = node.labels.first().map_or("No label", String::as_str);
    let caption = truncate_caption(&node.caption, 48);
    let label = truncate_caption(label, 32);
    format!("{caption} · {label} · #{}", node.id).replace(['\n', '\r'], " ")
}

/// Describe the exact directed pair accepted by the canvas. A blank end
/// gets the id the candidate would allocate, without reserving it on Cancel.
pub fn direction(
    stage: &Stage,
    graph: &GraphModel,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<String, String> {
    let current = Current::new(stage, graph);
    let describe = |id: Option<&str>| -> Result<String, String> {
        let Some(id) = id else {
            let id = graph_id(ElementId::Temporary(stage.next_temporary_id()));
            return Ok(format!("New node · #{id} · labels below"));
        };
        current.node(id)?;
        Ok(node_description(graph.node(id).unwrap()))
    };
    Ok(format!(
        "From  {}\n→ To  {}",
        describe(from)?,
        describe(to)?
    ))
}

/// A new node can be the gesture itself or either end of a connection.
/// Keep its allocated id with the candidate so the caller can pin it.
#[derive(Debug)]
pub struct Candidate {
    pub stage: Stage,
    pub new_node: Option<TempId>,
}

/// Stage the validated map directly, regardless of which editor supplied it.
pub fn propose_node(stage: &Stage, node: NewNode) -> Candidate {
    let mut candidate = stage.clone();
    let temporary = candidate.temporary_id();
    candidate.push(node.change(temporary));
    Candidate {
        stage: candidate,
        new_node: Some(temporary),
    }
}

/// Return a new candidate, preserving the caller's stage, identifiers and
/// undo history on any error. A new end node and its edge are one undo step.
pub fn propose(
    stage: &Stage,
    graph: &GraphModel,
    gesture: &Gesture,
    values: &[String],
) -> Result<Candidate, FormError> {
    if let (Gesture::CreateNode, [labels, props]) = (gesture, values) {
        return Ok(propose_node(
            stage,
            NewNode::new(labels, properties(1, props)?)?,
        ));
    }
    let current = Current::new(stage, graph);
    let mut candidate = stage.clone();
    let mut new_node = None;
    match (gesture, values) {
        (Gesture::Connect { from, to }, [kind, props, more @ ..]) => {
            let kind = name(kind, "relationship type")?;
            let edge_properties = properties(1, props)?;
            let mut changes = Vec::new();
            let (start, end) = match (from, to, more) {
                (Some(a), Some(b), []) => (current.node(a)?, current.node(b)?),
                (Some(existing), None, [labels, props])
                | (None, Some(existing), [labels, props]) => {
                    let existing = current.node(existing)?;
                    let id = candidate.temporary_id();
                    changes.push(NewNode::new(labels, properties(3, props)?)?.change(id));
                    new_node = Some(id);
                    let new = ElementId::Temporary(id);
                    if from.is_some() {
                        (existing, new)
                    } else {
                        (new, existing)
                    }
                }
                _ => {
                    return Err(FormError::Message(
                        "Check the endpoints and their fields.".into(),
                    ));
                }
            };
            changes.push(Change::CreateRelationship {
                temporary: candidate.temporary_id(),
                start,
                end,
                kind,
                properties: edge_properties.0,
            });
            candidate.push_group(changes);
        }
        (Gesture::Delete(selection), []) => {
            candidate.push_group(current.deletion(stage, selection)?);
        }
        _ => {
            return Err(FormError::Message(
                "The fields changed. Open the form again.".into(),
            ));
        }
    }
    Ok(Candidate {
        stage: candidate,
        new_node,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RelateEngine;
    use crate::result::{Node, Relationship};
    use crate::session::{Location, Params, RunOptions, Session};

    fn graph(ids: &[&str], edges: &[(&str, &str, &str)]) -> GraphModel {
        let mut graph = GraphModel::new();
        let nodes = ids
            .iter()
            .map(|id| {
                let mut node = graph.node_from_result(&Node {
                    id: 0,
                    labels: vec!["Item".into()],
                    properties: Map::new(),
                });
                node.id = (*id).into();
                node
            })
            .collect();
        let relationships = edges
            .iter()
            .map(|(id, start, end)| {
                let mut edge = GraphModel::relationship_from_result(&Relationship {
                    id: 0,
                    start: 0,
                    end: 0,
                    rel_type: "R".into(),
                    properties: Map::new(),
                });
                edge.id = (*id).into();
                edge.from = (*start).into();
                edge.to = (*end).into();
                edge
            })
            .collect();
        graph.add(nodes, relationships).unwrap();
        graph
    }

    fn propose_fields(
        stage: &Stage,
        graph: &GraphModel,
        gesture: Gesture,
        values: &[&str],
    ) -> Result<Stage, FormError> {
        let values: Vec<_> = values.iter().map(|s| s.to_string()).collect();
        propose(stage, graph, &gesture, &values).map(|candidate| candidate.stage)
    }

    fn connect(from: &str, to: Option<&str>) -> Gesture {
        Gesture::Connect {
            from: Some(from.into()),
            to: to.map(String::from),
        }
    }

    #[test]
    fn ids_have_one_spelling_and_disjoint_spaces() {
        for id in [
            "0",
            "1",
            "9007199254740993",
            "9223372036854775807",
            "pending:8",
            "pending:18446744073709551615",
        ] {
            assert_eq!(graph_id(parse_id(id).unwrap()), id);
        }
        for id in [
            "",
            "01",
            "-1",
            "+2",
            " 1",
            "1 ",
            "schema:4",
            "9223372036854775808",
            "pending:0",
            "pending:01",
            "pending:-1",
            "pending:",
            "pending:18446744073709551616",
        ] {
            assert!(parse_id(id).is_err(), "{id}");
        }
    }

    #[test]
    fn connecting_existing_nodes_stages_one_parameterized_edge() {
        let stage = Stage::new();
        let graph = graph(&["1", "2"], &[]);
        let before = graph.snapshot();
        let result = propose_fields(
            &stage,
            &graph,
            connect("1", Some("2")),
            &["WORKS WITH", r#"{"name":"Ada's lab"}"#],
        )
        .unwrap();
        assert_eq!(result.len(), 1);
        let plan = result.compile();
        assert!(plan[0].statement.contains(":`WORKS WITH`"));
        assert!(!plan[0].statement.contains("Ada"));
        assert_eq!(plan[0].params["p0"], Value::String("Ada's lab".into()));
        assert_eq!(plan[0].params["start"], Value::Integer(1));
        assert_eq!(plan[0].params["end"], Value::Integer(2));
        assert_eq!(graph.snapshot(), before);
        assert!(stage.is_empty());
    }

    #[test]
    fn edge_direction_disambiguates_captions_and_allows_self_links() {
        let graph = graph(&["1", "2"], &[]);
        let stage = Stage::new();
        assert!(endpoint(&graph, "Item").unwrap_err().contains("#1 or #2"));
        assert_eq!(endpoint(&graph, "#2").unwrap(), "2");
        assert!(endpoint(&graph, "#02").is_err());
        assert_eq!(
            direction(&stage, &graph, Some("2"), Some("1")).unwrap(),
            "From  Item · Item · #2\n→ To  Item · Item · #1"
        );
        for to in ["1", "2"] {
            let candidate =
                propose_fields(&stage, &graph, connect("2", Some(to)), &["R", "{}"]).unwrap();
            let edge = &candidate.compile()[0];
            assert_eq!(edge.params["start"], Value::Integer(2));
            assert_eq!(edge.params["end"], Value::Integer(to.parse().unwrap()));
        }
        assert!(stage.is_empty());
    }

    #[test]
    fn edge_direction_can_start_at_a_new_or_already_pending_node() {
        let mut stage = Stage::new();
        let pending = stage.create_node(vec!["Item".into()], Map::new());
        let graph = graph(&["1", "pending:1"], &[]);
        let proposed = direction(&stage, &graph, None, Some("pending:1")).unwrap();
        assert!(proposed.starts_with("From  New node · #pending:2"));
        assert!(proposed.ends_with("#pending:1"));
        let Candidate {
            stage: mut candidate,
            new_node,
        } = propose(
            &stage,
            &graph,
            &Gesture::Connect {
                from: None,
                to: Some(graph_id(pending)),
            },
            &["R", "{}", "Item", "{}"].map(String::from),
        )
        .unwrap();
        let plan = candidate.compile();
        assert_eq!(new_node, plan[1].creates);
        assert_eq!(plan[2].bindings["start"].get(), 2);
        assert_eq!(Some(plan[2].bindings["start"]), plan[1].creates);
        assert_eq!(Some(plan[2].bindings["end"]), plan[0].creates);
        assert!(candidate.undo());
        assert_eq!(candidate.compile(), stage.compile());
        assert_eq!(stage.temporary_id().get(), 2);
        stage.push(Change::DeleteNode {
            id: pending,
            detach: false,
        });
        assert!(direction(&stage, &graph, Some("1"), Some("pending:1")).is_err());
    }

    #[test]
    fn canvas_feedback_identifies_the_failed_object_and_position() {
        let stage = Stage::new();
        let graph = graph(&["1"], &[]);
        let bad = r#"{"id":90,"name":"Reviewer","active":true,"age":30,}"#;
        for (gesture, values, expected) in [
            (Gesture::CreateNode, vec!["Person", bad], 1),
            (connect("1", None), vec!["KNOWS", bad, "Person", "{}"], 1),
            (connect("1", None), vec!["KNOWS", "{}", "Person", bad], 3),
        ] {
            let failure = propose_fields(&stage, &graph, gesture, &values).unwrap_err();
            let FormError::Properties {
                field,
                message,
                range,
            } = failure
            else {
                panic!("expected a JSON diagnostic");
            };
            assert_eq!(field, expected);
            assert!(message.contains("line 1 column 51"));
            assert_eq!(&bad[range.unwrap()], ",");
            assert!(properties(field, &bad.replace(",}", "}")).is_ok());
        }
        assert!(stage.is_empty());
    }

    #[test]
    fn bad_fields_and_stale_references_never_change_the_stage_or_graph() {
        let graph = graph(&["1", "2", "pending:2"], &[]);
        let before = graph.snapshot();
        let mut stage = Stage::new();
        stage.push(Change::DeleteNode {
            id: ElementId::Stored(2),
            detach: false,
        });
        let revision = stage.revision();
        for (gesture, fields) in [
            (connect("1", Some("2")), vec!["R", "{}"]),
            (connect("pending:2", Some("1")), vec!["R", "{}"]),
            (connect("1", Some("3")), vec!["R", "{}"]),
            (connect("1", None), vec!["R", "{}"]),
            (connect("1", Some("1")), vec![" ", "{}"]),
            (Gesture::CreateNode, vec!["A, ,B", "{}"]),
            (Gesture::CreateNode, vec!["A,A", "{}"]),
            (Gesture::CreateNode, vec!["A", "[]"]),
            (Gesture::CreateNode, vec!["A", r#"{"x":1,"x":2}"#]),
            (Gesture::CreateNode, vec!["A", r#"{" x ":1,"x":2}"#]),
            (Gesture::CreateNode, vec!["A", r#"{"x":{"y":2}}"#]),
            (Gesture::CreateNode, vec!["A", r#"{"x":null}"#]),
            (Gesture::CreateNode, vec!["A", r#"{"x":[1,[2]]}"#]),
            (
                Gesture::CreateNode,
                vec!["A", r#"{"x":9223372036854775808}"#],
            ),
            (
                Gesture::CreateNode,
                vec!["A", r#"{"v":[1.0,2.0,3.0,4.0,5.0,6.0,7.0,8.0]}"#],
            ),
            (Gesture::Delete(Selection::default()), vec![]),
        ] {
            assert!(
                propose_fields(&stage, &graph, gesture, &fields).is_err(),
                "{fields:?}"
            );
        }
        assert_eq!(stage.revision(), revision);
        assert_eq!(stage.len(), 1);
        assert_eq!(graph.snapshot(), before);
    }

    #[test]
    fn integer_bounds_and_trimmed_keys_match_for_creation_and_edits() {
        for number in [
            "-9223372036854775809",
            "9223372036854775808",
            "18446744073709551616",
        ] {
            let raw = format!(r#"{{"key":[1,{number}]}}"#);
            assert!(
                properties(1, &raw)
                    .unwrap_err()
                    .to_string()
                    .contains("64-bit")
            );
            assert!(fields::Kind::Integer.parse(number, "").is_err());
        }

        let Properties(map) = properties(
            1,
            r#"{
            " low ": -9223372036854775808,
            "high": 9223372036854775807,
            "large": 1e30,
            "escaped": "x\",18446744073709551616,\\",
            "other": [1.0, 1.8446744073709552e19]
        }"#,
        )
        .unwrap();
        assert_eq!(map["low"], Value::Integer(i64::MIN));
        assert_eq!(map["high"], Value::Integer(i64::MAX));
        assert_eq!(map["large"], Value::Float(1e30));
        assert_eq!(
            map["escaped"],
            Value::String("x\",18446744073709551616,\\".into())
        );
    }

    #[test]
    fn property_target_pending_values_are_scoped_to_the_creation() {
        let mut stage = Stage::new();
        let id = stage.create_node(
            vec!["Item".into()],
            Map::from([("active".into(), Value::Boolean(false))]),
        );
        let graph = graph(&["1", "pending:1"], &[]);
        let node = bridge::Target::Node { id: graph_id(id) };
        let (target, _) = property_target(&stage, &graph, &node).unwrap();
        assert_eq!(
            pending_properties(&stage, target).unwrap()["active"],
            Value::Boolean(false)
        );
        assert!(pending_properties(&stage, Target::Node(ElementId::Stored(1))).is_none());
        assert!(stage.undo());
        assert!(property_target(&stage, &graph, &node).is_err());
    }

    #[test]
    fn property_target_uses_id_and_kind_even_with_matching_captions() {
        let graph = graph(&["1", "2"], &[("1", "1", "2")]);
        let mut stage = Stage::new();
        let node = |id: &str| bridge::Target::Node { id: id.into() };
        let edit = bridge::Target::Relationship { id: "1".into() };
        let (target, description) = property_target(&stage, &graph, &edit).unwrap();
        assert_eq!(target, Target::Relationship(ElementId::Stored(1)));
        assert_eq!(description, "R · relationship #1");
        assert_eq!(
            property_target(&stage, &graph, &node("2")).unwrap(),
            (
                Target::Node(ElementId::Stored(2)),
                "Item · Item · #2".into()
            )
        );
        assert!(property_target(&stage, &graph, &node("3")).is_err());
        stage.push(Change::SetProperty {
            target,
            key: "weight".into(),
            value: Value::Integer(42),
        });
        let node = Gesture::Delete(Selection::of_nodes(["1"]));
        assert!(
            propose(&stage, &graph, &node, &[])
                .unwrap_err()
                .to_string()
                .contains("incident relationships first")
        );
        stage.push(Change::DeleteRelationship {
            id: ElementId::Stored(1),
        });
        assert!(property_target(&stage, &graph, &edit).is_err());
        let result = propose(&stage, &graph, &node, &[]).unwrap().stage;
        assert!(matches!(
            result.changes().last(),
            Some(Change::DeleteNode {
                id: ElementId::Stored(1),
                detach: false
            })
        ));
    }

    #[test]
    fn new_endpoint_and_edge_are_grouped_and_deleted_in_dependency_order() {
        let stage = propose_fields(
            &Stage::new(),
            &GraphModel::new(),
            Gesture::CreateNode,
            &["Item, Featured", r#"{"name":"First"}"#],
        )
        .unwrap();
        let first = graph(&["pending:1"], &[]);
        let mut pair = propose_fields(
            &stage,
            &first,
            connect("pending:1", None),
            &["NEXT", "{}", "Item", r#"{"tags":["a","b"]}"#],
        )
        .unwrap();
        assert_eq!(pair.len(), 3);
        assert!(pair.group(1).is_some());
        assert_eq!(pair.group(1), pair.group(2));
        let plan = pair.compile();
        assert_eq!(plan[2].bindings["start"], plan[0].creates.unwrap());
        assert_eq!(plan[2].bindings["end"], plan[1].creates.unwrap());
        assert!(pair.undo());
        assert_eq!(pair.len(), 1);
        assert!(pair.redo());
        let hidden = Gesture::Delete(Selection::of_nodes(["pending:1"]));
        assert!(propose(&pair, &first, &hidden, &[]).is_err());
        let shown = graph(
            &["pending:1", "pending:2"],
            &[("pending:3", "pending:1", "pending:2")],
        );
        let delete = Gesture::Delete(Selection {
            nodes: vec!["pending:2".into(), "pending:2".into()],
            relationships: vec!["pending:3".into()],
        });
        let mut candidate = propose(&pair, &shown, &delete, &[]).unwrap().stage;
        assert_eq!(candidate.len(), 5);
        assert_eq!(candidate.group(3), candidate.group(4));
        assert_ne!(candidate.group(3), candidate.group(2));
        assert!(candidate.checkpoint_by_default());
        assert!(matches!(
            candidate.changes().nth(3),
            Some(Change::DeleteRelationship { .. })
        ));
        assert!(matches!(
            candidate.changes().nth(4),
            Some(Change::DeleteNode { detach: false, .. })
        ));
        assert!(candidate.undo());
        assert_eq!(candidate.len(), 3);
        assert!(candidate.redo());

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("canvas.rl");
        drop(Session::create_writer(&RelateEngine, &path, true).unwrap());
        let session = Session::open_snapshot(&RelateEngine, &Location::path(path))
            .unwrap()
            .enter_edit()
            .unwrap();
        let check = candidate
            .validate(&session, RunOptions::default())
            .wait()
            .unwrap();
        assert!(!check.blocked(), "{:?}", check.problems());
        candidate
            .commit(&session, true, RunOptions::default(), None, None)
            .wait()
            .unwrap();
        let remaining = session
            .run(
                "MATCH (n) RETURN n.name LIMIT 2",
                Params::new(),
                RunOptions::default(),
            )
            .wait()
            .unwrap();
        assert_eq!(remaining.rows, [[Value::String("First".into())]]);
    }
}
