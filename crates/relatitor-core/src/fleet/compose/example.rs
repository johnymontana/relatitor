//! The design's worked example (docs/design/graph-composition): three agent
//! memories that name their ontology Agent Memory, in a private temporary
//! folder that is removed on drop. No user path or setting is involved.

use std::collections::BTreeSet;

use tempfile::TempDir;

use super::{Plan, Source};
use crate::engine::seed;
use crate::fleet::{Registry, Sources};

const ONTOLOGY: &str = "schema: https://neo4j.com/docs/ontology-graph-spec/1.2.0/schema.json
version: VERSION
id: agent-memory
name: Agent Memory
nodes:
  person:
    label: Person
    properties:
      id: {type: INTEGER, unique: true}
      name: {type: STRING}
  release:
    label: Release
    properties:
      version: {type: STRING, unique: true}
  decision:
    label: Decision
    properties:
      id: {type: STRING, unique: true}
      status: {type: STRING}
  task:
    label: Task
    properties:
      id: {type: STRING, unique: true}
  source:
    label: Source
    properties:
      url: {type: STRING, unique: true}
relationships:
  assigned_to:
    type: ASSIGNED_TO
    from: {node: task, max_count: 1}
    to: {node: person}
";

const STORES: [(&str, &str, &str); 3] = [
    (
        "planner",
        "1.3.0",
        "CREATE (ada:Person {id: 7, name: 'Ada'}), (:Release {version: '2.4'}), \
         (:Decision {id: 'D-17', status: 'approved'}), (t:Task {id: 'T-42'}), \
         (t)-[:ASSIGNED_TO]->(ada)",
    ),
    (
        "researcher",
        "1.2.0",
        "CREATE (:Person {id: 7, name: 'Ada'}), (:Release {version: '2.4'}), \
         (:Source {url: 'https://example.com/1'}), (:Source {url: 'https://example.com/2'})",
    ),
    (
        "coder",
        "1.2.0",
        "CREATE (:Person {id: 7, name: 'Ada'}), (bob:Person {id: 8, name: 'Bob'}), \
         (:Release {version: '2.4'}), (:Decision {id: 'D-17', status: 'superseded'}), \
         (t:Task {id: 'T-42'}), (t)-[:ASSIGNED_TO]->(bob)",
    ),
];

/// Three temporary stores to compose: planner (A), researcher (B), coder (C).
pub struct Example {
    pub plan: Plan,
    _folder: TempDir,
}

impl Example {
    /// Blocking. Build the three stores in a new private folder.
    pub fn create() -> Result<Self, String> {
        let folder = tempfile::Builder::new()
            .prefix("relatitor-compose-example-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        let mut sources = Vec::new();
        for (name, version, script) in STORES {
            let path = folder.path().join(name);
            let yaml = ONTOLOGY.replace("VERSION", version);
            seed::build(&path, name, script, Some((name, &yaml))).map_err(|e| e.to_string())?;
            let row = Registry::default()
                .scan(&Sources {
                    recents: vec![path],
                    ..Default::default()
                })
                .rows
                .pop()
                .ok_or_else(|| format!("Could not read the {name} example."))?;
            sources.push(Source {
                row,
                labels: BTreeSet::new(),
            });
        }
        Ok(Self {
            plan: Plan {
                sources,
                ..Default::default()
            },
            _folder: folder,
        })
    }
}
