---
type: ADR
id: ADR-0018
number: 18
title: "One-hue scale for amounts, cyan to amber for vectors, and status colours"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
IN_AREA:
  - "[[Area/colour]]"
DEPENDS_ON:
  - "[[ADR/0016-dark-and-light-themes]]"
  - "[[ADR/0017-label-palette]]"
---
# ADR-0018: One-hue scale for amounts, cyan to amber for vectors, and status colours

## Context

Calendars and shaded regions need a scale for amounts. Vector pictures need a scale with a middle. Findings and deletes need colours the brand's ten do not include. Yellow on Light Gray measures 1.03 to 1, so the yellow selection ring disappears in the light theme.

## Decision

- Amounts use one hue, pale to strong, in Baltic cyan. The strong end is the one furthest from the canvas, so the scale reverses between themes. Dark: `#0f617d #1488a2 #41b7c7 #8FE3E8`. Light: `#bde7ef #73c6d9 #239abc #064163`.
- Vector values use two arms around the canvas colour: cyan for negative, amber for positive. Dark: `#075378 #1794b5 #8FE3E8` and `#80421a #ca7322 #f8bf6c` around `#0B212E`. Light: `#73c6d9 #0f86ad #002B43` and `#ebb16c #cf6f19 #7c350e` around `#F1EBDD`.
- Warning is `#f1ba4b` in dark and `#8b5502` in light. Danger is `#fd736d` in dark and `#b7191c` in light.
- Selection in dark is a yellow ring. Selection in light is a Baltic Darkest ring over a yellow band. The selection ring is the only yellow in a view.
- Confirmed, note, warning and danger always come with an icon or a word.

## Consequences

- An earlier draft ran vector values from cyan to green. Both are cool colours and the middle did not read as nothing, so the positive arm became amber.
- Measured contrast against the canvas: warning 9.3 dark and 5.5 light, danger 6.2 dark and 5.9 light.
- 2026-12-12, checked by hand on macOS on a query result (issue #24): a selected node draws a yellow ring in dark, and a dark ring over a yellow band in light.
- 2026-12-12, reviewed in both themes on every M1 screen (issue #39): status notices (safe mode, read-only, timeout, the settings-store notice) and the Safe mode off pill each carry an icon and words; the selected node keeps the ring described above in both themes.
- 2026-12-12, the owner confirmed that yellow means selected everywhere, on the graph and off it: the wash on selected rows, the editor selection and the highlighted plan operator stay as built (issue #156, #219 closed).
- 2026-12-13, the Time lens's year heatmap shades days in four bands of the amounts scale, `h1` to `h4`, with `h0` for a day with none, and draws the selected days with the selection ring and its halo (issue #43); a test checks that each band is further from the canvas than the one before, in both themes.
