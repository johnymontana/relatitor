//! A failed column keeps its slot. A missing value only means absence under
//! exact coverage. Return the field so the UI can cite its own observation.
use super::{Catalog, Coverage, Definition, Fact, Field, SUMMARY};
use crate::matrix::{self, Difference};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(PartialEq, Eq)]
enum Value<'a> {
    Count(u64),
    Property(Vec<&'a str>, Option<bool>),
    Definition(&'a Definition),
}

impl Value<'_> {
    fn display(&self) -> String {
        match self {
            Self::Count(n) => n.to_string(),
            Self::Property(types, required) => {
                let mut value = types.join(" | ");
                if value.is_empty() {
                    value.push_str("Unknown type");
                }
                value.push_str(match required {
                    Some(true) => " · required",
                    Some(false) => " · optional",
                    None => "",
                });
                value
            }
            Self::Definition(d) => format!(
                "{} · {:?} · {} ({})",
                d.kind,
                d.entity,
                d.owners.join(", "),
                d.properties.join(", ")
            ),
        }
    }
}

#[derive(Serialize)]
pub struct Cell {
    value: String,
    difference: Option<String>,
}
#[derive(Serialize)]
pub struct Row {
    field: Field,
    title: String,
    cells: Vec<Cell>,
}
#[derive(Serialize)]
pub struct Matrix {
    statements: BTreeMap<Field, &'static str>,
    reference: Option<usize>,
    readable: Vec<bool>,
    rows: Vec<Row>,
}

fn title(field: Field, owner: &str, key: &str) -> String {
    match field {
        Field::Nodes => "Nodes".into(),
        Field::Relationships => "Relationships".into(),
        Field::Labels => format!("Label · {owner}"),
        Field::Types => format!("Type · {owner}"),
        Field::NodeProperties => format!("Node · {owner} · {key}"),
        Field::RelationshipProperties => format!("Relationship · {owner} · {key}"),
        Field::Indexes => format!("Index · {owner}"),
        Field::Constraints => format!("Constraint · {owner}"),
    }
}

pub fn align(columns: &[Option<Catalog>], requested: Option<usize>) -> Result<Matrix, String> {
    if !(2..=8).contains(&columns.len()) {
        return Err("Choose two to eight catalogs.".into());
    }
    let mut values = BTreeMap::new();
    let mut readable = Vec::new();
    for (i, column) in columns.iter().enumerate() {
        readable.push(column.as_ref().is_some_and(|c| {
            c.facts
                .values()
                .any(|f| f.value.is_some() && f.coverage != Coverage::Stale)
        }));
        for (field, _) in SUMMARY {
            let mut put = |owner, key, value| {
                matrix::put(&mut values, columns.len(), i, (field, owner, key), value)
            };
            let fact = column
                .as_ref()
                .and_then(|c| c.facts.get(&field))
                .and_then(|f| f.value.as_ref());
            match fact {
                Some(Fact::Count(n)) => put("", "", Value::Count(*n)),
                Some(Fact::Groups(groups)) => {
                    for g in groups {
                        put(g.name.as_str(), "", Value::Count(g.count));
                    }
                }
                Some(Fact::Properties(properties)) => {
                    for p in properties {
                        let mut types: Vec<_> = p.types.iter().map(String::as_str).collect();
                        types.sort_unstable();
                        types.dedup();
                        put(&p.owner, &p.key, Value::Property(types, p.mandatory));
                    }
                }
                Some(Fact::Definitions(definitions)) => {
                    for d in definitions {
                        put(&d.name, "", Value::Definition(d));
                    }
                }
                None => {}
            }
        }
    }
    let reference = requested
        .filter(|&i| readable.get(i) == Some(&true))
        .or_else(|| readable.iter().position(|&r| r));
    // Include a coverage row even if every source returned an empty set
    // or lacks support for this metadata procedure.
    for (field, _) in SUMMARY {
        if !values.keys().any(|k| k.0 == field) {
            values.insert((field, "", ""), (0..columns.len()).map(|_| None).collect());
        }
    }
    if values.len() > 2000 {
        return Err("Over 2,000 schema rows. Compare fewer sources or smaller snapshots.".into());
    }
    let mut rows = Vec::new();
    for ((field, owner, key), row) in values {
        let coverage = |i: usize| columns[i].as_ref()?.facts.get(&field).map(|f| f.coverage);
        let mut cells = Vec::new();
        for (i, item) in row.iter().enumerate() {
            let value = match (item, coverage(i)) {
                (Some(value), _) => value.display(),
                (_, Some(Coverage::Unsupported)) => "Unsupported".into(),
                (_, Some(Coverage::Exact)) => "Absent".into(),
                (_, Some(Coverage::Sampled)) => "Not observed".into(),
                _ => "Unknown".into(),
            };
            let difference = reference.and_then(|base| {
                if [i, base]
                    .iter()
                    .any(|&j| coverage(j) != Some(Coverage::Exact))
                {
                    return None;
                }
                let a = row[base].as_ref();
                let b = item.as_ref();
                let change = matrix::compare(a, b, |_| true, |v| matches!(v, Value::Count(_)))?;
                Some(match (change, a, b) {
                    (Difference::Count, Some(Value::Count(x)), Some(Value::Count(y))) => {
                        format!("{:+}", i128::from(*y) - i128::from(*x))
                    }
                    _ => change.word().into(),
                })
            });
            cells.push(Cell { value, difference });
        }
        let title = if owner.is_empty() && row.iter().all(Option::is_none) {
            match field {
                Field::Labels => "Labels",
                Field::Types => "Types",
                Field::NodeProperties => "Node properties",
                Field::RelationshipProperties => "Relationship properties",
                Field::Indexes => "Indexes",
                Field::Constraints => "Constraints",
                Field::Nodes => "Nodes",
                Field::Relationships => "Relationships",
            }
            .to_owned()
        } else {
            title(field, owner, key)
        };
        rows.push(Row {
            field,
            title,
            cells,
        });
    }
    Ok(Matrix {
        reference,
        readable,
        rows,
        statements: SUMMARY.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(id: u32, n: u64, coverage: &str, groups: serde_json::Value) -> Option<Catalog> {
        Some(
            serde_json::from_value(json!({
                "source":{"id":id,"generation":1},
                "nodes":{"value":n,"coverage":"exact","observedAt":1200},
                "labels":{"value":groups,"coverage":coverage,"observedAt":1100},
                "constraints":{"value":null,"coverage":"unsupported","observedAt":1100}
            }))
            .unwrap(),
        )
    }

    #[test]
    fn failed_empty_partial_stale_and_unknown_are_distinct() {
        let columns = [
            None,
            sample(1, 3, "exact", json!([{"name":"Book","count":1}])),
            sample(2, 4, "sampled", json!([])),
            sample(3, 0, "exact", json!([])),
            sample(4, 1, "stale", json!([{"name":"Book","count":12}])),
        ];
        let matrix = align(&columns, Some(0)).unwrap();
        assert_eq!(matrix.reference, Some(1));
        let cells = |field| {
            &matrix
                .rows
                .iter()
                .find(|row| row.field == field)
                .unwrap()
                .cells
        };
        assert_eq!(cells(Field::Nodes)[2].difference.as_deref(), Some("+1"));
        assert_eq!(cells(Field::Constraints)[2].value, "Unsupported");
        let labels = cells(Field::Labels);
        assert_eq!(labels[0].value, "Unknown");
        assert_eq!(labels[2].value, "Not observed");
        assert_eq!(labels[3].value, "Absent");
        assert_eq!(labels[4].value, "12");
        for i in [0, 2, 4] {
            assert_eq!(labels[i].difference, None);
        }
        assert_eq!(labels[3].difference.as_deref(), Some("Missing"));
        let other = align(&columns, Some(2)).unwrap();
        assert_eq!(other.rows[0].cells[1].difference.as_deref(), Some("-1"));
        assert!(
            other
                .rows
                .iter()
                .filter(|r| r.field == Field::Labels)
                .all(|r| r.cells.iter().all(|c| c.difference.is_none()))
        );
    }
}
