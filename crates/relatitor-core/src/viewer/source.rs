//! Browser identities never come from a filename. Local graph IDs only
//! have meaning inside a particular incarnation of a source (#755).

use crate::graph::Selection;
use crate::result::{Relationship, ResultSet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    id: NonZeroU32,
    generation: NonZeroU32,
}

impl Source {
    pub fn new(id: NonZeroU32) -> Self {
        Self {
            id,
            generation: NonZeroU32::MIN,
        }
    }

    /// Exhaustion requires a fresh identity. Never wrap onto an old session.
    pub fn reopened(self) -> Option<Self> {
        Some(Self {
            generation: self.generation.checked_add(1)?,
            ..self
        })
    }

    pub fn node(self, id: i64) -> Element {
        Element {
            source: self,
            kind: Kind::Node,
            id,
        }
    }

    pub fn relationship(self, edge: &Relationship) -> [Element; 3] {
        [
            self.node(edge.start),
            Element {
                source: self,
                kind: Kind::Relationship,
                id: edge.id,
            },
            self.node(edge.end),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceKind {
    File,
    Copy,
    Opfs,
    Live,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Capabilities {
    pub query: bool,
    pub explain: bool,
    pub keep: bool,
    pub changes: bool,
    pub trace: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Descriptor {
    pub source: Source,
    pub kind: SourceKind,
    pub name: String,
    pub locator: Option<String>,
    pub capabilities: Capabilities,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Node,
    Relationship,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Element {
    pub source: Source,
    pub kind: Kind,
    #[serde(with = "decimal")]
    pub id: i64,
}

mod decimal {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(id: &i64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(id)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}

impl Element {
    /// Only strip the scope at the boundary to a single-source graph.
    pub fn selection(self, target: Source) -> Option<Selection> {
        (self.source == target).then(|| match self.kind {
            Kind::Node => Selection::of_nodes([self.id.to_string()]),
            Kind::Relationship => Selection {
                relationships: vec![self.id.to_string()],
                ..Default::default()
            },
        })
    }
}

/// The outer browser route leaves the shared desktop NVL protocol untouched.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Routed<T> {
    pub source: Source,
    pub body: T,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
    Nodes,
    Relationships,
    Sample,
    Query,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub source: Source,
    pub run: NonZeroU32,
    pub request: NonZeroU32,
    pub operation: Operation,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Reply {
    pub ticket: Request,
    pub elapsed_ms: u32,
    pub outcome: Outcome,
}

/// Keep the ResultSet (including timings and row coverage) opaque to JS.
/// Even a JSON-only transport must never parse i64 values as doubles.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Rows(String),
    Error(String),
}

pub struct Completed {
    pub ticket: Request,
    pub elapsed_ms: u32,
    pub result: Result<ResultSet, String>,
}

/// One gate per open source. A newer run supersedes all outstanding
/// requests in an older one. Request numbers increase within each run.
pub struct Reads {
    source: Source,
    run: u32,
    last: u32,
    pending: BTreeMap<NonZeroU32, Operation>,
}

impl Reads {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            run: 0,
            last: 0,
            pending: BTreeMap::new(),
        }
    }

    pub fn begin(&mut self, ticket: Request) -> bool {
        let run = ticket.run.get();
        if ticket.source != self.source
            || run < self.run
            || (run == self.run && ticket.request.get() <= self.last)
        {
            return false;
        }
        if run > self.run {
            self.pending.clear();
            self.run = run;
        }
        self.last = ticket.request.get();
        self.pending.insert(ticket.request, ticket.operation);
        true
    }

    fn pending(&self, ticket: Request) -> bool {
        self.source == ticket.source
            && self.run == ticket.run.get()
            && self.pending.get(&ticket.request) == Some(&ticket.operation)
    }

    pub fn withdraw(&mut self, ticket: Request) -> bool {
        self.pending(ticket) && self.pending.remove(&ticket.request).is_some()
    }

    /// Stale replies are benign. Malformed replies fail before consuming
    /// the ticket, so a valid response can still be adopted.
    pub fn finish(&mut self, reply: Reply) -> Result<Option<Completed>, String> {
        let ticket = reply.ticket;
        if !self.pending(ticket) {
            return Ok(None);
        }
        let result = match reply.outcome {
            Outcome::Error(message) if message.trim().is_empty() => {
                return Err("Missing error message".into());
            }
            Outcome::Error(message) => Err(message),
            Outcome::Rows(json) => {
                let result: ResultSet = serde_json::from_str(&json).map_err(|e| e.to_string())?;
                if result.kept_rows != result.rows.len() as u64
                    || result.kept_rows > result.total_rows
                    || result.truncated != (result.kept_rows < result.total_rows)
                    || result.rows.iter().any(|r| r.len() != result.columns.len())
                {
                    return Err("Invalid row coverage".into());
                }
                Ok(result)
            }
        };
        self.pending.remove(&ticket.request);
        Ok(Some(Completed {
            ticket,
            elapsed_ms: reply.elapsed_ms,
            result,
        }))
    }
}

#[cfg(test)]
mod tests;
