---
type: ADR
id: ADR-0009
number: 9
title: "Rust owns the graph and the page is a view"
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
# ADR-0009: Rust owns the graph and the page is a view

## Context

With the graph drawn in a web page, state could live in the page, in Rust, or in both. Two owners would disagree after an edit, a failed validation or a page reload.

## Decision

Rust holds the graph data. It sends snapshots and commands to the page over a typed bridge. The page reports gestures. A gesture that would change data, such as a drawn relationship, is a proposal: Rust validates it and stages it before the page shows it as real. Commands sent before the page reports ready are queued. Every script is wrapped so that a failure in the page comes back to Rust as an error message.

## Consequences

- The page can be reloaded or replaced without losing data. Rust re-sends the snapshot.
- All editing rules live in the core, in one language.
- The bridge message set is an internal API and is versioned with the app.
- 2026-12-11, built in #13 (PR #114) and #14 (PR #116). `relatitor_core::graph::GraphModel` holds the graph and the selection. Each change goes to the model first and returns the command that shows it. The messages are in `relatitor_core::graph::bridge` and are mirrored in `crates/relatitor/web/src/bridge.ts`. `BRIDGE_VERSION` is 2; the page reports its version at ready, and a page of another version is refused. `crates/relatitor/tests/bridge_schema.rs` and `npm test` check that both sides agree. When the page reloads, Rust resends the theme, style, layout, mode and a full snapshot, then the queued commands. Element ids travel as text. A drawn relationship arrives as a proposal (`drawEnded`); staging it is edit-mode work.
- 2026-12-12, `BRIDGE_VERSION` is 3 (issue #24): `zoomBy` multiplies the page's current scale, since zooming in and out must start from the user's own wheel zoom, which Rust does not track. The Query result's graph lives in the core workspace; the legend, the search and other views set the inspector's selection, and the Graph view sends it to the page before the next frame (`relatitor_core::graph::result_view::mirror`), so the page is never the source of selection.
- 2026-12-12, `BRIDGE_VERSION` is 5 (issue #33). `hover` carries `at`, where the pointer met the element in the page's CSS pixels, so the app can draw the tip there, and `relayout` asks the page to let every node go and lay the graph out again. What the Query graph shows after expanding, removing from the view and hiding labels is worked out in Rust (`relatitor_core::graph::explore`) from the last result and the exploration, and reaches the page as the smallest `addElements` and `removeElements`; the page never decides what is in view.
- 2026-12-12, hidden labels are kept across results for as long as the database is open; expansions, removals and pins still start afresh on a different result (owner decision, issue #156). Nothing is saved.
- 2026-12-12, the owner confirmed the limits of exploring a result: one expand reads at most 100 neighbours, and the app asks before a view would pass 1,000 nodes (issue #156).
