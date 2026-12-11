---
type: ADR
id: ADR-0027
number: 27
title: "Vectors lens: principal components first, sampling above 20,000 points"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 5
IN_AREA:
  - "[[Area/vectors]]"
DEPENDS_ON:
  - "[[ADR/0019-vectors-as-pictures]]"
  - "[[ADR/0020-lenses-from-types]]"
---
# ADR-0027: Vectors lens: principal components first, sampling above 20,000 points

## Context

A two-dimensional plot of a label's embeddings shows whether similar things sit together. The projection method and the size limit both shape the feature.

## Decision

- The projection is principal components, computed in the core and cached per property. UMAP comes later as a slower option.
- Above 20,000 points the lens plots a sample and says so.
- Nearest neighbours are always computed on the full vectors through the vector index, never on the plot.
- The lens states how much variance the two dimensions keep.
- Points are coloured by a property using the first five label colours plus Other.

## Consequences

- Relate's vector indexes are exact scans, so finding similar nodes costs time in proportion to the number of indexed vectors and needs a progress state on large labels.
- Positions are a rough guide. The interface says so wherever the plot is shown.
