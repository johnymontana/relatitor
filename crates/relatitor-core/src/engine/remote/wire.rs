//! Typed Query API response, including the remote plan and advisories.

use super::{malformed, values::decode};
use crate::result::{
    Column, ColumnType, Notification, Operator, Plan, QueryKind, ResultSet, Timings, Value,
};
use crate::session::SessionError;
use serde_json::Value as Json;

fn operator(node: &Json) -> Option<Operator> {
    let args = node.get("arguments")?;
    let number = |key: &str| args[key]["_value"].as_str()?.parse::<u64>().ok();
    Some(Operator {
        id: usize::try_from(number("Id")?).ok()?,
        name: node["operatorType"]
            .as_str()?
            .trim_end_matches("@relate")
            .into(),
        details: args["Details"]["_value"]
            .as_str()
            .unwrap_or_default()
            .into(),
        identifiers: serde_json::from_value(node["identifiers"].clone()).ok()?,
        estimated_rows: number("EstimatedRows"),
        actual_rows: number("Rows"),
        db_hits: number("DbHits"),
        time_ns: number("TimeNs"),
        children: node["children"]
            .as_array()?
            .iter()
            .map(operator)
            .collect::<Option<_>>()?,
    })
}

fn notification(note: &Json) -> Option<Notification> {
    let description = note["description"].as_str()?;
    let (description, remedy) = description
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once(" (remedy: "))
        .map_or((description, None), |(d, r)| (d, Some(r.to_owned())));
    Some(Notification {
        code: note["code"].as_str()?.to_owned(),
        gql_status: String::new(),
        title: note["title"].as_str()?.to_owned(),
        description: description.into(),
        severity: serde_json::from_value(note["severity"].clone()).ok()?,
        category: serde_json::from_value(note["category"].clone()).ok()?,
        remedy,
        operator_id: None,
    })
}

fn kind(v: &Value) -> ColumnType {
    match v {
        Value::Null => ColumnType::Any,
        Value::LocalTime(_) | Value::Time(_) => ColumnType::Time,
        Value::LocalDateTime(_) | Value::DateTime(_) => ColumnType::DateTime,
        Value::Bytes(_) => ColumnType::Binary,
        _ => ColumnType::from_name(v.type_name()),
    }
}

pub(super) fn result(
    reply: Json,
    statement: &str,
    limit: Option<usize>,
) -> Result<ResultSet, SessionError> {
    let data = &reply["data"];
    let fields = data["fields"].as_array().ok_or_else(malformed)?;
    let items = data["values"].as_array().ok_or_else(malformed)?;
    let total = items.len();
    let kept = limit.unwrap_or(total).min(total);
    let mut rows = Vec::with_capacity(kept);
    for item in items.iter().take(kept) {
        let row = item
            .as_array()
            .filter(|r| r.len() == fields.len())
            .ok_or_else(malformed)?;
        rows.push(
            row.iter()
                .map(decode)
                .collect::<Option<Vec<Value>>>()
                .ok_or_else(malformed)?,
        );
    }
    // HTTP carries types per cell, not a schema for empty columns.
    let columns = fields
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mut types = rows
                .iter()
                .map(|row| &row[i])
                .filter(|v| !matches!(v, Value::Null))
                .map(kind);
            let first = types.next().unwrap_or(ColumnType::Any);
            let column_type = if types.all(|t| t == first) {
                first
            } else {
                ColumnType::Any
            };
            Ok(Column {
                name: name.as_str().ok_or_else(malformed)?.to_owned(),
                column_type,
            })
        })
        .collect::<Result<_, SessionError>>()?;
    let plan = reply
        .get("queryPlan")
        .or_else(|| reply.get("profiledQueryPlan"))
        .map(|node| {
            Ok(Plan {
                statement: statement.to_owned(),
                root: operator(node).ok_or_else(malformed)?,
            })
        })
        .transpose()?;
    let timings = &reply["timings"];
    let ms = |key: &str| timings[key].as_f64().unwrap_or_default();
    Ok(ResultSet {
        columns,
        rows,
        total_rows: total as u64,
        kept_rows: kept as u64,
        truncated: kept < total,
        query_kind: QueryKind::Read,
        timings: Timings {
            total_ms: ms("elapsed_ms"),
            parse_ms: ms("parse_ms"),
            plan_ms: ms("plan_ms"),
            execute_ms: ms("execute_ms"),
        },
        notifications: reply["notifications"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(notification)
            .collect(),
        plan,
    })
}
