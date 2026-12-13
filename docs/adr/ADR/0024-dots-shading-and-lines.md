---
type: ADR
id: ADR-0024
number: 24
title: "Dots first, region shading as a toggle, lines between places"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
  - 5
IN_AREA:
  - "[[Area/map]]"
DEPENDS_ON:
  - "[[ADR/0021-natural-earth-basemap]]"
  - "[[ADR/0023-area-search]]"
---
# ADR-0024: Dots first, region shading as a toggle, lines between places

## Context

The owner asked for dots plus optional shading by region, and for relationships between places drawn as lines from the first map release.

## Decision

- Places are drawn as dots, sized by count.
- A toggle shades each country or state by the number of points inside it. Dots hide while shading is on. Shading uses the one-hue scale in fixed bands, since one country would otherwise swallow the scale.
- Relationships between places are drawn as lines. Each line bends the same way, so direction reads without arrowheads. Lines use the first label colour, with the two ends in the first and second.

## Consequences

- Lines ship with the first Map lens. Region shading ships later (ADR-0042).
- In the sample data 261 of 3,965 places fell in no country outline, so shading needs a near-miss rule such as the nearest outline within a few kilometres. The rule is not yet written.
- 2026-12-13, dots are built (issue #49): one dot per place in the label's colour slot, sized on a square-root scale of its degree or of a numeric property the user picks, between 3 and 14 px in radius, with a ring in the ground colour, largest first so small dots stay on top, and a three-step size legend. Lines between places (#51) and region shading are not built yet.
- 2026-12-13, lines between places are built (issue #51): the user picks a path the schema has (direct, or through up to two other labels); each pair of places it joins is one quadratic curve whose control point sits a fifth of the chord to the right of the way from start to end, so every line bends the same way and a reverse pair bows to the other side; width follows the pair's path count on a square-root scale from 1 to 6 px. Lines are in label slot 0, drawn under the dots, with starts marked in slot 0 and ends in slot 1 over the dots (provisional against the design review's item 38, issue #324). At most 500 pairs are drawn, the most paths first, and the cap is stated when it applies.
- 2026-12-13, decided by the owner (issue #324, items 38 and 49): map dots take their label's own colour slot, and lines and their start and end markers the first and second colours, as built; the earlier line's 'provisional' no longer holds.
