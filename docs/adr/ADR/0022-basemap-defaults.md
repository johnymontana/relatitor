---
type: ADR
id: ADR-0022
number: 22
title: "Basemap defaults: Web Mercator, three tiers, world to metro"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
IN_AREA:
  - "[[Area/map]]"
DEPENDS_ON:
  - "[[ADR/0021-natural-earth-basemap]]"
---
# ADR-0022: Basemap defaults: Web Mercator, three tiers, world to metro

## Context

Drawing the Natural Earth layers at several zooms showed what the data supports. Roads do not exist below zoom 3 and then 10,024 segments arrive at once. By zoom 8 the 1:10m coastline is a handful of straight edges.

## Decision

- Web Mercator at every zoom, so a box of latitudes and longitudes is a rectangle on screen.
- Three tiers that change at zoom 3 and zoom 6. In the trial they were simplified at 0.044 degrees, 0.0055 degrees and full detail.
- Each feature appears at Natural Earth's own `min_zoom`. Roads are held back until zoom 5.
- The Map lens covers the whole world down to a metropolitan area, about zoom 8. Street-level detail is not part of this basemap.

## Consequences

- Shared borders should be simplified once, not per feature, so that neighbours do not open slivers at the coarse tier.
- Whether admin 1 polygons ship at full detail is decided with the binary format, since they are needed only to shade states at high zoom.
- Street-level detail would need another source and is an open question for a later phase.
- 2026-12-12, spike #46 confirmed that simplifying shared borders once seals neighbours: at tier A, per-feature simplification opened 853 slivers and 10,195 km² of overlap between countries, the topology step none. It measured admin 1 polygons at full detail adding 0.29 MB to tier C when they share arcs with the countries and lines. Format, tolerances and the admin 1 choice are decided in ADR-0055.
- 2026-12-12, issue #48 built Web Mercator in the core with pan, zoom about a point and fit to a box, unit-tested, and a map element in the app that uses them. Zoom runs from the world filling the view's height to zoom 8.
- 2026-12-12, issue #333 built the renderer to these defaults: tier A below zoom 3, B to below 6, C from 6, each feature from its own `min_zoom` and roads from zoom 5, Web Mercator to zoom 8. A scripted pan at world view, a pan at zoom 6 and a zoom from 0 to 8, in a 640 by 360 map in a release build on the owner's Mac, each ran at a median and 95th percentile of 16.7 ms a frame (60 Hz); the longest frames were 26, 26 and 71 ms. Pan and pinch with a real pointer are not yet checked by a person.
- 2026-12-13, issue #394 drew labels over a halo in `--m-land`: each name shaped once in the land colour and painted at eight offsets 1.2 px away, then the name on top. The same scripted measure in a release build on the owner's Mac, run before and after in turn, kept a median of 16.7 ms a frame in every phase; the 95th percentile stayed 16.7 ms for both pans and 17.8 to 18.1 ms for the zoom (17.9 ms before), and the longest frame of a zoom varied from run to run (21 and 53 ms after, 38 and 23 ms before) with no pattern a single frame can show.
