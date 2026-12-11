---
type: ADR
id: ADR-0025
number: 25
title: "Treat a place that matches a basemap outline as an area"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 5
IN_AREA:
  - "[[Area/map]]"
DEPENDS_ON:
  - "[[ADR/0021-natural-earth-basemap]]"
  - "[[ADR/0024-dots-shading-and-lines]]"
---
# ADR-0025: Treat a place that matches a basemap outline as an area

## Context

In one sample database 424 of 600 located places are administrative areas stored as a single point. Seventy-seven books are set in "United States", whose point is the middle of Kansas, so lines from 50 birthplaces converge on a field.

## Decision

When a place matches a basemap outline by name, the app shades or outlines that area instead of drawing a dot, and lines end at its label. Places with no match stay dots.

## Consequences

- The app matches place names to Natural Earth names. The match is a view-time aid and never changes the data.
- Matching needs rules for alternate names and for names shared by a country and a city. Those are designed with the feature.
- A wrong match must be easy to see and to switch off for a place.
