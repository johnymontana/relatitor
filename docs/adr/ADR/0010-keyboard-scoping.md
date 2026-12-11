---
type: ADR
id: ADR-0010
number: 10
title: "Scope plain-key bindings to GPUI focus"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/graph-surface]]"
DEPENDS_ON:
  - "[[ADR/0008-nvl-in-a-web-view]]"
---
# ADR-0010: Scope plain-key bindings to GPUI focus

## Context

The real-input pass on macOS showed that while the graph page has focus, the page sees a plain key first and GPUI key bindings then fire as well. Backspace typed in the page triggered a GPUI delete binding. Command shortcuts go to GPUI, and the page sees only the modifier.

## Decision

GPUI bindings for plain keys are scoped to GPUI focus contexts, so they do not fire while the graph page has the keyboard. Command shortcuts stay global. Text entry inside the page gets its own handling for copy, paste and undo.

## Consequences

- A destructive plain-key action can never be triggered by typing in the page.
- In-page text fields need a check for copy, paste, undo and input methods before the inline editor ships on any platform that uses one.
