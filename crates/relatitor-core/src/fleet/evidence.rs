//! Read evidence for a Fleet hit within its own snapshot. The unfiltered
//! neighbourhood is context even when a link happens to share a source label.
//! Mapped paths use separate bounded reads so unrelated edges cannot hide a
//! source or be mistaken for one.

pub(super) mod mapping;
pub use mapping::{Field, Mapping, Report, Step, Suggestion, inspect};

use crate::explore::Runner;
use crate::inspect::{EXPAND_ALL, NEIGHBOUR_PAGE, NODE_BY_ID};
use crate::result::{Node, Relationship, Value, table::cell_text};
use crate::session::{Location, Params, Pending, RunOptions, Session, SessionError, SessionKind};

pub const MAX_STEPS: usize = 4;
pub const MAX_PATHS: usize = 16;

const NEXT: &str = "MATCH (n)-[r]-(m) WHERE id(n) = $id \
     AND type(r) = $type AND (startNode(r) = n) = $outgoing AND $label IN labels(m) \
     WITH DISTINCT r, m RETURN r, m ORDER BY id(r) LIMIT $limit";

/// The original typed values are retained, including custom text fields.
/// The comparison columns reflect only metadata present on this node.
#[derive(Clone, Debug)]
pub struct Record {
    pub node: Node,
    pub field: Option<Field>,
    pub project: Option<String>,
    pub release: Option<String>,
    pub date: Option<String>,
    pub status: Option<String>,
    pub reference: Option<String>,
}

impl Record {
    pub(super) fn new(node: Node, field: Option<Field>) -> Self {
        let get = |key: &str| {
            node.properties
                .get(key)
                .map(cell_text)
                .filter(|s| !s.trim().is_empty())
        };
        Self {
            project: get("project"),
            release: get("release"),
            date: get("date"),
            status: get("status"),
            reference: get("reference")
                .or_else(|| get("citation"))
                .or_else(|| get("id")),
            field,
            node,
        }
    }

    /// Prefer the wording of this particular mapped occurrence. Search
    /// may also supply the fields the user selected for a matching hit.
    pub fn wording_property<'a>(&'a self, fields: &'a [Field]) -> Option<&'a str> {
        self.field
            .iter()
            .chain(fields)
            .filter(|field| self.node.labels.contains(&field.label))
            .map(|field| field.property.as_str())
            .chain(["text", "body", "content", "summary", "result"])
            .chain(crate::search::NAME_LIKE)
            .find(|key| self.text(key).is_some())
    }

    /// A citation may refer to another record. Identify this record by
    /// its own stored id, keeping the snapshot number for keyless records
    /// and for two records with the same stored id.
    pub fn title(&self) -> String {
        let label = self.node.labels.join(" · ");
        let id = self.node.properties.get("id").map(cell_text);
        let key = id.as_deref().filter(|s| !s.trim().is_empty());
        let local = self.node.id;
        match (key, &self.reference) {
            (Some(id), _) => format!("{label} #{local} · {id}"),
            (None, Some(reference)) => format!("{label} #{local} · No ID · Reference {reference}"),
            (None, None) => format!("{label} #{local} · No ID"),
        }
    }

    pub fn text(&self, property: &str) -> Option<&str> {
        match self.node.properties.get(property)? {
            Value::String(value) if !value.trim().is_empty() => Some(value),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Link {
    pub relationship: Relationship,
    /// True when the preceding node is the start of this relationship.
    pub forward: bool,
    pub record: Record,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Source,
    /// The mapped terminal node exists but this record lacks its wording.
    MissingText,
    /// No link to the next mapped role from this particular record.
    MissingLink,
    UnknownRoles,
    /// The last hop would revisit a node already on this path.
    Cycle,
}

#[derive(Clone, Debug)]
pub struct EvidencePath {
    pub steps: Vec<Link>,
    pub outcome: Outcome,
}

#[derive(Clone, Debug)]
pub struct Trace {
    pub location: Location,
    pub hit: Record,
    pub paths: Vec<EvidencePath>,
    /// More mapped paths existed than could be followed.
    pub truncated: bool,
    pub neighbours: Vec<Link>,
    pub neighbours_truncated: bool,
    pub mapping_issue: Option<String>,
}

fn require_snapshot(kind: SessionKind) -> Result<(), SessionError> {
    if kind != SessionKind::Snapshot {
        return Err(SessionError::Unsupported {
            message: "Fleet evidence requires a local read-only snapshot.".into(),
        });
    }
    Ok(())
}

/// Use a hit id from this snapshot. Pass None to browse without reading the
/// ontology. A saved mapping is checked again against this store before use.
/// Failures and cancellation are errors, never evidence of a missing link.
pub fn trace(session: &Session, id: i64, mapping: Option<Mapping>) -> Pending<Trace> {
    let kind = session.kind();
    let preview = session.ontology_preview();
    let location = session.store().location.clone();
    session.submit(move |engine, cancel| {
        require_snapshot(kind)?;
        let options = RunOptions::background();
        let mapping_issue = match mapping.as_ref() {
            Some(m) => mapping::read_mapping(engine, cancel, preview)?
                .validate(m)
                .err(),
            None => None,
        };
        let mut runner = Runner::new(engine, &options, cancel);
        let rows = runner.run(
            NODE_BY_ID,
            Params::from([("id".into(), Value::Integer(id))]),
        )?;
        let Some(Value::Node(node)) = rows.rows.first().and_then(|r| r.first()) else {
            return Err(SessionError::Unsupported {
                message: "This record is unavailable in the snapshot.".into(),
            });
        };
        trace_node(&mut runner, location, node.clone(), mapping, mapping_issue)
    })
}

/// Trace a node obtained by search using a mapping already checked on the same snapshot.
pub(super) fn trace_candidate(
    session: &Session,
    node: Node,
    validated_mapping: Option<Mapping>,
    mapping_issue: Option<String>,
) -> Pending<Trace> {
    let kind = session.kind();
    let location = session.store().location.clone();
    session.submit(move |engine, cancel| {
        require_snapshot(kind)?;
        let options = RunOptions::background();
        let mut runner = Runner::new(engine, &options, cancel);
        trace_node(
            &mut runner,
            location,
            node,
            validated_mapping,
            mapping_issue,
        )
    })
}

fn trace_node(
    runner: &mut Runner<'_>,
    location: Location,
    node: Node,
    mapping: Option<Mapping>,
    mapping_issue: Option<String>,
) -> Result<Trace, SessionError> {
    let mapping_issue =
        mapping_issue.or_else(|| mapping.is_none().then(|| "No mapping selected.".into()));
    let id = node.id;
    let (neighbours, neighbours_truncated) = neighbours(runner, id, None, NEIGHBOUR_PAGE)?;
    let mut trace = Trace {
        neighbours,
        neighbours_truncated,
        mapping_issue,
        ..Trace::record_only(location, node)
    };
    if let Some(mapping) = mapping.filter(|_| trace.mapping_issue.is_none()) {
        if !trace.hit.node.labels.contains(&mapping.claim.label)
            || trace.hit.text(&mapping.claim.property).is_none()
        {
            trace.mapping_issue = Some("The hit lacks the mapped claim label or text.".into());
        } else {
            trace.hit.field = Some(mapping.claim);
            if mapping.steps.is_empty() {
                trace.mapping_issue = Some("No source role selected.".into());
            } else {
                trace.follow(runner, id, &mapping.steps, &mut Vec::new())?;
            }
        }
    }
    if trace.mapping_issue.is_some() {
        trace.paths.push(EvidencePath {
            steps: Vec::new(),
            outcome: Outcome::UnknownRoles,
        });
    }
    Ok(trace)
}

impl Trace {
    pub(super) fn record_only(location: Location, node: Node) -> Self {
        Self {
            location,
            hit: Record::new(node, None),
            paths: Vec::new(),
            truncated: false,
            neighbours: Vec::new(),
            neighbours_truncated: false,
            mapping_issue: None,
        }
    }

    // Depth is bounded by the validated mapping. Each branch yields at least
    // one path, so the path cap also bounds the number of expansions. Only
    // revisit checks are path-local: two references to D-17 both survive.
    fn follow(
        &mut self,
        runner: &mut Runner<'_>,
        id: i64,
        steps: &[Step],
        path: &mut Vec<Link>,
    ) -> Result<(), SessionError> {
        let (links, more) = neighbours(runner, id, Some(&steps[0]), MAX_PATHS - self.paths.len())?;
        self.truncated |= more;
        if links.is_empty() {
            self.paths.push(EvidencePath {
                steps: path.clone(),
                outcome: Outcome::MissingLink,
            });
        }
        for link in links {
            if self.paths.len() >= MAX_PATHS {
                self.truncated = true;
                break;
            }
            let next = link.record.node.id;
            let cycle =
                next == self.hit.node.id || path.iter().any(|prior| prior.record.node.id == next);
            let has_text = link.record.text(&steps[0].source.property).is_some();
            path.push(link);
            if cycle || steps.len() == 1 {
                let outcome = if cycle {
                    Outcome::Cycle
                } else if has_text {
                    Outcome::Source
                } else {
                    Outcome::MissingText
                };
                self.paths.push(EvidencePath {
                    steps: path.clone(),
                    outcome,
                });
            } else {
                self.follow(runner, next, &steps[1..], path)?;
            }
            path.pop();
        }
        Ok(())
    }
}

fn neighbours(
    runner: &mut Runner<'_>,
    id: i64,
    step: Option<&Step>,
    limit: usize,
) -> Result<(Vec<Link>, bool), SessionError> {
    let mut params = Params::from([
        ("id".into(), Value::Integer(id)),
        ("limit".into(), Value::Integer((limit + 1) as i64)),
    ]);
    let statement = if let Some(step) = step {
        params.insert("type".into(), Value::String(step.rel_type.clone()));
        params.insert("outgoing".into(), Value::Boolean(step.forward));
        params.insert("label".into(), Value::String(step.source.label.clone()));
        NEXT
    } else {
        EXPAND_ALL
    };
    let rows = runner.run(statement, params)?.rows;
    let mut links = Vec::new();
    for row in rows.iter().take(limit) {
        let [Value::Relationship(rel), Value::Node(next)] = row.as_slice() else {
            return Err(SessionError::Engine {
                message: "Unexpected evidence neighbour row.".into(),
            });
        };
        links.push(Link {
            relationship: rel.clone(),
            forward: rel.start == id,
            record: Record::new(next.clone(), step.map(|s| s.source.clone())),
        });
    }
    Ok((links, rows.len() > limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::Map;

    #[test]
    fn record_roles_distinguish_the_task_id_from_its_source_and_wording() {
        let title = "Keep the API available ".repeat(100);
        let mut node = Node {
            id: 7,
            labels: vec!["Task".into()],
            properties: Map::from([
                ("title".into(), Value::String(title.clone())),
                ("id".into(), Value::String("T-42".into())),
                ("reference".into(), Value::String("D-17".into())),
                ("status".into(), Value::String("Open".into())),
                ("detail".into(), Value::String("Mapped words".into())),
            ]),
        };
        let mapped = Record::new(node.clone(), Some(Field::new("Task", "detail")));
        assert_eq!(mapped.title(), "Task #7 · T-42");
        assert_eq!(mapped.reference.as_deref(), Some("D-17"));
        assert_eq!(mapped.status.as_deref(), Some("Open"));
        assert_eq!(mapped.wording_property(&[]), Some("detail"));

        node.properties
            .insert("id".into(), Value::String(" ".into()));
        let direct = Record::new(node, None);
        assert_eq!(direct.title(), "Task #7 · No ID · Reference D-17");
        assert_eq!(direct.reference.as_deref(), Some("D-17"));
        assert_eq!(direct.wording_property(&[]), Some("title"));
        assert_eq!(direct.text("title"), Some(title.as_str()));
    }
}
