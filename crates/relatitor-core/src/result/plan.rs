//! The plan of a statement, from `EXPLAIN` or `PROFILE`: the Plan tab draws
//! it as an operator tree.

use serde::{Deserialize, Serialize};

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
            children,
        }
    }

    #[test]
    fn walks_operators_parent_first() {
        let plan = Plan {
            statement: "MATCH (n) RETURN n".into(),
            root: op(
                0,
                "ProduceResults",
                vec![
                    op(1, "Filter", vec![op(2, "AllNodesScan", vec![])]),
                    op(3, "Argument", vec![]),
                ],
            ),
        };
        let ids: Vec<usize> = plan.operators().map(|o| o.id).collect();
        assert_eq!(ids, [0, 1, 2, 3]);
        assert_eq!(
            plan.operator(2).map(|o| o.name.as_str()),
            Some("AllNodesScan")
        );
        assert!(!plan.is_profiled());
    }
}
