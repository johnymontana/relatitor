use super::super::{ElementId, Target};
use super::{
    Problem,
    data::{Entity, Overlay},
};
use crate::catalog::{ConstraintEntry, ConstraintKind, EntityKind, SchemaProperties};
use crate::cypher::quote_name;
use crate::ontology::{GraphModel, RelationshipTarget};
use crate::result::{ResultSet, Value};
use crate::session::{Params, SessionError};
use std::collections::BTreeMap;

fn accepts(expected: &str, value: &Value) -> bool {
    let raw = expected.trim().trim_end_matches(" NOT NULL");
    if let Some(inner) = raw.strip_prefix("LIST<").and_then(|v| v.strip_suffix('>')) {
        return matches!(value,Value::List(items) if items.iter().all(|item| accepts(inner,item)));
    }
    if raw.contains('|') {
        return raw.split('|').any(|part| accepts(part, value));
    }
    match raw {
        "ANY" | "PROPERTY VALUE" => true,
        "LOCAL TIME" => matches!(value, Value::LocalTime(_)),
        "LOCAL DATETIME" => matches!(value, Value::LocalDateTime(_)),
        "ZONED DATETIME" => matches!(value, Value::DateTime(_)),
        "ZONED TIME" => matches!(value, Value::Time(_)),
        "INTEGER8" => matches!(value,Value::Integer(x) if i8::try_from(*x).is_ok()),
        "INTEGER16" => matches!(value,Value::Integer(x) if i16::try_from(*x).is_ok()),
        "INTEGER32" => matches!(value,Value::Integer(x) if i32::try_from(*x).is_ok()),
        "FLOAT32" => matches!(value,Value::Float(x) if (*x as f32).is_finite()),
        name if name.starts_with("VECTOR<") => {
            matches!(value,Value::Vector(v) if v.type_name()==name || name==format!("VECTOR<{}>",v.coordinate_type.name()))
        }
        _ => value.type_name() == raw,
    }
}

fn owns(target: Target, e: &Entity, rule: &ConstraintEntry) -> bool {
    !e.deleted
        && matches!(
            (target, rule.entity),
            (Target::Node(_), EntityKind::Node)
                | (Target::Relationship(_), EntityKind::Relationship)
        )
        && e.owners.contains(&rule.label_or_type)
}

fn values<'a>(entity: &'a Entity, rule: &ConstraintEntry) -> Option<Vec<&'a Value>> {
    rule.properties
        .iter()
        .map(|key| entity.properties.get(key).filter(|v| **v != Value::Null))
        .collect()
}

pub(super) fn constraints(
    graph: &Overlay,
    schema: &SchemaProperties,
    rules: &[ConstraintEntry],
    read: &mut impl FnMut(&str, &Params) -> Result<ResultSet, SessionError>,
    problems: &mut Vec<Problem>,
) -> Result<(), SessionError> {
    for rule in rules {
        let mut pending = BTreeMap::new();
        for (&target, e) in graph {
            if !owns(target, e, rule) {
                continue;
            }
            let Some(index) = rule.properties.iter().filter_map(|key| e.index(key)).max() else {
                continue;
            };
            let Some(parts) = values(e, rule) else {
                if matches!(
                    rule.kind,
                    ConstraintKind::Existence | ConstraintKind::NodeKey
                ) {
                    problems.push(Problem::new(
                        index,
                        true,
                        &rule.name,
                        format!(
                            "{} requires {}.",
                            rule.label_or_type,
                            rule.properties.join(", ")
                        ),
                        "Supply the missing value or revert the change.",
                    ));
                }
                continue;
            };
            if rule.kind == ConstraintKind::PropertyType {
                let definitions = match rule.entity {
                    EntityKind::Node => &schema.nodes,
                    EntityKind::Relationship => &schema.relationships,
                };
                for (key, value) in rule.properties.iter().zip(parts) {
                    if let Some(types) = definitions
                        .get(&rule.label_or_type)
                        .and_then(|fields| fields.iter().find(|field| &field.name == key))
                        .map(|field| &field.types)
                        && !types.is_empty()
                        && !types.iter().any(|kind| accepts(kind, value))
                    {
                        problems.push(Problem::new(
                            index,
                            true,
                            &rule.name,
                            format!("{key} is {}.", value.type_name()),
                            format!("Use {}.", types.join(" or ")),
                        ));
                    }
                }
                continue;
            }
            if !matches!(rule.kind, ConstraintKind::Unique | ConstraintKind::NodeKey)
                || parts.is_empty()
            {
                continue;
            }
            // Use typed values for composite keys. The database lookup below
            // also catches an unchanged key already held by another element.
            let signature = serde_json::to_vec(&parts).map_err(|_| SessionError::Engine {
                message: "Could not compare staged values.".into(),
            })?;
            let duplicate = if let Some(first) = pending.insert(signature, index) {
                Some(format!("Change {} also uses this value.", first + 1))
            } else if conflicts(graph, rule, target, &parts, read)? {
                Some("This value is already in use.".to_string())
            } else {
                None
            };
            if let Some(message) = duplicate {
                problems.push(Problem::new(
                    index,
                    true,
                    &rule.name,
                    message,
                    format!("Choose a unique value for {}.", rule.properties.join(", ")),
                ));
            }
        }
    }
    Ok(())
}

fn conflicts(
    graph: &Overlay,
    rule: &ConstraintEntry,
    target: Target,
    parts: &[&Value],
    read: &mut impl FnMut(&str, &Params) -> Result<ResultSet, SessionError>,
) -> Result<bool, SessionError> {
    let name = quote_name(&rule.label_or_type);
    let pattern = match rule.entity {
        EntityKind::Node => format!("(e:{name})"),
        EntityKind::Relationship => format!("()-[e:{name}]->()"),
    };
    let mut params = Params::new();
    let mut predicates = Vec::new();
    for (ix, (key, value)) in rule.properties.iter().zip(parts).enumerate() {
        predicates.push(format!("e.{} = $v{ix}", quote_name(key)));
        params.insert(format!("v{ix}"), (*value).clone());
    }
    let query = format!(
        "MATCH {pattern} WHERE {} RETURN id(e) AS id LIMIT 1",
        predicates.join(" AND ")
    );
    let rows = read(&query, &params)?;
    let Some(Value::Integer(id)) = rows.rows.first().and_then(|r| r.first()) else {
        return Ok(false);
    };
    let holder = match rule.entity {
        EntityKind::Node => Target::Node(ElementId::Stored(*id)),
        EntityKind::Relationship => Target::Relationship(ElementId::Stored(*id)),
    };
    // A previous staged change may have released this value.
    Ok(holder != target
        && graph.get(&holder).is_none_or(|entity| {
            owns(holder, entity, rule) && values(entity, rule).as_deref() == Some(parts)
        }))
}

fn endpoint(graph: &Overlay, model: &GraphModel, id: ElementId, end: &RelationshipTarget) -> bool {
    let Some(node) = graph.get(&Target::Node(id)).filter(|n| !n.deleted) else {
        return false;
    };
    if !end.node.is_empty() {
        let Some(spec) = model.nodes.get(&end.node) else {
            return false;
        };
        let label = spec.labels.identifier.as_ref().unwrap_or(&end.node);
        if !node.owners.contains(label) {
            return false;
        }
    }
    end.label.is_empty() || node.owners.contains(&end.label)
}

pub(super) fn ontology(graph: &Overlay, model: &GraphModel, problems: &mut Vec<Problem>) {
    for e in graph.values().filter(|e| !e.deleted) {
        let mut at = e.labels.or_else(|| e.changed.values().copied().max());
        if let Some((start, end)) = e.ends {
            let ends = [start, end].map(|id| graph.get(&Target::Node(id)));
            if ends.iter().flatten().any(|node| node.deleted) {
                continue;
            }
            at = at.or_else(|| {
                ends.into_iter()
                    .flatten()
                    .filter_map(|node| node.labels)
                    .max()
            });
        }
        let Some(at) = at else { continue };
        let mut properties = Vec::new();
        if let Some((start, end)) = e.ends {
            let kind = &e.owners[0];
            let mut known = false;
            for rel in model.relationships.values().filter(|r| r.r#type == *kind) {
                known = true;
                if endpoint(graph, model, start, &rel.from) && endpoint(graph, model, end, &rel.to)
                {
                    properties.push(&rel.properties);
                }
            }
            if properties.is_empty() {
                let message = if known {
                    format!("The ontology does not allow {kind} between these node types.")
                } else {
                    format!("Unknown relationship type {kind}.")
                };
                problems.push(Problem::new(
                    at,
                    false,
                    "Ontology",
                    message,
                    "Check the type, direction and endpoint labels.",
                ));
                continue;
            }
        } else {
            for label in &e.owners {
                let mut found = false;
                for (id, node) in &model.nodes {
                    if node.labels.identifier.as_ref().unwrap_or(id) == label
                        || node.labels.implied.contains(label)
                        || node.labels.optional.contains(label)
                    {
                        found = true;
                        properties.push(&node.properties);
                    }
                }
                if !found && let Some(&index) = e.added.get(label) {
                    problems.push(Problem::new(
                        index,
                        false,
                        "Ontology",
                        format!("Unknown label {label}."),
                        "Choose a declared label or update the ontology.",
                    ));
                }
            }
        }
        if properties.is_empty() {
            continue;
        }
        for (key, value) in &e.properties {
            let Some(index) = e.index(key) else { continue };
            if *value == Value::Null {
                continue;
            }
            let mut types = Vec::new();
            let mut matched = false;
            for prop in properties.iter().filter_map(|props| props.get(key)) {
                let kind = serde_json::to_value(prop.r#type).unwrap_or_default();
                let kind = kind.as_str().unwrap_or("ANY");
                if accepts(kind, value)
                    && prop.dimension.is_none_or(
                        |d| matches!(value, Value::Vector(v) if v.dimensions() as i64==d),
                    )
                {
                    matched = true;
                    break;
                }
                types.push(kind.to_owned());
            }
            if !matched {
                let (message, fix) = if types.is_empty() {
                    (
                        format!("Unknown property {key}."),
                        "Choose a declared property or update the ontology.".to_owned(),
                    )
                } else {
                    (
                        format!("{key} is {}.", value.type_name()),
                        format!("Use {} as declared in the ontology.", types.join(" or ")),
                    )
                };
                problems.push(Problem::new(index, false, "Ontology", message, fix));
            }
        }
    }
}
