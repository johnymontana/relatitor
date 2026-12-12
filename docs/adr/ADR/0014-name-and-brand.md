---
type: ADR
id: ADR-0014
number: 14
title: "The name is Relatitor and it wears the Relate brand"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/brand]]"
---
# ADR-0014: The name is Relatitor and it wears the Relate brand

## Context

The tool is a companion to Relate. Relate has a brand identity: ten colours, a logo, an icon and a mascot.

## Decision

The name is Relatitor, and it is final. The interface uses the Relate brand identity:

- Interface chrome draws on the ten brand colours through role tokens (ADR-0016).
- Interface text is Public Sans. Code and data are Fira Code (ADR-0015).
- The mascot appears only as the 2D artwork. The logo is never recoloured.
- The supplied logo is white, so it sits on a dark band in both themes.

## Consequences

- Colours beyond the ten are allowed only for data and states (ADR-0017, ADR-0018).
- Brand asset files are not committed to the public repository until their owner confirms they may be published.
- 2026-12-11, ADR-0044 settled which brand files are committed: the white logo and the app icon files in `assets/brand/`. Every other brand kit file, including the mascot, stays out of the repository. This narrows the consequence above.
- 2026-12-11, the published design brief embeds the mascot as inline SVG, by the owner's approval of publishing the brief. The app never uses it (ADR-0044).
