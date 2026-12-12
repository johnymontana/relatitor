//! The plan of a statement, from `EXPLAIN` or `PROFILE`: the Plan tab draws
//! it as an operator tree, one [`PlanRow`] per operator.

use serde::{Deserialize, Serialize};

use super::display::group_thousands;

/// A statement's plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// The planned statement, without its `EXPLAIN` or `PROFILE` keyword.
    pub statement: String,
    /// The operator that produces the results.
    pub root: Operator,
}

/// One operator of a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Operator {
    /// The operator's id, numbered parent before children from 0 at the root.
    /// A notification names its operator by this id.
    pub id: usize,
    /// The operator's name, for example `NodeByLabelScan` or `Expand`.
    pub name: String,
    /// The one-line details the engine prints beside the operator.
    pub details: String,
    /// The variables the operator introduces.
    pub identifiers: Vec<String>,
    /// The planner's estimate of the rows the operator produces, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_rows: Option<u64>,
    /// The rows the operator produced. Only `PROFILE` runs the statement, so
    /// only a profiled plan has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_rows: Option<u64>,
    /// Store reads the operator made, when profiled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_hits: Option<u64>,
    /// The operator's own elapsed time in nanoseconds, when profiled (the
    /// engine's "Time (ms)" column).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_ns: Option<u64>,
    /// The operators that feed this one.
    pub children: Vec<Operator>,
}

impl Plan {
    /// Whether the plan carries measured rows, which only `PROFILE` gives.
    pub fn is_profiled(&self) -> bool {
        self.operators().any(|op| op.actual_rows.is_some())
    }

    /// Every operator, parent before children.
    pub fn operators(&self) -> impl Iterator<Item = &Operator> {
        let mut stack = vec![&self.root];
        std::iter::from_fn(move || {
            let op = stack.pop()?;
            stack.extend(op.children.iter().rev());
            Some(op)
        })
    }

    /// The operator with this id.
    pub fn operator(&self, id: usize) -> Option<&Operator> {
        self.operators().find(|op| op.id == id)
    }

    /// The operator tree as rows to draw, parent before children, each with
    /// its depth below the root (the root is at depth 0).
    pub fn rows(&self) -> Vec<PlanRow> {
        let mut rows = Vec::new();
        let mut stack = vec![(&self.root, 0)];
        while let Some((op, depth)) = stack.pop() {
            rows.push(PlanRow {
                operator_id: op.id,
                depth,
                name: op.name.clone(),
                details: op.details.clone(),
                identifiers: op.identifiers.clone(),
                estimated_rows: op.estimated_rows,
                actual_rows: op.actual_rows,
                db_hits: op.db_hits,
                time_ns: op.time_ns,
            });
            stack.extend(op.children.iter().rev().map(|child| (child, depth + 1)));
        }
        rows
    }
}

/// One operator as the Plan view draws it: a row of the operator tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    /// The operator's id in the plan; a notification names it.
    pub operator_id: usize,
    /// How far below the root the operator is; the root is 0.
    pub depth: usize,
    pub name: String,
    pub details: String,
    pub identifiers: Vec<String>,
    pub estimated_rows: Option<u64>,
    /// Only a profiled plan has it.
    pub actual_rows: Option<u64>,
    /// Only a profiled plan has it.
    pub db_hits: Option<u64>,
    /// The operator's own time in nanoseconds; only a profiled plan has it.
    pub time_ns: Option<u64>,
}

impl PlanRow {
    /// The planner's estimate, `est. 1,200`, or `None` when it has none.
    pub fn estimate_text(&self) -> Option<String> {
        self.estimated_rows.map(|n| format!("est. {}", count(n)))
    }

    /// What a profile measured, `rows 980 · db hits 2,410 · 0.053 ms`, or
    /// `None` for a plan that was not profiled.
    pub fn measured_text(&self) -> Option<String> {
        let parts: Vec<String> = [
            self.actual_rows.map(|n| format!("rows {}", count(n))),
            self.db_hits.map(|n| format!("db hits {}", count(n))),
            self.time_ns.map(operator_time_text),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

fn count(n: u64) -> String {
    group_thousands(usize::try_from(n).unwrap_or(usize::MAX))
}

/// An operator's time in milliseconds, as the engine's plan table gives it:
/// `0.053 ms` below a second, `1.25 s` from one second.
pub fn operator_time_text(ns: u64) -> String {
    let ms = ns as f64 / 1_000_000.0;
    if ms < 1_000.0 {
        format!("{ms:.3} ms")
    } else {
        format!("{:.2} s", ms / 1_000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(id: usize, name: &str, children: Vec<Operator>) -> Operator {
        Operator {
            id,
            name: name.into(),
            details: String::new(),
            identifiers: vec![],
            estimated_rows: Some(10),
            actual_rows: None,
            db_hits: None,
            time_ns: None,
            children,
        }
    }

    fn sample() -> Plan {
        Plan {
            statement: "MATCH (n) RETURN n".into(),
            root: op(
                0,
                "ProduceResults",
                vec![
                    op(1, "Filter", vec![op(2, "AllNodesScan", vec![])]),
                    op(3, "Argument", vec![]),
                ],
            ),
        }
    }

    #[test]
    fn walks_operators_parent_first() {
        let plan = sample();
        let ids: Vec<usize> = plan.operators().map(|o| o.id).collect();
        assert_eq!(ids, [0, 1, 2, 3]);
        assert_eq!(
            plan.operator(2).map(|o| o.name.as_str()),
            Some("AllNodesScan")
        );
        assert!(!plan.is_profiled());
    }

    #[test]
    fn rows_follow_the_tree_with_depths() {
        let plan = sample();
        let rows = plan.rows();
        let shape: Vec<(usize, usize, &str)> = rows
            .iter()
            .map(|r| (r.operator_id, r.depth, r.name.as_str()))
            .collect();
        assert_eq!(
            shape,
            [
                (0, 0, "ProduceResults"),
                (1, 1, "Filter"),
                (2, 2, "AllNodesScan"),
                (3, 1, "Argument"),
            ]
        );
        assert_eq!(rows[0].estimate_text().as_deref(), Some("est. 10"));
        assert_eq!(rows[0].measured_text(), None, "not profiled");
    }

    #[test]
    fn a_profiled_row_says_what_was_measured() {
        let mut root = op(0, "NodeByLabelScan", vec![]);
        root.estimated_rows = Some(1_200);
        root.actual_rows = Some(980);
        root.db_hits = Some(2_410);
        root.time_ns = Some(53_000);
        let plan = Plan {
            statement: "MATCH (p:Person) RETURN p".into(),
            root,
        };
        assert!(plan.is_profiled());
        let row = &plan.rows()[0];
        assert_eq!(row.estimate_text().as_deref(), Some("est. 1,200"));
        assert_eq!(
            row.measured_text().as_deref(),
            Some("rows 980 · db hits 2,410 · 0.053 ms")
        );
        assert_eq!(operator_time_text(1_250_000_000), "1.25 s");
        assert_eq!(operator_time_text(0), "0.000 ms");
    }
}
