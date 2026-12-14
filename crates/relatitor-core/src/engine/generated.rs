//! Inspect Ask drafts and turn a planner-accepted write into the same typed changes as
//! inspector edits. Never execute model text on a writer connection.
//! A derived MATCH must parse with the original, unchanged read clauses
//! followed only by our own projection, and must plan as a read.

use relate_parser::{
    Clause, Direction, Expr, ExprKind, LabelExpr, PatternElement, PreambleMode, PropertyAccess,
    parse,
};
use std::collections::HashSet;

use crate::{
    ask::Draft,
    cypher::{TokenKind, quote_name, tokenize},
    edit::{Change, ElementId, Stage, Target, fields::editable},
    engine::EngineSession,
    result::{Map, QueryKind, Value},
    session::{CancelToken, Namespace, Params, RunOptions, SessionError},
};

/// Identify direct title filters for Ask's intent check. Keep the spelling
/// of the supplied value. Only descend through positive conjunctions, never
/// through a projection, optional match, negation, disjunction or subquery.
pub(crate) fn title_filters(draft: &Draft) -> Vec<(String, String)> {
    let Ok(ast) = parse(&draft.statement) else {
        return Vec::new();
    };
    if ast.next.is_some()
        || ast.union.is_some()
        || !ast.definitions.is_empty()
        || ast.preamble != PreambleMode::Execute
        || ast.brace_wrapped
        || !matches!(ast.clauses.last(), Some(Clause::Return(_)))
    {
        return Vec::new();
    }
    let mut filters = Vec::new();
    for clause in &ast.clauses {
        let matched = match clause {
            Clause::Match(m) if !m.optional => m,
            Clause::With(_) | Clause::Return(_) => continue,
            _ => return Vec::new(),
        };
        let nodes: Vec<_> = matched
            .pattern
            .iter()
            .flat_map(|p| &p.elements)
            .filter_map(|e| match e {
                PatternElement::Node(n) => Some(n),
                _ => None,
            })
            .collect();
        let unique = |var| {
            let mut bindings = nodes.iter().filter(|n| n.variable.as_ref() == Some(var));
            let node = bindings.next()?;
            bindings.next().is_none().then_some(*node)
        };
        let mut pending: Vec<_> = matched.where_expr.iter().collect();
        for node in &nodes {
            let Some(LabelExpr::Label(label)) = &node.label_expr else {
                continue;
            };
            if node.variable.as_ref().is_some_and(|v| unique(v).is_none()) {
                continue;
            }
            for (name, expr) in &node.properties {
                if name == "title"
                    && let ExprKind::Parameter(key) = title_operand(expr)
                    && let Some(Value::String(value)) = draft.params.get(key)
                {
                    filters.push((label.to_string(), value.clone()));
                }
            }
            pending.extend(node.where_expr.iter());
        }
        while let Some(expr) = pending.pop() {
            let (left, right) = match &expr.unparen().kind {
                ExprKind::Binary(b) if b.op == "AND" => {
                    pending.extend([&b.right, &b.left]);
                    continue;
                }
                ExprKind::StringMatch(m)
                    if matches!(m.op, "CONTAINS" | "STARTS WITH" | "ENDS WITH") =>
                {
                    (title_operand(&m.left), title_operand(&m.right))
                }
                ExprKind::Comparison(c) if c.op == "=" => {
                    let pair = (title_operand(&c.left), title_operand(&c.right));
                    if matches!(pair.0, ExprKind::Parameter(_)) {
                        (pair.1, pair.0)
                    } else {
                        pair
                    }
                }
                _ => continue,
            };
            let (ExprKind::Property(field), ExprKind::Parameter(key)) = (left, right) else {
                continue;
            };
            if field.property != "title" || field.key_expr.is_some() {
                continue;
            }
            let ExprKind::Variable(var) = &field.expr.unparen().kind else {
                continue;
            };
            if let Some(node) = unique(var)
                && let Some(LabelExpr::Label(label)) = &node.label_expr
                && let Some(Value::String(value)) = draft.params.get(key)
            {
                filters.push((label.to_string(), value.clone()));
            }
        }
    }
    filters
}

fn title_operand(expr: &Expr) -> &ExprKind {
    let kind = &expr.unparen().kind;
    if let ExprKind::FunctionCall(call) = kind
        && !call.distinct
        && let [arg] = call.args.as_slice()
        && call.name.with_str(|name| {
            ["lower", "upper", "toLower", "toUpper"]
                .iter()
                .any(|f| f.eq_ignore_ascii_case(name))
        })
    {
        return &arg.unparen().kind;
    }
    kind
}

fn unsupported() -> SessionError {
    SessionError::Unsupported { message: "Ask can stage one CREATE, SET, REMOVE or DELETE with static names and parameter values. This statement cannot be translated safely. Nothing was staged.".into() }
}

fn variable(expr: &Expr) -> Result<String, SessionError> {
    let ExprKind::Variable(name) = &expr.kind else {
        return Err(unsupported());
    };
    Ok(name.to_string())
}

fn parameter(expr: &Expr, params: &Params) -> Result<Value, SessionError> {
    let ExprKind::Parameter(name) = &expr.kind else {
        return Err(unsupported());
    };
    params
        .get(name)
        .filter(|v| editable(v) && !matches!(v, Value::Null | Value::Map(_)))
        .cloned()
        .ok_or_else(unsupported)
}

fn properties<'a>(
    fields: impl Iterator<Item = (String, &'a Expr)>,
    params: &Params,
) -> Result<Map, SessionError> {
    let mut props = Map::new();
    for (key, expr) in fields {
        if props.insert(key, parameter(expr, params)?).is_some() {
            return Err(unsupported());
        }
    }
    Ok(props)
}

enum Op {
    Node(Vec<String>, Map),
    Relationship {
        from: String,
        to: String,
        kind: String,
        props: Map,
    },
    Property {
        var: String,
        key: String,
        value: Option<Value>,
    },
    Label {
        var: String,
        label: String,
        add: bool,
    },
    Delete {
        var: String,
        detach: bool,
    },
}

fn field(property: &PropertyAccess, value: Option<Value>) -> Result<Op, SessionError> {
    if property.key_expr.is_some() {
        return Err(unsupported());
    }
    Ok(Op::Property {
        var: variable(&property.expr)?,
        key: property.property.to_string(),
        value,
    })
}

fn label(var: String, labels: &[LabelExpr], add: bool) -> Result<Op, SessionError> {
    let [LabelExpr::Label(label)] = labels else {
        return Err(unsupported());
    };
    Ok(Op::Label {
        var,
        label: label.to_string(),
        add,
    })
}

fn node_labels(expr: &LabelExpr, labels: &mut Vec<String>) -> Result<(), SessionError> {
    match expr {
        LabelExpr::Label(name) => labels.push(name.to_string()),
        LabelExpr::And(parts) => {
            for part in parts {
                node_labels(part, labels)?
            }
        }
        _ => return Err(unsupported()),
    }
    Ok(())
}

fn operation(clause: &Clause, params: &Params) -> Result<Op, SessionError> {
    use PatternElement::{Node, Relationship};
    match clause {
        Clause::Create(create) => {
            let [path] = create.pattern.as_slice() else {
                return Err(unsupported());
            };
            match path.elements.as_slice() {
                [Node(n)] if n.properties_param.is_none() && n.where_expr.is_none() => {
                    let mut labels = Vec::new();
                    if let Some(expr) = &n.label_expr {
                        node_labels(expr, &mut labels)?;
                    }
                    let props =
                        properties(n.properties.iter().map(|(k, v)| (k.to_string(), v)), params)?;
                    Ok(Op::Node(labels, props))
                }
                [Node(a), Relationship(r), Node(b)]
                    if !a.has_properties
                        && !b.has_properties
                        && a.label_expr.is_none()
                        && b.label_expr.is_none()
                        && r.properties_param.is_none()
                        && !r.is_variable_length() =>
                {
                    let (Some(from), Some(to), Some(LabelExpr::Label(kind))) =
                        (&a.variable, &b.variable, &r.type_expr)
                    else {
                        return Err(unsupported());
                    };
                    let (from, to) = match r.direction {
                        Direction::Right => (from, to),
                        Direction::Left => (to, from),
                        Direction::Both => return Err(unsupported()),
                    };
                    let props =
                        properties(r.properties.iter().map(|(k, v)| (k.to_string(), v)), params)?;
                    Ok(Op::Relationship {
                        from: from.to_string(),
                        to: to.to_string(),
                        kind: kind.to_string(),
                        props,
                    })
                }
                _ => Err(unsupported()),
            }
        }
        Clause::Set(set) => {
            let [item] = set.items.as_slice() else {
                return Err(unsupported());
            };
            match (&item.property, &item.variable, &item.value) {
                (Some(p), None, Some(v)) if !item.merge => field(p, Some(parameter(v, params)?)),
                (None, Some(n), None) => label(n.to_string(), &item.labels, true),
                _ => Err(unsupported()),
            }
        }
        Clause::Remove(remove) => {
            let [item] = remove.items.as_slice() else {
                return Err(unsupported());
            };
            match (&item.property, &item.variable) {
                (Some(p), None) => field(p, None),
                (None, Some(n)) => label(n.to_string(), &item.labels, false),
                _ => Err(unsupported()),
            }
        }
        Clause::Delete(delete) => {
            let [expr] = delete.expressions.as_slice() else {
                return Err(unsupported());
            };
            Ok(Op::Delete {
                var: variable(expr)?,
                detach: delete.detach,
            })
        }
        _ => Err(unsupported()),
    }
}

fn projection(
    statement: &str,
    prefix: &[Clause],
    op: &Op,
) -> Result<(String, String), SessionError> {
    let variables = match op {
        Op::Node(..) => return Err(unsupported()),
        Op::Relationship { from, to, .. } => format!("{}, {}", quote_name(from), quote_name(to)),
        Op::Property { var, .. } | Op::Label { var, .. } | Op::Delete { var, .. } => {
            quote_name(var)
        }
    };
    // The parser's clause nodes carry no source spans. A keyword token
    // only suggests a split. Prove it by reparsing and comparing the AST.
    for token in tokenize(statement) {
        if token.kind != TokenKind::Keyword
            || !["CREATE", "SET", "REMOVE", "DELETE", "DETACH"]
                .iter()
                .any(|w| w.eq_ignore_ascii_case(&statement[token.range.clone()]))
        {
            continue;
        }
        let query = format!(
            "{}\nRETURN [{variables}] AS targets LIMIT $__review_limit",
            &statement[..token.range.start]
        );
        if let Ok(ast) = parse(&query)
            && let Some((Clause::Return(_), clauses)) = ast.clauses.split_last()
            && clauses == prefix
            && ast.next.is_none()
            && ast.union.is_none()
            && ast.definitions.is_empty()
            && ast.preamble == PreambleMode::Execute
        {
            let count = format!("{}\nRETURN count(*)", &statement[..token.range.start]);
            return Ok((count, query));
        }
    }
    Err(unsupported())
}

fn change(
    op: &Op,
    cells: &[Value],
    stage: &mut Stage,
    seen: &mut HashSet<Target>,
) -> Result<Option<Change>, SessionError> {
    if let Op::Relationship { kind, props, .. } = op {
        let [Value::Node(from), Value::Node(to)] = cells else {
            return Err(unsupported());
        };
        return Ok(Some(Change::CreateRelationship {
            temporary: stage.temporary_id(),
            start: ElementId::Stored(from.id),
            end: ElementId::Stored(to.id),
            kind: kind.clone(),
            properties: props.clone(),
        }));
    }
    let (target, properties) = match cells {
        [Value::Node(n)] => (Target::Node(ElementId::Stored(n.id)), &n.properties),
        [Value::Relationship(r)] => (Target::Relationship(ElementId::Stored(r.id)), &r.properties),
        _ => return Err(unsupported()),
    };
    if !seen.insert(target) {
        return Ok(None);
    }
    Ok(Some(match (op, target) {
        (Op::Property { key, value, .. }, _) => {
            if properties.get(key).is_some_and(|v| !editable(v)) {
                return Err(unsupported());
            }
            match value {
                Some(v) => Change::SetProperty {
                    target,
                    key: key.clone(),
                    value: v.clone(),
                },
                None => Change::RemoveProperty {
                    target,
                    key: key.clone(),
                },
            }
        }
        (Op::Label { label, add, .. }, Target::Node(id)) => {
            if *add {
                Change::AddLabel {
                    id,
                    label: label.clone(),
                }
            } else {
                Change::RemoveLabel {
                    id,
                    label: label.clone(),
                }
            }
        }
        (Op::Delete { detach, .. }, Target::Node(id)) => Change::DeleteNode {
            id,
            detach: *detach,
        },
        (Op::Delete { .. }, Target::Relationship(id)) => Change::DeleteRelationship { id },
        _ => return Err(unsupported()),
    }))
}

pub(crate) fn prepare(
    engine: &mut dyn EngineSession,
    draft: &Draft,
    options: RunOptions,
    cancel: &CancelToken,
) -> Result<Stage, SessionError> {
    let ast = parse(&draft.statement).map_err(|_| unsupported())?;
    if ast.next.is_some()
        || ast.union.is_some()
        || !ast.definitions.is_empty()
        || ast.preamble != PreambleMode::Execute
        || ast.brace_wrapped
    {
        return Err(unsupported());
    }
    let clauses = match ast.clauses.as_slice() {
        [prefix @ .., Clause::Return(_)] => prefix,
        all => all,
    };
    let (write, prefix) = clauses.split_last().ok_or_else(unsupported)?;
    if !prefix
        .iter()
        .all(|c| matches!(c,Clause::Match(m) if !m.optional))
    {
        return Err(unsupported());
    }
    let op = operation(write, &draft.params)?;
    let plan = engine.explain(&draft.statement, &draft.params, Namespace::Data)?;
    if !matches!(plan.query_kind, QueryKind::Write | QueryKind::ReadWrite)
        || plan.notifications.iter().any(|n| n.is_warning())
    {
        return Err(SessionError::Unsupported{message:"The writer could not confirm the original plan. Ask again against a fresh snapshot.".into()});
    }
    let mut stage = Stage::new();
    if let Op::Node(labels, props) = op {
        if !prefix.is_empty() {
            return Err(unsupported());
        }
        stage.create_node(labels, props);
        return Ok(stage);
    }
    if prefix.is_empty() {
        return Err(unsupported());
    }
    let (count, query) = projection(&draft.statement, prefix, &op)?;
    // Resolve every target from one statement. Repeated pages could
    // combine different result sets for a volatile predicate. Bound the
    // read under safe mode and refuse any growth or shrinkage since count.
    let options = RunOptions {
        safe_mode: None,
        ..options.as_background()
    };
    let mut params = draft.params.clone();
    if engine
        .explain(&count, &params, Namespace::Data)?
        .query_kind
        .writes()
    {
        return Err(unsupported());
    }
    let total = engine.run(&count, &params, &options, cancel)?;
    let Some(Value::Integer(n)) = total.rows.first().and_then(|row| row.first()) else {
        return Err(unsupported());
    };
    let limit = n.checked_add(1).ok_or_else(unsupported)?;
    if params
        .insert("__review_limit".into(), Value::Integer(limit))
        .is_some()
        || engine
            .explain(&query, &params, Namespace::Data)?
            .query_kind
            .writes()
    {
        return Err(unsupported());
    }
    let rows = engine.run(&query, &params, &options, cancel)?;
    if rows.truncated || rows.rows.len() as i64 != *n {
        return Err(SessionError::Unsupported {
            message: "The number of matching elements changed during review. Nothing was staged."
                .into(),
        });
    }
    let mut seen = HashSet::new();
    let mut changes = Vec::new();
    for row in &rows.rows {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let [Value::List(cells)] = row.as_slice() else {
            return Err(unsupported());
        };
        if let Some(change) = change(&op, cells, &mut stage, &mut seen)? {
            changes.push(change);
        }
    }
    if stage.push_group(changes).is_none() {
        return Err(SessionError::Unsupported {
            message: "No elements match the Ask statement in this database. Nothing was staged."
                .into(),
        });
    }
    Ok(stage)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filters(statement: &str) -> Vec<(String, String)> {
        title_filters(&Draft {
            statement: statement.into(),
            params: Params::from([
                ("keyword".into(), Value::String("Climate".into())),
                ("other".into(), Value::String("Books".into())),
                ("count".into(), Value::Integer(5)),
            ]),
        })
    }

    #[test]
    fn title_filters_resolve_only_the_bound_nodes_and_string_values_in_order() {
        let query = "MATCH (a:Article)-[:HAS_TOPIC]->(t:Topic)
                     WHERE (toLower((a.title)) CONTAINS $keyword)
                       AND (t.name = $other AND (UPPER($other) = toUpper(t.title)))
                     RETURN t.name, count(a) AS articles ORDER BY articles DESC LIMIT $count";
        assert_eq!(
            filters(query),
            [
                ("Article".into(), "Climate".into()),
                ("Topic".into(), "Books".into())
            ]
        );
        for statement in [
            "MATCH (a:Article {title: $keyword}) RETURN a",
            "MATCH (a:Article WHERE a.title = $keyword) RETURN a",
        ] {
            assert_eq!(filters(statement), [("Article".into(), "Climate".into())]);
        }
        for predicate in [
            "a.title = ($keyword)",
            "LOWER(a.title) CONTAINS toLower($keyword)",
            "a.`title` STARTS WITH $keyword",
            "a.title ENDS WITH $keyword",
        ] {
            assert_eq!(
                filters(&format!("MATCH (a:Article) WHERE {predicate} RETURN a")),
                [("Article".into(), "Climate".into())]
            );
        }
    }

    #[test]
    fn title_filters_skip_ambiguous_predicates_and_unrelated_bindings() {
        for statement in [
            "MATCH (a:Article) RETURN a.title CONTAINS $keyword",
            "MATCH (a:Article {title: $keyword}), (a:Book) RETURN a",
            "MATCH (a:Article {section: $keyword}) RETURN a.title",
            "MATCH (a:Article) WHERE a.section = $keyword RETURN a.title",
            "MATCH (a:Article) WHERE NOT (a.title CONTAINS $keyword) RETURN a",
            "MATCH (a:Article) WHERE a.title <> $keyword RETURN a",
            "MATCH (a:Article) WHERE a.title = $keyword OR a.section = $keyword RETURN a",
            "MATCH (a:Article) WHERE $keyword CONTAINS a.title RETURN a",
            "MATCH (a:Article) WHERE a.title = $count RETURN a",
            "MATCH (a:Article) WHERE a.title = $missing RETURN a",
            "MATCH (a:Article) WHERE trim(a.title) = $keyword RETURN a",
            "MATCH (a:Article)-[r:T]->(b) WHERE r.title = $keyword RETURN b",
            "MATCH (a:Article)-[:T]->(b) WHERE b.title = $keyword RETURN b",
            "MATCH (a:Article) MATCH (t:Topic) WHERE a.title = $keyword RETURN t",
            "MATCH (a:Article:Book) WHERE a.title = $keyword RETURN a",
            "MATCH (a:Article), (a:Book) WHERE a.title = $keyword RETURN a",
            "OPTIONAL MATCH (a:Article) WHERE a.title = $keyword RETURN a",
            "MATCH (a:Article) WHERE a.title = $keyword DELETE a RETURN a",
            "MATCH (a:Article) WHERE a.title = $keyword RETURN a UNION RETURN $keyword AS a",
            "MATCH (a:Article) WHERE a.title = $keyword RETURN",
        ] {
            assert!(filters(statement).is_empty(), "{statement}");
        }
    }
}
