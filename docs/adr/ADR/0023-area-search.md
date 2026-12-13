---
type: ADR
id: ADR-0023
number: 23
title: "Search by box and radius in the engine, by polygon in the app"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
  - 5
IN_AREA:
  - "[[Area/map]]"
DEPENDS_ON:
  - "[[ADR/0007-actions-map-to-relate-commands]]"
  - "[[ADR/0020-lenses-from-types]]"
---
# ADR-0023: Search by box and radius in the engine, by polygon in the app

## Context

Relate v1.6.0 has two spatial predicates: `point.withinBBox` and `point.distance`. It has no polygon predicate.

## Decision

A box or circle drawn on the map becomes one of the two predicates. A polygon search sends the polygon's bounding box to the engine and tests each returned point in Rust. The interface says which part ran in the engine and which in the app.

## Consequences

- Box and radius search are in the first map release. Polygon search comes later (ADR-0042).
- Counting points per region for shading also happens in the app (ADR-0024).
- If Relate gains a polygon predicate, the filter compiler changes and nothing else does.
- 2026-12-12, the filter compiler is built in the core (issue #41, `explore/filter.rs`): a box compiles to `point.withinBBox` and a radius to `point.distance`, with the property name and every coordinate as parameters, and a polygon compiles to its bounding box marked with a point-in-polygon second step for the app. Relate 1.6.0 accepts both predicates on `n[$property]` with points built from float parameters, under safe mode. A box across the antimeridian is refused until issue #50 splits it. No screen uses it yet.
- 2026-12-13, box and circle search are built on the Map lens (issue #50): a drawn box compiles to `point.withinBBox` and a circle to `point.distance` with the radius in metres, through the filter compiler, as the shared filter's area. A box across the antimeridian is split into two `point.withinBBox` joined by `OR`, with the edges 180 and -180 as parameters. Relate 1.6.0 accepts a longitude of exactly 180 and -180 in `point.withinBBox` under safe mode with the `typed` fixture's point index, and the split gives the same places as two direct queries. Relate 1.6.0 also reads one box whose west edge is east of its east edge as crossing the antimeridian; the split does not rely on that.
