//! Compile the exact statements used by review and commit. Only quoted
//! names are written into Cypher. Even a temporary id becomes a parameter
//! once its CREATE has returned the engine's id.

use std::collections::BTreeMap;

use crate::cypher::quote_name;
use crate::result::{Map, Value};
use crate::session::Params;

use super::{Change, ElementId, Stage, Target, TempId};

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledChange {
    pub statement: String,
    pub params: Params,
    /// Parameters supplied by an earlier CREATE in the same transaction.
    pub bindings: BTreeMap<String, TempId>,
    /// The new id this statement produces, if any.
    pub creates: Option<TempId>,
}

impl Stage {
    pub fn compile(&self) -> Vec<CompiledChange> {
        self.changes().map(Change::compile).collect()
    }
}

impl Change {
    pub fn compile(&self) -> CompiledChange {
        let mut c = CompiledChange {
            statement: String::new(),
            params: Params::new(),
            bindings: BTreeMap::new(),
            creates: None,
        };
        c.statement = match self {
            Self::CreateNode {
                temporary,
                labels,
                properties,
            } => {
                c.creates = Some(*temporary);
                let labels: String = labels
                    .iter()
                    .map(|label| format!(":{}", quote_name(label)))
                    .collect();
                let props = c.properties(properties);
                format!("CREATE (n{labels}{props}) RETURN id(n) AS id")
            }
            Self::CreateRelationship {
                temporary,
                start,
                end,
                kind,
                properties,
            } => {
                c.creates = Some(*temporary);
                c.bind("start", *start);
                c.bind("end", *end);
                let props = c.properties(properties);
                let kind = quote_name(kind);
                format!(
                    "MATCH (a) WHERE id(a) = $start MATCH (b) WHERE id(b) = $end CREATE (a)-[r:{kind}{props}]->(b) RETURN id(r) AS id LIMIT 1"
                )
            }
            Self::DeleteNode { id, detach } => {
                let how = if *detach { "DETACH DELETE" } else { "DELETE" };
                c.update(Target::Node(*id), &format!("{how} e"))
            }
            Self::DeleteRelationship { id } => c.update(Target::Relationship(*id), "DELETE e"),
            Self::SetProperty { target, key, value } => {
                c.params.insert("value".into(), value.clone());
                c.update(*target, &format!("SET e.{} = $value", quote_name(key)))
            }
            Self::RemoveProperty { target, key } => {
                c.update(*target, &format!("REMOVE e.{}", quote_name(key)))
            }
            Self::AddLabel { id, label } => {
                c.update(Target::Node(*id), &format!("SET e:{}", quote_name(label)))
            }
            Self::RemoveLabel { id, label } => c.update(
                Target::Node(*id),
                &format!("REMOVE e:{}", quote_name(label)),
            ),
        };
        c
    }
}

impl CompiledChange {
    fn bind(&mut self, name: &str, id: ElementId) {
        match id {
            ElementId::Stored(id) => {
                self.params.insert(name.into(), Value::Integer(id));
            }
            ElementId::Temporary(id) => {
                self.bindings.insert(name.into(), id);
            }
        }
    }

    fn properties(&mut self, values: &Map) -> String {
        if values.is_empty() {
            return String::new();
        }
        let mut fields = Vec::with_capacity(values.len());
        for (index, (name, value)) in values.iter().enumerate() {
            let param = format!("p{index}");
            fields.push(format!("{}: ${param}", quote_name(name)));
            self.params.insert(param, value.clone());
        }
        format!(" {{{}}}", fields.join(", "))
    }

    fn update(&mut self, target: Target, action: &str) -> String {
        let (pattern, id) = match target {
            Target::Node(id) => ("(e)", id),
            Target::Relationship(id) => ("()-[e]->()", id),
        };
        self.bind("id", id);
        // A missing element must fail the transaction, not silently update
        // zero rows. Return the matched id even for a deleted element.
        format!("MATCH {pattern} WHERE id(e) = $id {action} RETURN $id AS id LIMIT 1")
    }
}
