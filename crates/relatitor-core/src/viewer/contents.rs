//! Browser Contents (#766). Keep a bounded typed observation per source.
//! Compute pairs on demand and return evidence only for the active pair.
use super::matching::{self, Group, Member, Mode, Rule, Side, Status};
use super::source::{Element, Kind, Source, decode_rows};
use crate::result::{Node, ResultSet, Value};
use crate::session::Params;
use crate::vectors;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const ROWS: usize = 200;
const MAX_BYTES: usize = 1 << 20;
const COORDINATES: usize = 65_536;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Comparison {
    Exact,
    Names,
    Edges,
    Values,
    Vectors,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mapping {
    source: Source,
    title: String,
    mode: Comparison,
    label: String,
    key: String,
    other: String,
    other_key: String,
    field: String,
    model: String,
}

#[derive(Serialize)]
pub struct Plan {
    statement: &'static str,
    parameters: String,
    limit: usize,
}

impl Mapping {
    /// Parameterize labels too. Both orientations are needed to distinguish
    /// a missing edge from a reverse edge. Return originals for inspection.
    pub fn plan(&self) -> Result<Plan, String> {
        let mut params = Params::from([
            ("label".into(), Value::String(self.label.clone())),
            ("limit".into(), Value::Integer(ROWS as i64 + 1)),
        ]);
        if self.label.trim().is_empty()
            || self.mode != Comparison::Values && self.key.trim().is_empty()
            || matches!(self.mode, Comparison::Vectors | Comparison::Values)
                && self.field.trim().is_empty()
        {
            return Err("Review the required fields.".into());
        }
        let statement = if self.mode == Comparison::Edges {
            if self.other.trim().is_empty()
                || self.other_key.trim().is_empty()
                || self.label == self.other && self.key != self.other_key
            {
                return Err("Choose one endpoint key per label.".into());
            }
            params.insert("other".into(), Value::String(self.other.clone()));
            "MATCH (a)-[r]->(b) WHERE ($label IN labels(a) AND $other IN labels(b)) \
             OR ($label IN labels(b) AND $other IN labels(a)) \
             RETURN a, r, b ORDER BY id(r) LIMIT $limit"
        } else {
            "MATCH (n) WHERE $label IN labels(n) RETURN n ORDER BY id(n) LIMIT $limit"
        };
        Ok(Plan {
            statement,
            parameters: serde_json::to_string(&params).map_err(|e| e.to_string())?,
            limit: ROWS,
        })
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    rows: usize,
    truncated: bool,
    non_null: usize,
    valid: usize,
    dimensions: BTreeMap<usize, usize>,
    coordinates: usize,
    zeros: usize,
    models: BTreeMap<String, usize>,
}

pub struct Observation {
    mapping: Mapping,
    version: String,
    result: ResultSet,
    pub profile: Profile,
}

impl Observation {
    pub fn read(mapping: Mapping, version: String, wire: &str) -> Result<Self, String> {
        mapping.plan()?;
        if wire.len() > MAX_BYTES {
            return Err("Contents response exceeds 1 MiB. Choose a narrower label.".into());
        }
        let mut result = decode_rows(wire)?;
        result.rows.truncate(ROWS);
        result.kept_rows = result.rows.len() as u64;
        result.truncated = result.kept_rows < result.total_rows;
        let mut profile = Profile {
            rows: result.rows.len(),
            truncated: result.truncated,
            ..Default::default()
        };
        for row in &result.rows {
            if mapping.mode == Comparison::Edges {
                if !matches!(
                    row.as_slice(),
                    [Value::Node(_), Value::Relationship(_), Value::Node(_)]
                ) {
                    return Err("Expected both endpoints of each edge.".into());
                }
                continue;
            }
            let [Value::Node(node)] = row.as_slice() else {
                return Err("Expected node rows.".into());
            };
            let field = node.properties.get(&mapping.field).unwrap_or(&Value::Null);
            profile.non_null += usize::from(!matches!(field, Value::Null));
            if mapping.mode == Comparison::Vectors {
                if let Some(model) = model(node, &mapping) {
                    *profile.models.entry(model.into()).or_default() += 1;
                }
                if let Some(v) = vectors::comparable(field) {
                    profile.coordinates += v.len();
                    if profile.coordinates > COORDINATES {
                        return Err(
                            "More than 65,536 vector coordinates. Choose a narrower label.".into(),
                        );
                    }
                    *profile.dimensions.entry(v.len()).or_default() += 1;
                    profile.zeros += v.iter().filter(|&&x| x == 0.).count();
                    profile.valid += usize::from(v.iter().any(|&x| x != 0.));
                }
            }
        }
        Ok(Self {
            mapping,
            version,
            result,
            profile,
        })
    }

    pub fn inspect(&self, element: Element) -> Result<ResultSet, String> {
        if element.source != self.mapping.source {
            return Err("This record belongs to another source.".into());
        }
        let mut result = self.result.clone();
        result.rows.retain(|row| {
            row.iter().any(|v| match v {
                Value::Node(n) => element.kind == Kind::Node && element.id == n.id,
                Value::Relationship(r) => element.kind == Kind::Relationship && element.id == r.id,
                _ => false,
            })
        });
        if result.rows.is_empty() {
            return Err("Record unavailable.".into());
        }
        result.kept_rows = result.rows.len() as u64;
        result.total_rows = result.kept_rows;
        result.truncated = false;
        Ok(result)
    }

    fn side(&self) -> Side {
        let m = &self.mapping;
        let mut rules = vec![Rule {
            label: m.label.clone(),
            property: m.key.clone(),
            mode: if matches!(m.mode, Comparison::Names | Comparison::Vectors) {
                Mode::Normalized
            } else {
                Mode::Exact
            },
        }];
        if m.mode == Comparison::Edges && m.other != m.label {
            rules.push(Rule {
                label: m.other.clone(),
                property: m.other_key.clone(),
                mode: Mode::Exact,
            });
        }
        Side {
            source: m.source,
            label: m.title.clone(),
            version: self.version.clone(),
            complete: !self.result.truncated,
            error: None,
            rules,
            rows: self.result.rows.clone(),
        }
    }
}

fn model<'a>(node: &'a Node, mapping: &Mapping) -> Option<&'a str> {
    if !mapping.model.is_empty()
        && let Some(Value::String(name)) = node.properties.get(&mapping.model)
        && !name.trim().is_empty()
    {
        Some(name)
    } else {
        None
    }
}

fn similarity(g: &Group, a: &Mapping, b: &Mapping) -> Result<(f64, &'static str), &'static str> {
    let ([left], [right]) = (&g.baseline[..], &g.candidate[..]) else {
        return Err("Requires one record per name on each side.");
    };
    let (Value::Node(l), Value::Node(r)) = (&left.value, &right.value) else {
        return Err("Expected nodes.");
    };
    let note = match (model(l, a), model(r, b)) {
        (Some(x), Some(y)) if x != y => return Err("Different models."),
        (Some(_), Some(_)) => "Same model.",
        _ => "Model compatibility unknown.",
    };
    let vector = |node: &Node, m: &Mapping| {
        node.properties
            .get(&m.field)
            .and_then(vectors::comparable)
            .ok_or("Missing or invalid vector.")
    };
    let score = vectors::similarity(&vector(l, a)?, &vector(r, b)?)?;
    Ok((score, note))
}

fn values(a: &Observation, b: &Observation) -> Result<Vec<Group>, String> {
    let mut values = BTreeMap::new();
    for (candidate, input) in [(false, a), (true, b)] {
        for row in &input.result.rows {
            let Value::Node(n) = &row[0] else {
                return Err("Expected a node.".into());
            };
            let field = n
                .properties
                .get(&input.mapping.field)
                .unwrap_or(&Value::Null);
            let key = serde_json::to_string(field).map_err(|e| e.to_string())?;
            let group = values.entry(key).or_insert_with(|| Group {
                key: Some(field.clone()),
                rule: None,
                status: Status::Unknown,
                reason: "Typed value frequency. Missing counts as NULL.".into(),
                baseline: vec![],
                candidate: vec![],
                changes: vec![],
            });
            let side = if candidate {
                &mut group.candidate
            } else {
                &mut group.baseline
            };
            side.push(Member {
                element: input.mapping.source.node(n.id),
                value: row[0].clone(),
            });
        }
    }
    for g in values.values_mut() {
        g.status = match (g.baseline.len(), g.candidate.len()) {
            (0, _) | (_, 0) if a.result.truncated || b.result.truncated => Status::Unknown,
            (0, _) => Status::Added,
            (_, 0) => Status::Removed,
            (l, r) if l == r => Status::Unchanged,
            _ => Status::Changed,
        };
    }
    Ok(values.into_values().collect())
}

#[derive(Serialize)]
struct Item {
    #[serde(flatten)]
    group: Group,
    similarity: Option<f64>,
}

#[derive(Default, Serialize)]
pub struct Pair {
    shared: usize,
    union: usize,
    excluded: usize,
    percent: Option<f64>,
    note: String,
    items: Vec<Item>,
}

pub fn pair(a: &Observation, b: &Observation, detail: bool) -> Result<Pair, String> {
    let mode = a.mapping.mode;
    if mode != b.mapping.mode {
        return Err("Review the mode for both sources.".into());
    }
    let groups = if mode == Comparison::Values {
        values(a, b)?
    } else {
        let report = matching::compare(&matching::Input {
            baseline: a.side(),
            candidate: b.side(),
        })?;
        if mode == Comparison::Edges {
            report.relationships
        } else {
            report.nodes
        }
    };
    let mut out = Pair::default();
    let mut sum = 0.;
    let mut shared_non_null = false;
    for mut group in groups {
        let mut score = None;
        if mode == Comparison::Vectors {
            match similarity(&group, &a.mapping, &b.mapping) {
                Ok((value, note)) => {
                    score = Some(value);
                    sum += value;
                    out.shared += 1;
                    group.reason.push(' ');
                    group.reason.push_str(note);
                }
                Err(reason) => {
                    out.excluded += 1;
                    group.reason.push_str(&format!(" Excluded · {reason}"));
                }
            }
        } else if matches!(group.status, Status::Unknown | Status::Ambiguous) {
            out.excluded += 1;
        } else {
            out.union += 1;
            if !group.baseline.is_empty() && !group.candidate.is_empty() {
                out.shared += 1;
                shared_non_null |= !matches!(group.key, Some(Value::Null));
            }
        }
        if detail {
            out.items.push(Item {
                group,
                similarity: score,
            });
        }
    }
    out.note = if a.result.truncated || b.result.truncated {
        "Truncated · observed rows only"
    } else if a.profile.rows == 0 && b.profile.rows == 0 {
        "Both empty"
    } else if a.profile.rows == 0 {
        "First empty"
    } else if b.profile.rows == 0 {
        "Second empty"
    } else if mode == Comparison::Vectors {
        if out.shared == 0 {
            "No eligible vector pairs"
        } else {
            out.percent = Some(100. * sum / out.shared as f64);
            "Mean similarity"
        }
    } else if out.union == 0 {
        "No comparable groups"
    } else if mode == Comparison::Values && out.shared > 0 && !shared_non_null {
        "Only NULL shared"
    } else {
        out.percent = Some(100. * out.shared as f64 / out.union as f64);
        "Overlap"
    }
    .into();
    Ok(out)
}

#[cfg(test)]
mod tests;
