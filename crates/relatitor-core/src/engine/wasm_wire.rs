//! Relate 1.6's named JSON rows. Parse the original text here so even a
//! whole-valued FLOAT and a 64-bit INTEGER remain different.
use std::collections::HashSet;

use crate::query::{ParamKind, parse_param};
use crate::result::{
    Column, ColumnType, Map, Node, Operator, Path, Plan, QueryKind, Relationship, ResultSet,
    Timings, Value,
};
use crate::session::Params;
use serde_json::{Value as Json, json};

const INVALID: &str = "Malformed or unsupported Relate envelope";

/// The published binding accepts plain JSON parameters. In particular
/// a map that looks like a point or a node would still be a map.
pub fn parameters(params: Params) -> Result<Json, String> {
    fn plain(v: Value) -> Result<Json, String> {
        Ok(match v {
            Value::Null => Json::Null,
            Value::Boolean(b) => b.into(),
            Value::Integer(i) => i.into(),
            Value::Float(f) if f.is_finite() => f.into(),
            Value::String(s) => s.into(),
            Value::List(a) => Json::Array(a.into_iter().map(plain).collect::<Result<_, _>>()?),
            Value::Map(m) => parameters(m)?,
            _ => {
                return Err(format!(
                    "Unsupported {} parameter in Relate Wasm. Use JSON values.",
                    v.type_name()
                ));
            }
        })
    }
    params
        .into_iter()
        .map(|(k, v)| Ok((k, plain(v)?)))
        .collect::<Result<_, _>>()
        .map(Json::Object)
}

fn map(v: &Json) -> Option<Map> {
    v.as_object()?
        .iter()
        .map(|(k, x)| Some((k.clone(), cell(x, "ANY")?)))
        .collect()
}

fn node(v: &Json) -> Option<Node> {
    (v["kind"] == "node").then_some(Node {
        id: v["id"].as_i64()?,
        labels: serde_json::from_value(v["labels"].clone()).ok()?,
        properties: map(&v["properties"])?,
    })
}

fn relationship(v: &Json) -> Option<Relationship> {
    (v["kind"] == "relationship").then_some(Relationship {
        id: v["id"].as_i64()?,
        start: v["start_node"].as_i64()?,
        end: v["end_node"].as_i64()?,
        rel_type: v["type"].as_str()?.into(),
        properties: map(&v["properties"])?,
    })
}

fn path(v: &Json) -> Option<Path> {
    let parts = v.as_array()?;
    if parts.len().is_multiple_of(2) {
        return None;
    }
    let nodes = parts
        .iter()
        .step_by(2)
        .map(node)
        .collect::<Option<Vec<_>>>()?;
    let relationships = parts
        .iter()
        .skip(1)
        .step_by(2)
        .map(relationship)
        .collect::<Option<Vec<_>>>()?;
    for (r, pair) in relationships.iter().zip(nodes.windows(2)) {
        let (a, b) = (pair[0].id, pair[1].id);
        if (r.start, r.end) != (a, b) && (r.start, r.end) != (b, a) {
            return None;
        }
    }
    Some(Path {
        nodes,
        relationships,
    })
}

// columnTypes describes the first row. Collections have no element
// schema. Only dispatch on a domain discriminator the wire provides.
fn cell(v: &Json, hint: &str) -> Option<Value> {
    let temporal = |kind| parse_param(kind, v.as_str()?).ok();
    if v.is_null() {
        return Some(Value::Null);
    }
    Some(match hint {
        "NODE" => Value::Node(node(v)?),
        "RELATIONSHIP" => Value::Relationship(relationship(v)?),
        "PATH" => Value::Path(path(v)?),
        "DATE" => temporal(ParamKind::Date)?,
        "TIME" => temporal(ParamKind::Time)?,
        "DATETIME" => temporal(ParamKind::Datetime)?,
        "DURATION" => temporal(ParamKind::Duration)?,
        "UUID" => Value::Uuid(v.as_str()?.parse().ok()?),
        "MAP" => Value::Map(map(v)?),
        "POINT" => Value::Point(serde_json::from_value(v.clone()).ok()?),
        "VECTOR" => Value::Vector(
            serde_json::from_value(json!({
                "coordinateType":v["type"], "dimensions":v["dim"], "coordinates":v["values"]
            }))
            .ok()?,
        ),
        _ => match v {
            Json::Null => Value::Null,
            Json::Number(n) if n.is_f64() => Value::Float(n.as_f64()?),
            Json::Number(n) => Value::Integer(n.as_i64()?),
            Json::Bool(b) => Value::Boolean(*b),
            Json::String(s) => Value::String(s.clone()),
            Json::Array(items) => Value::List(
                items
                    .iter()
                    .map(|v| cell(v, "ANY"))
                    .collect::<Option<_>>()?,
            ),
            Json::Object(o) if v["kind"] == "node" && o.contains_key("labels") => {
                Value::Node(node(v)?)
            }
            Json::Object(o) if v["kind"] == "relationship" && o.contains_key("start_node") => {
                Value::Relationship(relationship(v)?)
            }
            Json::Object(o)
                if o.len() == 3
                    && o.contains_key("dim")
                    && o.contains_key("values")
                    && o.contains_key("type") =>
            {
                cell(v, "VECTOR")?
            }
            Json::Object(o)
                if o.contains_key("srid") && o.contains_key("crs") && o.contains_key("x") =>
            {
                cell(v, "POINT")?
            }
            Json::Object(_) => Value::Map(map(v)?),
        },
    })
}

fn operator(v: &Json, next: &mut usize) -> Option<Operator> {
    let id = *next;
    *next += 1;
    let actual = &v["actual"];
    Some(Operator {
        id,
        name: v["operator"].as_str()?.into(),
        details: v["details"].as_str()?.into(),
        identifiers: serde_json::from_value(v["identifiers"].clone()).ok()?,
        estimated_rows: v["estimated_rows"].as_u64(),
        actual_rows: actual["rows"].as_u64(),
        db_hits: actual["db_hits"].as_u64(),
        time_ns: actual["time_ms"].as_f64().map(|t| (t * 1e6).round() as u64),
        children: v["children"]
            .as_array()?
            .iter()
            .map(|c| operator(c, next))
            .collect::<Option<_>>()?,
    })
}

/// Decode one successful read, preserving the binding's declared order.
pub fn result(text: &str, explain: bool) -> Result<ResultSet, String> {
    let v: Json = serde_json::from_str(text).map_err(|e| format!("{INVALID}: {e}"))?;
    match v.get("error") {
        Some(Json::Null) => (),
        Some(Json::String(e)) => return Err(e.clone()),
        _ => return Err(INVALID.into()),
    }
    let names = v["columns"].as_array().ok_or(INVALID)?;
    let types = v["columnTypes"]
        .as_array()
        .filter(|t| t.len() == names.len())
        .ok_or(INVALID)?;
    let mut seen = HashSet::new();
    let mut columns = Vec::new();
    for (name, kind) in names.iter().zip(types) {
        let name = name.as_str().ok_or(INVALID)?;
        if !seen.insert(name) {
            return Err(format!("Ambiguous column {name}. Use a unique alias."));
        }
        let column_type = ColumnType::from_name(kind.as_str().ok_or(INVALID)?);
        if matches!(column_type, ColumnType::Other(_) | ColumnType::Binary) {
            return Err(format!("Unsupported Relate Wasm type {kind}"));
        }
        columns.push(Column {
            name: name.into(),
            column_type,
        });
    }
    let mut rows = Vec::new();
    let items = v["rows"].as_array().ok_or(INVALID)?;
    let limit = crate::settings::Guardrails::default().row_limit as usize;
    for item in items.iter().take(limit) {
        let fields = item
            .as_object()
            .filter(|o| o.len() == columns.len())
            .ok_or(INVALID)?;
        let mut row = Vec::new();
        for column in &columns {
            let value = cell(
                fields.get(&column.name).ok_or(INVALID)?,
                column.column_type.as_str(),
            )
            .ok_or_else(|| format!("{INVALID} in column {}", column.name))?;
            row.push(value);
        }
        rows.push(row);
    }
    let plan = match &v["plan"] {
        Json::Null if !explain => None,
        p if p["schema"] == "relate.plan/v1" => Some(Plan {
            statement: p["statement"].as_str().ok_or(INVALID)?.into(),
            root: operator(&p["root"], &mut 0).ok_or(INVALID)?,
        }),
        _ => return Err("The engine did not supply a supported plan.".into()),
    };
    let mut notifications = Vec::new();
    for note in v["notifications"].as_array().into_iter().flatten() {
        let mut note = note.clone();
        let fields = note.as_object_mut().ok_or(INVALID)?;
        if let Some(status) = fields.remove("gql_status") {
            fields.insert("gqlStatus".into(), status);
        }
        if let Some(id) = fields.remove("operator_id") {
            fields.insert("operatorId".into(), id);
        }
        notifications.push(serde_json::from_value(note).map_err(|_| INVALID)?);
    }
    let count = rows.len() as u64;
    let ms = |key: &str| v[key].as_f64().ok_or(INVALID);
    Ok(ResultSet {
        columns,
        rows,
        truncated: count < items.len() as u64,
        kept_rows: count,
        total_rows: items.len() as u64,
        query_kind: match v["queryType"].as_str() {
            Some("w") => QueryKind::Write,
            Some("rw") => QueryKind::ReadWrite,
            Some("s") => QueryKind::Schema,
            Some("r") | None => QueryKind::Read,
            _ => return Err(INVALID.into()),
        },
        timings: Timings {
            total_ms: ms("elapsed_ms")?,
            parse_ms: ms("parse_ms")?,
            plan_ms: ms("plan_ms")?,
            execute_ms: ms("execute_ms")?,
        },
        plan,
        notifications,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_ids_survive_without_a_javascript_number() {
        let mut input = json!({
            "columns":["z","a"],"columnTypes":["NODE","INTEGER"],
            "error":null,"rows":[{"a":null,"z":{"kind":"node","labels":[],"properties":{"n":1.0},"id":9007199254740993_i64}}],
            "elapsed_ms":1,"parse_ms":0,"plan_ms":0,"execute_ms":1
        });
        let set = result(&input.to_string(), false).unwrap();
        let Value::Node(node) = &set.rows[0][0] else {
            panic!("not a node")
        };
        assert_eq!(node.id, 9007199254740993);
        assert_eq!(node.properties["n"], Value::Float(1.0));
        assert_eq!(set.rows[0][1], Value::Null);
        input["rows"][0]["z"]["id"] = json!(1.5);
        assert!(result(&input.to_string(), false).is_err());
        input["columnTypes"][0] = json!("GEOMETRY");
        assert!(
            result(&input.to_string(), false)
                .unwrap_err()
                .contains("Unsupported")
        );
    }

    #[test]
    fn a_plan_must_be_real_and_a_transfer_reports_coverage() {
        let input=json!({"error":null,"columns":["n"],"columnTypes":["INTEGER"],
            "rows":vec![json!({"n":7});1001],"elapsed_ms":1,"parse_ms":0,"plan_ms":0,"execute_ms":1}).to_string();
        assert!(result(&input, true).is_err());
        let set = result(&input, false).unwrap();
        assert_eq!((set.kept_rows, set.total_rows), (1000, 1001));
        assert!(set.truncated);
    }
}
