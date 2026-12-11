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
