---
type: ADR
id: ADR-0019
number: 19
title: "Draw vector properties as pictures"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
IN_AREA:
  - "[[Area/vectors]]"
DEPENDS_ON:
  - "[[ADR/0018-scales-status-and-selection]]"
---
# ADR-0019: Draw vector properties as pictures

## Context

A 1,536-value embedding printed as numbers tells a reader nothing. Drawn as colour it shows at a glance whether a vector is dense or sparse, whether two properties hold the same thing, and whether two nodes are near each other. The sample data proved the point: one database held embeddings with 16 of 1,536 values set, which a picture exposes immediately.

## Decision

- Stripe, inline by default: one column per dimension, readable at 16 pixels tall, inside a property row.
- Quilt, when expanded: the same values folded into a grid, so single dimensions can be hovered.
- Profile, for comparing: dimensions grouped into buckets and drawn as bars above and below zero, with two vectors overlaid.
- Health badges: sparse, all zero, not normalized, wrong dimension for the index.
- Hover reads out the dimension index and value. The raw array is one click away through Copy.
- Vectors are read-only in the inspector. Recomputing embeddings is out of scope.

## Consequences

- Both storage types are supported: `VECTOR<FLOAT32>(n)` and `LIST<FLOAT>`.
- Similarity is shown on Relate's rebounded cosine scale, where 1.0 is identical and 0.5 is orthogonal.
- 2026-12-11, built in M1 (issue #32): stripe, quilt, profile, type line, badges and Copy, for both storage types, with colours from the `--dv-*` role tokens. A 1,536-value stripe lays out and paints in about 2.6 ms in a debug build on macOS.
- 2026-12-12, the inspector (issue #31) draws a node's vector properties with the expanded value view: the type line, badges and stripe, the quilt on click, and Copy. A note says when two vector properties hold the same values (`vectors::identical_pairs`); the `vectors` fixture's `embedding` and `embeddingList` show it.
- 2026-12-12, the owner confirmed the rule for drawing a list as a vector (at least 8 items, all floats, no nulls), and the sparse and not-normalized badges with the 99th-percentile colour scale (issue #156).
