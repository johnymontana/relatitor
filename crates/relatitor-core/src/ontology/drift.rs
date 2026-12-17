//! Compare one ontology with committed data (#83, ADR-0035). Two grouped
//! reads keep the property values on the engine side. The null key counts
//! elements even when they have no properties.
use std::collections::{BTreeMap, BTreeSet};

use super::{Document, GraphModel, Property, RelationshipTarget};
use crate::catalog::{EVIDENCE_ROWS, Evidence};
use crate::result::Value;
use crate::session::{Params, Pending, RunOptions, Session, SessionError};

const GROUP_LIMIT: i64 = 50_000;
const NODES: &str = "MATCH (e) UNWIND [null] + keys(e) AS k RETURN labels(e), k, valueType(e[k]), count(*) LIMIT $limit";
const EDGES: &str = "MATCH (a)-[e]->(b) UNWIND [null] + keys(e) AS k RETURN labels(a), type(e), labels(b), k, valueType(e[k]), count(*) LIMIT $limit";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A generated property observed on a different pair of endpoints.
    Inferred,
    Unused,
    Undeclared,
    Endpoint,
    Type,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub kind: Kind,
    pub message: String,
    /// Number of affected elements. Evidence shows at most EVIDENCE_ROWS
    /// examples, or the count itself when there are no examples.
    pub count: u64,
    pub evidence: Evidence,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    pub findings: Vec<Finding>,
}

/// With no draft, compare the stored document. A store with no ontology
/// needs only the initial metadata read. Each statement retains its timeout.
pub fn compare(
    session: &Session,
    draft: Option<Document>,
    options: RunOptions,
) -> Pending<Option<Report>> {
    compare_document(session, draft, options, false)
}

/// Only for an untouched schema draft, including one with assisted descriptions.
/// The catalog supplies properties by relationship type, not by endpoint pair.
pub fn compare_inferred(
    session: &Session,
    draft: Document,
    options: RunOptions,
) -> Pending<Option<Report>> {
    compare_document(session, Some(draft), options, true)
}

fn compare_document(
    session: &Session,
    draft: Option<Document>,
    options: RunOptions,
    inferred: bool,
) -> Pending<Option<Report>> {
    session.submit(move |engine, cancel| {
        let options = options.as_background();
        let doc = if let Some(draft) = draft {
            draft
        } else {
            let Some(source) = super::read(engine, &options, cancel)? else {
                return Ok(None);
            };
            Document::parse(source).map_err(|_| SessionError::Engine {
                message: "The stored ontology needs validation before comparing it with the data."
                    .into(),
            })?
        };
        let mut rows = BTreeMap::new();
        for query in [NODES, EDGES] {
            if cancel.is_cancelled() {
                return Err(SessionError::Cancelled);
            }
            let params=Params::from([("limit".to_owned(), Value::Integer(GROUP_LIMIT+1))]);
            let result=engine.run(query, &params, &options, cancel)?;
            if result.rows.len()>GROUP_LIMIT as usize {
                return Err(SessionError::Engine {message:format!("There are more than {GROUP_LIMIT} combinations of types and properties. The drift report would be incomplete.")});
            }
            for row in result.rows {
                if cancel.is_cancelled() {
                    return Err(SessionError::Cancelled);
                }
                collect(&mut rows, &row)?;
            }
        }
        Ok(Some(diff(doc.model(), rows, inferred)))
    })
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Shape {
    Node(Vec<String>),
    Edge(Vec<String>, String, Vec<String>),
}
#[derive(Default)]
struct Observed {
    total: u64,
    properties: BTreeMap<(String, String), u64>,
}

fn invalid() -> SessionError {
    SessionError::Engine {
        message: "Unexpected shape in the ontology drift counts.".into(),
    }
}

fn labels(xs: &[Value]) -> Result<Vec<String>, SessionError> {
    xs.iter()
        .map(|v| match v {
            Value::String(s) => Ok(s.clone()),
            _ => Err(invalid()),
        })
        .collect()
}

fn collect(rows: &mut BTreeMap<Shape, Observed>, row: &[Value]) -> Result<(), SessionError> {
    let (shape, rest) = match row {
        [
            Value::List(a),
            Value::String(rel),
            Value::List(b),
            rest @ ..,
        ] if rest.len() == 3 => (Shape::Edge(labels(a)?, rel.clone(), labels(b)?), rest),
        [Value::List(a), rest @ ..] => (Shape::Node(labels(a)?), rest),
        _ => return Err(invalid()),
    };
    let [key, Value::String(kind), Value::Integer(count)] = rest else {
        return Err(invalid());
    };
    let n = u64::try_from(*count).map_err(|_| invalid())?;
    let observed = rows.entry(shape).or_default();
    match key {
        Value::Null => observed.total += n,
        Value::String(k) => {
            *observed
                .properties
                .entry((k.clone(), kind.clone()))
                .or_default() += n
        }
        _ => return Err(invalid()),
    }
    Ok(())
}

fn names(labels: &[String]) -> Value {
    Value::List(labels.iter().cloned().map(Value::String).collect())
}
impl Shape {
    fn title(&self) -> String {
        match self {
            Shape::Node(labels) => format!(":{}", labels.join(":")),
            Shape::Edge(a, rel, b) => format!("(:{})-[:{rel}]->(:{})", a.join(":"), b.join(":")),
        }
    }

    /// Include both the key and observed type to reproduce the exact group.
    fn examples(&self, property: Option<(&str, &str)>) -> Evidence {
        let (mut statement,mut params)=match self {
            Shape::Node(labels)=>("MATCH (e) WHERE labels(e) = $labels".to_owned(),Params::from([("labels".into(),names(labels))])),
            Shape::Edge(a,rel,b)=>("MATCH (a)-[e]->(b) WHERE labels(a) = $start AND type(e) = $kind AND labels(b) = $end".to_owned(),Params::from([
                ("start".into(),names(a)),("kind".into(),Value::String(rel.clone())),("end".into(),names(b))
            ])),
        };
        if let Some((key, ty)) = property {
            statement.push_str(" AND valueType(e[$key]) = $observed");
            params.insert("key".into(), Value::String(key.into()));
            params.insert("observed".into(), Value::String(ty.into()));
        }
        statement.push_str(match self {
            Shape::Node(_) => " RETURN e LIMIT $limit",
            Shape::Edge(..) => " RETURN a, e, b LIMIT $limit",
        });
        params.insert("limit".into(), Value::Integer(EVIDENCE_ROWS));
        Evidence { statement, params }
    }
}

fn label<'a>(id: &'a str, node: &'a super::Node) -> &'a str {
    node.labels.identifier.as_deref().unwrap_or(id)
}

fn endpoint<'a>(model: &'a GraphModel, end: &'a RelationshipTarget) -> Vec<&'a str> {
    let mut labels = Vec::new();
    if let Some(node) = model.nodes.get(&end.node) {
        labels.push(label(&end.node, node));
    }
    if !end.label.is_empty() && !labels.contains(&end.label.as_str()) {
        labels.push(&end.label);
    }
    labels
}

pub(crate) fn expected(property: &Property) -> String {
    let name = serde_json::to_value(property.r#type).unwrap_or_default();
    let name = name.as_str().unwrap_or("ANY");
    if let Some(n) = property.dimension {
        format!("{name}({n})")
    } else {
        name.to_owned()
    }
}

fn compatible(declared: &str, observed: &str) -> bool {
    let observed = observed.replace(" NOT NULL", "");
    declared == "ANY"
        || observed == declared
        || (declared == "LIST<ANY>" && observed.starts_with("LIST<"))
        || (declared.starts_with("VECTOR<")
            && declared.ends_with('>')
            && observed.split('(').next() == Some(declared))
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Owner<'a> {
    Node(&'a str),
    Edge(&'a str, Vec<&'a str>, Vec<&'a str>),
}
impl<'a> Owner<'a> {
    fn edge(model: &'a GraphModel, rel: &'a super::Relationship) -> Self {
        Self::Edge(
            &rel.r#type,
            endpoint(model, &rel.from),
            endpoint(model, &rel.to),
        )
    }
    fn connects(&self, a: &[String], b: &[String]) -> bool {
        let Self::Edge(_, from, to) = self else {
            return false;
        };
        from.iter().all(|name| a.iter().any(|l| l == name))
            && to.iter().all(|name| b.iter().any(|l| l == name))
    }

    fn unused(&self, property: Option<&str>) -> Finding {
        let (name, head) = match self {
            Owner::Node(name) => (*name, "MATCH (e) WHERE $name IN labels(e)"),
            Owner::Edge(name, ..) => (*name, "MATCH (a)-[e]->(b) WHERE type(e) = $name"),
        };
        let mut params = Params::from([("name".into(), Value::String(name.into()))]);
        let mut statement = head.to_owned();
        let mut pair = String::new();
        if let Self::Edge(_, from, to) = self {
            // Restrict unused property evidence to the declared direction and
            // node types, just like the observation matched below.
            for (var, labels) in [("a", from), ("b", to)] {
                for (i, label) in labels.iter().enumerate() {
                    let key = format!("{var}{i}");
                    statement.push_str(&format!(" AND ${key} IN labels({var})"));
                    params.insert(key, Value::String((*label).to_owned()));
                }
            }
            pair = format!(" ({} → {})", from.join(":"), to.join(":"));
        }
        let message = if let Some(key) = property {
            statement.push_str(" AND e[$key] IS NOT NULL");
            params.insert("key".into(), Value::String(key.into()));
            format!("{name}.{key} is never set{pair}")
        } else if matches!(self, Owner::Node(_)) {
            format!("No nodes have label {name}")
        } else {
            format!("No relationships have type {name}{pair}")
        };
        statement.push_str(" RETURN count(e) AS matches LIMIT 1");
        Finding {
            kind: Kind::Unused,
            message,
            count: 0,
            evidence: Evidence { statement, params },
        }
    }
}

fn diff(model: &GraphModel, rows: BTreeMap<Shape, Observed>, inferred: bool) -> Report {
    // A missing owner is one finding, without a cascade for each field.
    let mut unused: BTreeMap<Owner, BTreeSet<&str>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut confirmed = BTreeSet::new();
    for (id, node) in &model.nodes {
        unused
            .entry(Owner::Node(label(id, node)))
            .or_default()
            .extend(node.properties.keys().map(String::as_str));
    }
    for rel in model.relationships.values() {
        unused
            .entry(Owner::edge(model, rel))
            .or_default()
            .extend(rel.properties.keys().map(String::as_str));
    }
    let mut findings = Vec::new();
    for (shape, observed) in rows {
        let mut fields: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        let mut known = false;
        match &shape {
            Shape::Node(labels) => {
                for name in labels {
                    let mut declared = false;
                    for (id, node) in &model.nodes {
                        let primary = label(id, node);
                        declared |= primary == name
                            || node.labels.implied.contains(name)
                            || node.labels.optional.contains(name);
                        if primary != name {
                            continue;
                        }
                        known = true;
                        seen.insert(Owner::Node(primary));
                        if let Some(keys) = unused.get_mut(&Owner::Node(primary)) {
                            for (key, _) in observed.properties.keys() {
                                keys.remove(key.as_str());
                            }
                        }
                        for (key, prop) in &node.properties {
                            fields.entry(key).or_default().insert(expected(prop));
                        }
                    }
                    if !declared {
                        findings.push(Finding {
                            kind: Kind::Undeclared,
                            message: format!("Undeclared label {name} on {}", shape.title()),
                            count: observed.total,
                            evidence: shape.examples(None),
                        });
                    }
                }
            }
            Shape::Edge(a, kind, b) => {
                let mut allowed = false;
                for rel in model.relationships.values().filter(|r| r.r#type == *kind) {
                    known = true;
                    let owner = Owner::edge(model, rel);
                    if !owner.connects(a, b) {
                        continue;
                    }
                    allowed = true;
                    if let Some(keys) = unused.get_mut(&owner) {
                        for (key, _) in observed.properties.keys() {
                            if let Some(key) = keys.take(key.as_str())
                                && inferred
                            {
                                confirmed.insert((rel.r#type.as_str(), key));
                            }
                        }
                    }
                    seen.insert(owner);
                    for (key, prop) in &rel.properties {
                        fields.entry(key).or_default().insert(expected(prop));
                    }
                }
                if !allowed {
                    let (kind, message) = if known {
                        (
                            Kind::Endpoint,
                            format!("Unexpected endpoints for {}", shape.title()),
                        )
                    } else {
                        (
                            Kind::Undeclared,
                            format!("Undeclared relationship {}", shape.title()),
                        )
                    };
                    findings.push(Finding {
                        kind,
                        message,
                        count: observed.total,
                        evidence: shape.examples(None),
                    });
                    continue;
                }
            }
        }
        if !known {
            continue;
        }
        for ((key, ty), count) in observed.properties {
            let title = shape.title();
            let actual = ty.replace(" NOT NULL", "");
            let (kind, message) = match fields.get(key.as_str()) {
                None => (
                    Kind::Undeclared,
                    format!("Undeclared property {title}.{key} ({actual})"),
                ),
                Some(kinds) if kinds.iter().any(|k| compatible(k, &ty)) => continue,
                Some(kinds) => (
                    Kind::Type,
                    format!(
                        "{title}.{key} is {actual}, expected {}",
                        kinds.iter().cloned().collect::<Vec<_>>().join(" or ")
                    ),
                ),
            };
            findings.push(Finding {
                kind,
                message,
                count,
                evidence: shape.examples(Some((&key, &ty))),
            });
        }
    }
    for (owner, keys) in unused {
        if !seen.contains(&owner) {
            findings.push(owner.unused(None));
        } else {
            for key in keys {
                let mut finding = owner.unused(Some(key));
                // This owner is still missing the property. A matching type
                // and key must therefore have been seen on another pair.
                if let Owner::Edge(name, from, to) = &owner
                    && confirmed.contains(&(*name, key))
                {
                    finding.kind = Kind::Inferred;
                    finding.message = format!(
                        "Review inferred {name}.{key}. The schema groups all {name} relationships. Other endpoints have this property, but {} → {} has no values. Remove {key} from this pair in YAML if it does not apply.",
                        from.join(":"),
                        to.join(":")
                    );
                }
                findings.push(finding);
            }
        }
    }
    findings.sort_by(|a, b| (a.kind, &a.message).cmp(&(b.kind, &b.message)));
    Report { findings }
}
