---
type: ADR
id: ADR-0030
number: 30
title: "Source reader: match names in the text and detect the document shape"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 5
IN_AREA:
  - "[[Area/lenses]]"
DEPENDS_ON:
  - "[[ADR/0020-lenses-from-types]]"
  - "[[ADR/0036-staged-editing]]"
---
# ADR-0030: Source reader: match names in the text and detect the document shape

## Context

Graphs built from documents share a shape: a document, chunks joined in a chain, and entities linked to the chunks they came from. Reading a chunk beside what was extracted from it is how extraction mistakes are found.

## Decision

- The Reader lens appears when the profiler detects the document shape. A user can correct or declare the mapping per database.
- Highlights come from matching entity names in the chunk text. Entities with no match are listed separately.
- Corrections made in the reader go through the same staged edits as the canvas.

## Consequences

- Name matching misses paraphrases. The separate list keeps those entities visible.
- The reader ships after editing (ADR-0042), so corrections have somewhere to go.
