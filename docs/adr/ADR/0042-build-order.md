---
type: ADR
id: ADR-0042
number: 42
title: "Build in five phases, with phase 2 split into two milestones"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/planning]]"
---
# ADR-0042: Build in five phases, with phase 2 split into two milestones

## Context

The design brief ordered the work into five phases and the owner moved several items between them. Phase 2 became the largest by some distance.

## Decision

- Phase 1: one database, read-only. Shell, both themes, overview, query workspace, inspector with vector pictures, typed cells, graph surface on macOS and a first Windows build.
- Phase 2: Time lens, Map lens with the basemap, box and radius search and lines between places, find similar and fulltext search, serve, back up and convert. Then Ask, provider settings and the ontology studio.
- Phase 3: editing.
- Phase 4: fleet.
- Phase 5: import, sync, extensions, limits, the web build, the Vectors lens, the source reader, polygon search, region shading and the findings engine.

Phase 2 is tracked as two milestones: lenses and operate first, Ask and ontology second. A foundations milestone comes before phase 1.

## Consequences

- GitHub milestones M0 to M6 follow this order.
- Moving an item between phases is a new ADR that supersedes this one.
