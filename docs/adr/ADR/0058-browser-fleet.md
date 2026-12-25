---
type: ADR
id: ADR-0058
number: 58
title: "Read-only browser Fleet and temporary comparison surfaces"
status: proposed
date:
  __type: date
  value: 2026-12-25
phases:
  - 4
  - 5
IN_AREA:
  - "[[Area/web]]"
  - "[[Area/fleet]]"
  - "[[Area/graph-surface]]"
DEPENDS_ON:
  - "[[ADR/0013-web-viewer-first]]"
  - "[[ADR/0047-one-graph-surface-per-open-database]]"
  - "[[ADR/0004-ui-and-core-crates]]"
  - "[[ADR/0006-read-only-by-default]]"
  - "[[ADR/0009-rust-owns-the-graph]]"
  - "[[ADR/0039-across-databases]]"
  - "[[ADR/0048-guardrails-after-m0]]"
---
# ADR-0058: Read-only browser Fleet and temporary comparison surfaces

## Context

The browser viewer (#89, #90) opens one snapshot. A developer comparing two extractions or inspecting an application's active graph needs to keep the sources distinct, even when filenames and element IDs coincide. A live application may already hold exclusive access to its browser storage.

This proposal amends only the desktop-only Fleet restriction in ADR-0013 and the ownership and lifetime of extra browser comparison surfaces in ADR-0047. Both decisions remain accepted. Ordinary database tabs still share one graph surface per open database.

## Decision

- Allow read-only discovery, inspection, Query across and Compare in the browser. Listing opens no database. Relatitor owns its local snapshot workers. A development host explicitly registers live sources and retains ownership of their handles and transactions. It authorizes and enforces each read. Detach ends access without closing the host database.
- Use the same Rust source, result, selection and graph models in the standalone viewer, embedded inspector and Chrome DevTools panel. Scope every element to its source and generation. Match records across results only through an explicit comparison rule. Query across still reports independent outcomes under ADR-0039.
- A comparison owns temporary renderers only for its visible graph views, at most two for a pair of panes or one for an overlay or difference. They read bounded results held in Rust. Release them when leaving that view or losing an input. They never replace the ordinary tabs' graphs or keep a source open.

## Consequences

- The browser gains no writer lease, editing, maintenance, import, sync, model access or server. The overlay cannot be queried as a database. Desktop Compose (#739, proposed ADR-0057) is a separate operation.
- The viewer must bound resident engines, reads, results and renderers separately. Source identity must survive worker and graph messages. Revocation invalidates derived views as well as the source.
- The [browser Fleet design](../../design/browser-fleet.md) specifies [standalone, embedded and DevTools journeys and test gates](../../design/browser-fleet.md#entry-points-and-test-gates), including failures and reattachment. [#752](https://github.com/johnymontana/relatitor/issues/752) tracks implementation.
