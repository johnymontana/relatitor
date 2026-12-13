---
type: ADR
id: ADR-0026
number: 26
title: "Time lens: parse text dates for viewing, week start follows the system"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
IN_AREA:
  - "[[Area/time]]"
DEPENDS_ON:
  - "[[ADR/0020-lenses-from-types]]"
---
# ADR-0026: Time lens: parse text dates for viewing, week start follows the system

## Context

Relate can compare and group only real dates. Sample data held dates as text and years as integers. A calendar also needs a first day of the week.

## Decision

- Any `DATE` or `ZONED DATETIME` property can drive the Time lens. Counts per day, week, month or year are grouped in Cypher.
- Text dates and integer years are parsed for viewing and marked as inferred. Values that do not parse are listed.
- Converting text dates to real dates is offered as a write, through edit mode.
- The week starts on the day the system setting says.
- The calendar is the date picker wherever a date filter appears, and it shades each day by how much data it holds.

## Consequences

- An inferred date can be viewed but cannot be filtered in the engine until it is converted.
- Selecting days sets the same filter the Map lens shows as a brush.
- 2026-12-13, the Time lens's year heatmap and grains are built (issue #43): counts per year and per day are grouped in Cypher by the filter compiler, and weeks and months are regrouped from the days in the core, so a week starts on the system's day and not on the ISO Monday that `date.truncate('week')` gives. On macOS the week start is read from the current calendar's `firstWeekday`; on Windows and Linux the lens starts weeks on Monday until how to read the setting there is decided. The day of a zoned date-time is its day on its own clock. Selecting days sets the shared date filter; text dates are not offered yet.
