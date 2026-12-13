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
- 2026-12-13, the Time lens's gaps, all-months chart and weekday counts are built (issue #45): counts per month over the whole range are grouped in Cypher like the years and days. A period is thin by a provisional rule in the core: a month holding less than a quarter of the median month with data is thin, and a run of thin months that touches neither end of the range is shown as a gap when the median of up to three months on each side holds at least four times the run's busiest month. Counts by weekday are over the year in view, added up from its day counts, in the order of the system's week start.
- 2026-12-13, the date picker is built (issue #44): one month grid, shaded by the same day counts and bands as the year heatmap, with Day, Week, Month and Range modes and full keyboard use, weeks from the system's week start. It is the filter bar's date control on every lens and the Time lens's right panel, and the half-open range it sets is the shared date filter, so the same chip shows on every lens.
