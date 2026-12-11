---
type: ADR
id: ADR-0036
number: 36
title: "Editing is staged and commits as one transaction"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 3
IN_AREA:
  - "[[Area/editing]]"
DEPENDS_ON:
  - "[[ADR/0006-read-only-by-default]]"
  - "[[ADR/0009-rust-owns-the-graph]]"
---
# ADR-0036: Editing is staged and commits as one transaction

## Context

Direct edits to a graph are easy to regret. Relate has transactions and checkpoints.

## Decision

- Editing is a mode. Entering it takes the writer lease.
- Changes are staged, shown as the Cypher they will run, and committed together in one transaction. Values go in as parameters.
- When staged changes delete anything, "checkpoint before committing" is ticked by default and can be unticked.
- Bulk edits apply to a selection: set or remove a property, add or remove a label, delete.
- Checks run before commit: constraints, and the ontology when one is stored.

## Consequences

- Nothing is written until the user commits.
- Staged edits map to Relate's `.begin`, `.commit`, `.rollback` and `.checkpoint`.
- Edits made on the graph surface arrive as proposals and join the same stage (ADR-0009).
