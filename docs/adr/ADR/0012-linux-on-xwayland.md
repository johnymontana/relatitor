---
type: ADR
id: ADR-0012
number: 12
title: "Linux runs on X11 or XWayland for now"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 3
IN_AREA:
  - "[[Area/platform]]"
DEPENDS_ON:
  - "[[ADR/0008-nvl-in-a-web-view]]"
---
# ADR-0012: Linux runs on X11 or XWayland for now

## Context

The child web view approach needs WebKitGTK embedded in a window GPUI owns. That works on X11. Native Wayland cannot host it.

## Decision

The Linux build runs on X11 or XWayland. Native Wayland is not supported in the first releases.

## Consequences

- The Linux package sets the backend so that the app starts under XWayland on Wayland desktops.
- Native Wayland support waits for a different graph surface host.
