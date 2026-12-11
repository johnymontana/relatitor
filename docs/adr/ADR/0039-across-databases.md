---
type: ADR
id: ADR-0039
number: 39
title: "Across databases: stacked results and no joins"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 4
IN_AREA:
  - "[[Area/fleet]]"
DEPENDS_ON:
  - "[[ADR/0037-fleet-discovery]]"
---
# ADR-0039: Across databases: stacked results and no joins

## Context

Relate has no cross-database joins. Users still want to ask one question of several stores and to compare them.

## Decision

- A query across databases runs once per store, and the results are stacked with a database column. The app does no joins.
- A store that errors or is locked reports that in its own row and does not block the others.
- Comparisons are built in this order: schema, catalogs and counts, then entity names, relationships in common, property values and vectors.
- Fleet-wide actions: back up all, checkpoint all, and apply one ontology to many.

## Consequences

- Fan-out lives in the core and is bounded in concurrency.
- Fleet-wide writes follow the same lease rules as single edits and report per store.
