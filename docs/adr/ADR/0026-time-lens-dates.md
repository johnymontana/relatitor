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
