---
type: ADR
id: ADR-0021
number: 21
title: "Bundle a Natural Earth basemap and draw it natively"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
IN_AREA:
  - "[[Area/map]]"
DEPENDS_ON:
  - "[[ADR/0020-lenses-from-types]]"
---
# ADR-0021: Bundle a Natural Earth basemap and draw it natively

## Context

The Map lens needs a basemap. Online tiles would break the on-device promise and need a web view or a tile renderer. The owner named the layers.

## Decision

The basemap is Natural Earth at 1:10m, cultural and physical: admin 0 countries, admin 1 states and provinces, admin 2 counties, populated places, roads, rivers and lakes. The layers are simplified into zoom tiers at build time, shipped inside the app and drawn natively in GPUI. There are no online tiles.

## Consequences

- Natural Earth data is in the public domain. The app credits it with "Made with Natural Earth".
- Admin 2 covers the United States only: 3,224 counties.
- Measured in a trial: three tiers total 24.2 MB as gzipped GeoJSON, of which full-detail admin 1 polygons are 7.3 MB. The app needs a compact binary format, which has not been built or measured.
- The North America roads supplement, a further 45.6 MB download, is not included.
- 2026-12-11, the M1 point locator ships a 2-degree land mask (180 by 90 cells, 4,365 bytes as text) derived from `ne_10m_admin_0_countries` version 5.1.1 by `scripts/derive-land-mask.py` (issue #26). It is separate from the M2 basemap tiers.
- 2026-12-12, the owner decided where the basemap files come from and how they are built (#324). The Natural Earth files come from the natural-earth-vector repository at the pinned tag v5.1.2, with their SHA-256 checksums recorded in this repository. The build step uses Node mapshaper, and the app reads the shipped tiers with a small Rust reader. The generated tiers are committed under `assets/basemap/`. The format and tolerances are for spike #46.
- 2026-12-12, spike #46 built and measured binary tier formats from the v5.1.2 files: a topological binary format with shared arcs comes to 11.08 MB for the three tiers, against 26.06 MB of gzipped GeoJSON rebuilt with the same layers. Proposed in ADR-0055.
