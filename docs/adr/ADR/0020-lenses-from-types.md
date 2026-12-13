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
- 2026-12-12, the Explore frame is built (issue #42): the lens row offers Graph and Table always, Map when a property holds points, Time when one holds a real date or date-time (text dates and years do not count yet), Vectors when one holds vectors, and Reader when the document shape's confidence is at least 0.8, a provisional threshold that keeps the `findings` fixture's sensor readings (0.6) out and lets the `document` fixture (1.0) in. The rule is one function, `explore::frame::lens_availability`. A lens not offered is drawn disabled with its reason on hover. Show Cypher shows the filter compiler's statement and parameters for the lens showing, with Open in Query. On the fixtures, `basic` offers only Graph and Table and `typed` adds Map and Time.
- 2026-12-13, the command palette's node search (issue #53) can pin its text as the shared filter's text chip, through the core's frame alone: a fulltext hit pins the same index query on its index (`TextMatch` with an index), a fallback hit a `CONTAINS` match on the property it scanned. In Relate 1.6.0 the `SEARCH` clause works on fulltext indexes and gives the same hits and scores as `db.index.fulltext.queryNodes`, but it needs the index name written into the statement, so the app keeps the procedure, whose index name is a parameter.
- 2026-12-13, the Map lens is built (issue #49): it draws a label's WGS-84 points (SRID 4326 or 4979) from the point properties the profiler found; a Cartesian point on the same property is counted and named as not on the map, never drawn. In Relate 1.6.0 `place.srid` works on a point value, though planning it warns that the property key `srid` does not exist.
- 2026-12-13, a Schema tab profile's first statement opens in the Query tab with its parameters, running nothing (issue #231).
- 2026-12-13, the filter bar's Add control is built (issue #396): text and equals conditions name a property of the label listed from its declared type (strings for text; strings, integers, floats, booleans, dates and date-times for equals, long text left out), and the equality's value is read as that type. Provisionally a text match uses a fulltext index on the label that covers the property, as the palette's pinned search does, and otherwise keeps the nodes whose property contains the text, ignoring case; the owner may prefer contains always.
- 2026-12-13, the Time lens is offered when a label's property holds a real date or date-time, text that reads as a date, or integer years (issue #336); the last two are read for viewing and marked inferred. On the fixtures, `basic` now offers Time too, for `Company.founded`, an integer year.
