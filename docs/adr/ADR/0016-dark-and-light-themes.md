---
type: ADR
id: ADR-0016
number: 16
title: "Ship dark and light themes from the first release"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/theme]]"
DEPENDS_ON:
  - "[[ADR/0014-name-and-brand]]"
---
# ADR-0016: Ship dark and light themes from the first release

## Context

The recommendation was dark only at first, to halve the design work. The owner chose both from the start.

## Decision

Relatitor ships a dark and a light theme in the first release. It follows the system setting, with a manual switch (Auto, Dark, Light).

- Components use semantic role tokens only: canvas, panel, text, muted text, accent, confirmed, note, warning, danger, selection, lines, chrome. No component names a brand colour directly.
- Dark: Baltic Darkest surfaces, Light Gray text, Baltic Light accent, Forest Light for confirmed.
- Light: Light Gray and Cream surfaces, Black text, Baltic Mid accent, Forest for confirmed.

The token values are in `docs/design/tokens.md`.

## Consequences

- Every screen is checked in both themes before it is done.
- Anything drawn on a canvas, including the map, vector pictures and the graph page, reads its colours from the tokens and repaints when the theme changes.
- Measured text contrast against the canvas is 15.7 to 1 in dark and 16.2 to 1 in light.
