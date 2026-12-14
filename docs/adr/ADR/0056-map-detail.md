---
type: ADR
id: ADR-0056
number: 56
title: "Keep the Map lens offline at world to metropolitan scale"
status: proposed
date:
  __type: date
  value: 2026-12-13
phases:
  - 5
IN_AREA:
  - "[[Area/map]]"
DEPENDS_ON:
  - "[[ADR/0021-natural-earth-basemap]]"
  - "[[ADR/0022-basemap-defaults]]"
  - "[[ADR/0055-basemap-tier-format]]"
---
# ADR-0056: Keep the Map lens offline at world to metropolitan scale

## Context

Issue #100 asks whether to add street detail after M2. ADR-0022 leaves that question open. At zoom 8, Natural Earth's 1:10m coastline already shows straight edges. The roads show major routes and county coverage ends at the United States border. Magnifying tier C would give the impression that these features locate a point precisely.

## Decision

Keep the Map lens at world to metropolitan scale through M6. Stop at zoom 8 with the three bundled Natural Earth tiers (ADR-0021, ADR-0022 and ADR-0055). The basemap never requests tiles or data over the network. Keep the original coordinates available for inspecting a point.

## Consequences

- Coordinates and spatial predicates retain their original precision even if two dots overlap at the highest zoom.
- If a need for street detail arises, evaluate an optional, locally installed regional dataset first. Measure download size, space on disk, decode time and frame time for a representative region. Check redistribution rights, attribution, updates and what the map shows at the edge of coverage before choosing a source.
- An online tile service would receive the area in view and the zoom level as the user moves around the map. Even a per-database opt-in would change ADR-0021 and require a separate decision.
