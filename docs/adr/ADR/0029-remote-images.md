---
type: ADR
id: ADR-0029
number: 29
title: "Remote images are off by default"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 5
IN_AREA:
  - "[[Area/lenses]]"
DEPENDS_ON:
  - "[[ADR/0020-lenses-from-types]]"
---
# ADR-0029: Remote images are off by default

## Context

Some properties hold image links. Loading them tells a remote server what the user is looking at.

## Decision

Remote images are off by default. They are switched on per database. Loaded images are cached on the device.

## Consequences

- With the switch off, an image link is drawn as a link.
- The cache needs a size limit and a way to clear it.
