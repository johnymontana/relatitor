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
