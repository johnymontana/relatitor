---
type: ADR
id: ADR-0011
number: 11
title: "Native popups over the graph on macOS, in-page popups on Windows and Linux"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 3
IN_AREA:
  - "[[Area/graph-surface]]"
DEPENDS_ON:
  - "[[ADR/0008-nvl-in-a-web-view]]"
  - "[[ADR/0010-keyboard-scoping]]"
---
# ADR-0011: Native popups over the graph on macOS, in-page popups on Windows and Linux

## Context

On Windows and Linux the graph is a child web view that draws above everything GPUI draws, so no GPUI menu, popover or tooltip can overlap it. On macOS the web view is hosted in `NativeView` and GPUI controls its position and clipping. The recommendation was in-page popups everywhere, for one implementation. The owner chose native popups where they are possible.

## Decision

Context menus, tooltips and the inline property editor over the graph are native GPUI elements on macOS and in-page elements on Windows and Linux.

## Consequences

- Each menu and the inline editor is built twice and must be kept in step.
- The prototype has not drawn a GPUI popover over the web view. A short spike must confirm that before the inline editor is built on macOS. If it fails, a new ADR supersedes this one with in-page popups everywhere.
