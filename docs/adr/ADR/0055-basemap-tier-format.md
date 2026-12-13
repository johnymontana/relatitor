---
type: ADR
id: ADR-0055
number: 55
title: "Basemap tiers ship as a topological binary format with shared arcs, read by a small Rust reader"
status: accepted
date:
  __type: date
  value: 2026-12-12
phases:
  - 2
IN_AREA:
  - "[[Area/map]]"
DEPENDS_ON:
  - "[[ADR/0021-natural-earth-basemap]]"
  - "[[ADR/0022-basemap-defaults]]"
---
# ADR-0055: Basemap tiers ship as a topological binary format with shared arcs, read by a small Rust reader

## Context

ADR-0021 bundles a Natural Earth basemap and asks for a compact binary format; ADR-0022 sets three tiers that change at zoom 3 and zoom 6. The trial stored the tiers as gzipped GeoJSON, 24.2 MB, and simplified each feature on its own, which opens slivers between neighbours. ADR-0022 left open whether admin 1 polygons ship at full detail. The owner decided on 2026-12-12 (#324) that the build step uses Node mapshaper, that the app reads the tiers with a small Rust reader, and that the tiers are committed under `assets/basemap/`.

Spike #46 (`spikes/basemap-format/`) built the tiers from the Natural Earth 1:10m files of v5.1.2 in five formats and measured them on the owner's Mac (Apple silicon). Total size of the three tiers, with the same layers and grid:

| Format | Total | Tier C load |
|---|---|---|
| GeoJSON, gzipped (the trial's format) | 26.06 MB | 485 ms |
| TopoJSON, gzipped | 11.26 MB | 284 ms |
| Custom binary with shared arcs (RBT1) | 11.08 MB | 40 ms |
| FlatGeobuf | 82.02 MB | not built |
| GeoParquet | 56.26 MB | not built |

At tier A, simplifying each country on its own opened 853 slivers and 10,195 km² of overlap between neighbours; simplifying shared borders once opened none. Details, method and what was not measured: `spikes/basemap-format/README.md` and `docs/design/basemap.md`.

## Decision

- **Format.** Each tier is one binary file. All layers of a tier share one table of arcs, so a border that two features or two layers share is stored once. Coordinates are integers on a fixed grid in degrees, stored as zigzag varint deltas. Rings and lines are lists of arc references. Attributes are columns: name, code, kind, population and `min_zoom`. The spike's RBT1 layout is the starting point. The files are not compressed, so that the reader needs only the Rust standard library.
- **Build.** mapshaper imports all layers of a tier into one dataset, so that they share arcs, simplifies the arcs once with Douglas-Peucker in degrees and `keep-shapes`, and writes TopoJSON. A converter writes the binary file from it.
- **Tiers.** Tier A serves zooms below 3, tier B zooms 3 to below 6, tier C zoom 6 and above. A tier holds every feature whose Natural Earth `min_zoom` is below the tier's upper zoom. Roads are drawn from zoom 5, so tier A has none. Counties have `min_zoom` 6.5 or more, so only tier C has them.
- **Tolerances and grid.** Tier A is simplified at 0.044 degrees and tier B at 0.0055 degrees, as in the trial; tier C is not simplified. The grid is 0.001 degrees for tier A and 0.0001 degrees (about 11 m) for tiers B and C.
- **Admin 1.** Admin 1 polygons ship at full detail in tier C, and in tiers A and B at those tiers' tolerances. Natural Earth's admin 1 lines layer ships too and is what the map draws.
- **Size.** The three tiers total 11.08 MB: 0.26 MB, 2.37 MB and 8.44 MB. That is under the trial's 24.2 MB.

## Consequences

- Neighbours stay sealed at every tier: a shared border is one arc, simplified once.
- With shared arcs, full-detail admin 1 polygons add 0.29 MB to tier C, against 7.3 MB as gzipped GeoJSON in the trial. Region shading (ADR-0024) needs no format change.
- The spike's reader is about 570 lines of std-only Rust, tests included, with no parser or decompression crate. Tier C loads in about 40 ms on the owner's Mac; the time to draw in GPUI is not known until the renderer exists (#48).
- The format is the project's own, so its layout must be versioned and tested in the core, and the converter must be kept with the build pipeline (#47).
- Gzipping the files would bring the total to 8.11 MB, at the cost of an inflate dependency in the reader. Not chosen; the app bundle's own compression covers the download.
- Rejected: gzipped GeoJSON (2.4 times the size, and the slowest to load); gzipped TopoJSON (as small, but needs a JSON parser and inflate, and loads about seven times slower); FlatGeobuf (no shared arcs, 82 MB); GeoParquet (no shared arcs, 56 MB, and needs the heavy arrow and parquet crates); per-feature simplification (slivers); admin 1 as lines only (saves only 0.29 MB); tier C at 0.00001 degrees (1.2 MB more for detail below the data's accuracy); admin 1 lines derived from the polygons (saves 0.06 MB but loses Natural Earth's per-line `min_zoom`).
- 2026-12-12, accepted by the owner as written (#324).
- 2026-12-12, the RBT1 version 1 reader is in the core (relatitor_core::basemap), std only, with its magic and version check, and refuses truncated and damaged files; tested on macOS, Windows and Linux (#357).
- 2026-12-12, the pipeline in `scripts/basemap/` built the tiers as decided and they are committed in `assets/basemap/` with a manifest (#47): tier A 258,073 bytes, tier B 2,373,927, tier C 8,441,075, total 11,073,075. A and B are byte for byte the spike's; C is 3,898 bytes smaller because it is rounded to its 0.0001 degree grid in mapshaper rather than in the converter. The converter is a Node script that writes the same bytes as the spike's Rust converter.
- 2026-12-12, the app reads the committed tiers (#333): they are embedded in the binary with `include_bytes!` (12.0 MB more in the debug binary) and decoded once per process off the UI thread, in 3, 15 and 53 ms for tiers A, B and C in a release build on the owner's Mac (16, 112 and 403 ms in a debug build). Country and county borders are drawn from the shared arcs, each once. A test reads every tier against `manifest.json` (sizes, features per layer and per zoom) on macOS, Windows and Linux; the manifest's SHA-256 is not checked there, since no hash crate is in the tree.
