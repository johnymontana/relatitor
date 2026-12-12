---
type: ADR
id: ADR-0015
number: 15
title: "Fira Code for code and data, with ligatures on"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/brand]]"
DEPENDS_ON:
  - "[[ADR/0014-name-and-brand]]"
---
# ADR-0015: Fira Code for code and data, with ligatures on

## Context

Cypher, property keys, counts and identifiers need a monospaced face. Ligatures make arrows in Cypher patterns read as arrows.

## Decision

Fira Code is the monospaced font for the editor, property keys, counts and raw values. Ligatures are on.

## Consequences

- The font ships inside the app. It is licensed under the SIL Open Font License.
- Column alignment in tables relies on a monospaced face, so a fallback must also be monospaced.
- 2026-12-11, built in #9 (PR #110). Fira Code 6.2 (Regular, Medium, Bold) and Public Sans 2.001 (Regular, Medium, SemiBold, Bold) are embedded from `assets/fonts/` and registered at start (`crates/relatitor/src/typography.rs`). The mono face is drawn with `calt` and `liga` on, and its fallbacks are monospaced (Menlo, Consolas, DejaVu Sans Mono). Tests in `crates/relatitor/src/typography/tests.rs` check that text shapes with no system fonts, that `->` and the other arrows become ligatures, and that the fallbacks are monospaced families.
