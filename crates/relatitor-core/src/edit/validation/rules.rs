use super::super::{ElementId, Target};
use super::{
    Problem,
    data::{Entity, Overlay},
};
use crate::catalog::{ConstraintEntry, ConstraintKind, EntityKind, SchemaProperties};
use crate::cypher::quote_name;
use crate::ontology::{
    Constraint, GraphModel, IndexMap, Neo4jType, Property, RelationshipTarget, required_keys,
};
use crate::result::{ResultSet, Value};
use crate::session::{Params, SessionError};
use std::collections::{BTreeMap, BTreeSet};

fn list_item(name: &str) -> Option<&str> {
    name.strip_prefix("LIST<")?.strip_suffix('>')
}

fn accepts_constraint(expected: &str, value: &Value) -> bool {
    let raw = expected.trim().trim_end_matches(" NOT NULL");
    if raw.contains('|') && list_item(raw).is_none() {
        return raw.split('|').any(|part| accepts_constraint(part, value));
    }
    raw == "PROPERTY VALUE" || accepts(raw, value, accepts_constraint)
}

// Ontology lists have one declared element type. Only the catalog accepts
// unions, nullability suffixes or nested constraint expressions.
fn accepts_ontology(kind: Neo4jType, value: &Value) -> bool {
    accepts(kind.as_str(), value, accepts_type)
}

fn accepts(name: &str, value: &Value, item_matches: fn(&str, &Value) -> bool) -> bool {
    if let Some(inner) = list_item(name) {
        return matches!(value, Value::List(items) if items.iter().all(|item| item_matches(inner, item)));
    }
    accepts_type(name, value)
}

fn accepts_type(name: &str, value: &Value) -> bool {
    match name {
        "ANY" => true,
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
        _ => value.type_name() == name,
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
                if rule.kind.requires_properties() {
                    let mut problem = Problem::new(
                        index,
                        true,
                        &rule.name,
                        format!(
                            "{} requires {}.",
                            rule.label_or_type,
                            rule.properties.join(", ")
                        ),
                        "Supply the missing value or revert the change.",
                    );
                    if let [key] = rule.properties.as_slice() {
                        problem = problem.with_missing(key);
                    }
                    problems.push(problem);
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
                        && !types.iter().any(|kind| accepts_constraint(kind, value))
                    {
                        problems.push(
                            Problem::new(
                                index,
                                true,
                                &rule.name,
                                format!("{key} is {}.", value.type_name()),
                                format!("Use {}.", types.join(" or ")),
                            )
                            .with_value(key, value),
                        );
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
                let mut problem = Problem::new(
                    index,
                    true,
                    &rule.name,
                    message,
                    format!("Choose a unique value for {}.", rule.properties.join(", ")),
                );
                if let [key] = rule.properties.as_slice() {
                    problem = problem.with_value(key, parts[0]);
                }
                problems.push(problem);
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

struct Definition<'a> {
    fields: &'a IndexMap<String, Property>,
    required: Option<Requirements<'a>>,
}

struct Requirements<'a> {
    owner: &'a str,
    constraints: &'a IndexMap<String, Constraint>,
    introduced: Option<usize>,
}

fn endpoint(
    node: Option<&Entity>,
    model: &GraphModel,
    end: &RelationshipTarget,
    introduced: &mut Option<usize>,
) -> bool {
    let Some(node) = node else {
        return false;
    };
    let mut matches_label = |label: &String| {
        // Only a label this definition needs can introduce its requirements.
        *introduced = (*introduced).max(node.added.get(label).copied());
        node.owners.contains(label)
    };
    if !end.node.is_empty() {
        let Some(spec) = model.nodes.get(&end.node) else {
            return false;
        };
        let label = spec.labels.identifier.as_ref().unwrap_or(&end.node);
        if !matches_label(label) {
            return false;
        }
    }
    end.label.is_empty() || matches_label(&end.label)
}

pub(super) fn ontology(graph: &Overlay, model: &GraphModel, problems: &mut Vec<Problem>) {
    for entity in graph.values().filter(|e| !e.deleted) {
        let definitions = applicable(graph, model, entity, problems);
        if !definitions.is_empty() {
            check_required(entity, &definitions, problems);
            check_values(entity, &definitions, problems);
        }
    }
}

fn applicable<'a>(
    graph: &Overlay,
    model: &'a GraphModel,
    e: &'a Entity,
    problems: &mut Vec<Problem>,
) -> Vec<Definition<'a>> {
    let mut definitions = Vec::new();
    let at = e.labels.or_else(|| e.changed.values().copied().max());
    if let Some((start, end)) = e.ends {
        let ends = [start, end].map(|id| graph.get(&Target::Node(id)));
        if ends.iter().flatten().any(|node| node.deleted) {
            return definitions;
        }
        let Some(at) = at.or_else(|| ends.iter().flatten().filter_map(|node| node.labels).max())
        else {
            return definitions;
        };
        let kind = &e.owners[0];
        let mut known = false;
        for rel in model.relationships.values().filter(|r| r.r#type == *kind) {
            known = true;
            let mut introduced = e.labels; // creation of the relationship
            if endpoint(ends[0], model, &rel.from, &mut introduced)
                && endpoint(ends[1], model, &rel.to, &mut introduced)
            {
                definitions.push(Definition {
                    fields: &rel.properties,
                    required: Some(Requirements {
                        owner: kind,
                        constraints: &rel.constraints,
                        introduced,
                    }),
                });
            }
        }
        if definitions.is_empty() {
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
        }
    } else if at.is_some() {
        for label in &e.owners {
            let mut found = false;
            for (id, node) in &model.nodes {
                let identifies = node.labels.identifier.as_ref().unwrap_or(id) == label;
                if identifies
                    || node.labels.implied.contains(label)
                    || node.labels.optional.contains(label)
                {
                    found = true;
                    definitions.push(Definition {
                        fields: &node.properties,
                        required: identifies.then(|| Requirements {
                            owner: label,
                            constraints: &node.constraints,
                            introduced: e.added.get(label).copied(),
                        }),
                    });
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
    definitions
}

// Only flag a key the stage removed or made mandatory. A different edit
// may expose an old omission, and several definitions can require one key.
fn check_required(e: &Entity, definitions: &[Definition<'_>], problems: &mut Vec<Problem>) {
    let mut reported = BTreeSet::new();
    for definition in definitions {
        let Some(required) = &definition.required else {
            continue;
        };
        for key in required_keys(definition.fields, required.constraints) {
            let Some(index) = required.introduced.max(e.changed.get(key).copied()) else {
                continue;
            };
            if e.properties.get(key).is_some_and(|v| *v != Value::Null) || !reported.insert(key) {
                continue;
            }
            problems.push(
                Problem::new(
                    index,
                    false,
                    "Ontology",
                    format!("{}.{key} is required.", required.owner),
                    "Supply a value or revert the change.",
                )
                .with_missing(key),
            );
        }
    }
}

fn check_values(e: &Entity, definitions: &[Definition<'_>], problems: &mut Vec<Problem>) {
    for (key, value) in &e.properties {
        let Some(index) = e.index(key) else { continue };
        if *value == Value::Null {
            continue;
        }
        let mut types = Vec::new();
        let mut matched = false;
        for prop in definitions.iter().filter_map(|definition| {
            let props = definition.fields;
            props
                .get(key)
                .filter(|prop| prop.name.is_none())
                .or_else(|| props.values().find(|prop| prop.name.as_ref() == Some(key)))
        }) {
            if accepts_ontology(prop.r#type, value)
                && prop
                    .dimension
                    .is_none_or(|d| matches!(value, Value::Vector(v) if v.dimensions() as i64==d))
            {
                matched = true;
                break;
            }
            types.push(prop.r#type.as_str());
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
            problems
                .push(Problem::new(index, false, "Ontology", message, fix).with_value(key, value));
        }
    }
}

#[test]
fn mixed_lists_match_only_declared_catalog_alternatives() {
    let mixed = Value::List(vec![Value::Integer(1), Value::String("two".into())]);
    assert!(!accepts_ontology(Neo4jType::ListInteger, &mixed));
    assert!(!accepts_constraint(
        "LIST<INTEGER NOT NULL> NOT NULL",
        &mixed
    ));
    assert!(accepts_constraint(
        "LIST<INTEGER | STRING> NOT NULL",
        &mixed
    ));
    assert!(accepts_constraint(
        "LIST<LIST<PROPERTY VALUE>>",
        &Value::List(vec![mixed])
    ));
}
