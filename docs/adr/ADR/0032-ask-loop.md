---
type: ADR
id: ADR-0032
number: 32
title: "Ask: draft, plan with EXPLAIN, repair, then run read-only"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
IN_AREA:
  - "[[Area/ask]]"
DEPENDS_ON:
  - "[[ADR/0031-query-workspace]]"
  - "[[ADR/0034-model-providers]]"
---
# ADR-0032: Ask: draft, plan with EXPLAIN, repair, then run read-only

## Context

Generated Cypher is often nearly right. Relate's EXPLAIN reports errors and notifications with remedies without running the statement.

## Decision

A question goes through fixed steps:

1. Load context: the ontology if one is stored, otherwise the inferred schema, plus the index catalog.
2. Generate one parameterized statement.
3. Plan it with EXPLAIN. Do not run it.
4. If the engine reports a problem, send the response back to the model. Stop after four attempts.
5. Classify the statement as a read or a write. A write stops and waits for the user's approval.
6. Run it in a read-only session with the timeout and row limit.
7. Show the rows, the final Cypher and the full trace.

Ask is a tab in each database and a global panel. Follow-up questions keep the conversation, and a "new question" control starts clean.

## Consequences

- A question never changes data by surprise.
- The trace teaches the schema and lets the user correct the model.
- 2026-12-11, the owner settled where the global panel goes. Ask in the rail opens a global Ask panel on the right, in the inspector's place, from any screen. The Ask tab of a database stays the full-size view.
