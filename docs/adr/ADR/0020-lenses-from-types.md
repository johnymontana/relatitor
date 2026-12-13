---
type: ADR
id: ADR-0020
number: 20
title: "Lenses and typed cells come from the types in the data"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
  - 2
IN_AREA:
  - "[[Area/lenses]]"
DEPENDS_ON:
  - "[[ADR/0004-ui-and-core-crates]]"
  - "[[ADR/0007-actions-map-to-relate-commands]]"
---
# ADR-0020: Lenses and typed cells come from the types in the data

## Context

The richer sample databases held geospatial points, dates, real embeddings, image links and source documents. A table of raw values hides all of that.

## Decision

The Explore tab holds lenses: Graph, Table, Map, Time, Vectors and Reader. A type profiler in the core finds points, dates, vectors, image links, text that reads as a date, and the document shape, and the app offers only the lenses the data supports. Cells are drawn by type everywhere: dates as dates, points with coordinates, links as links, long text folded. Area, time and text filters combine, compile to one parameterized Cypher statement, and that statement is shown.

## Consequences

- The profiler's result is cached per database and refreshed when the store changes.
- A user can always copy the statement behind a filtered view into the Query tab.
- 2026-12-11, typed cells are built (issue #26): `ui/value_view.rs` in the app draws every value type in a compact and an expanded variant, from pure formatting in the core (`result/display.rs`). Links open in the system browser only after a click, and the first time in a run after a confirmation.
- 2026-12-12, a first type check is built (issue #20): the Schema tab's property profiles mark a property whose sampled strings all read as ISO dates or date-times as "date stored as text" (`catalog::reads_as_date`), and a property with values of more than one type as "mixed types". Relate 1.6.0 reports both types of a mixed property in `db.schema.nodeTypeProperties()` (for example `INTEGER NOT NULL` and `STRING NOT NULL`), and accepts the property name as a parameter in `n[$property]`, so profiles never write a property name into a statement. The Explore type profiler and its lenses are not built.
- 2026-12-12, the type profiler is built in the core (issue #40), with no screen yet: `explore::profile_types` classifies each property from its declared type first and a bounded sample second (SRIDs of points, the float-list vector rule, provisional string and integer rules), reports counts and date ranges over the sample, and finds the document shape from `db.schema.visualization()` with a provisional confidence. Its result is cached per open database, keyed by the snapshot and the store's checkpoint, which the engine reads from the store's metadata without opening it; commits a live session sees before a checkpoint do not refresh it. On the fixtures every statement passes safe mode and plans as a read.
