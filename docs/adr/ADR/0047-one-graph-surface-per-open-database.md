---
type: ADR
id: ADR-0047
number: 47
title: "One graph surface per open database"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
IN_AREA:
  - "[[Area/graph-surface]]"
DEPENDS_ON:
  - "[[ADR/0008-nvl-in-a-web-view]]"
  - "[[ADR/0009-rust-owns-the-graph]]"
---
# ADR-0047: One graph surface per open database

## Context

The graph surface is NVL in a web view (ADR-0008), and Rust owns the graph (ADR-0009). Several tabs of one database draw a graph: the Query result and the Overview schema graph. Several databases can be open at once. M0 built one surface in the shell, showing a sample graph. A web view is costly, so how many the app keeps decides memory use and what is kept when the user switches tab or database.

The owner decided on 2026-12-11, after M0.

## Decision

- Each open database has one graph surface, one web view.
- It is shown in whichever tab of that database needs a graph: the Query result or the Overview schema graph.
- Switching tab within a database reloads the graph for that tab from Rust's model (ADR-0009).
- Switching database keeps each database's surface, with its viewport and layout.
- Closing a database drops its surface.

Alternatives rejected:

- One surface per window. Every database switch would lose the viewport and layout.
- One surface per tab per database. Each is a full web view, and the Windows and Linux hosts would carry the same cost.

## Consequences

- Rust's model, not the page, holds each tab's graph, so a tab can always be redrawn on the shared surface.
- The number of web views grows with the number of open databases, not with the number of tabs.
- 2026-12-11, issue #130 built this in `crates/relatitor/src/shell/surfaces.rs`, over the core workspace of open databases (`relatitor_core::shell::Workspace`), which holds one graph model per graph tab. A database's surface is made the first time Overview or Query has nodes to show; changing tab sends that tab's model to the page; closing the database drops the surface. Checked on macOS with two fixtures, in both themes: a zoom on one database was still there after showing the other database and coming back, and Overview and Query each redrew from their own model on the shared surface. Selections and moved nodes the page reports are recorded in the model of the tab the surface shows, so a later reload keeps them. A reload redraws at the default zoom; it does not keep the viewport of the tab left.
- 2026-12-12, the Query result (issue #24) replaces the Query model only when a result's nodes or relationships differ; a result with the same elements keeps the model and the page, so the viewport and moved nodes stay. The graph tools act only while the surface holds the Query graph.
- 2026-12-12, the Overview now draws the schema graph (issue #19) on the same surface: its model is built in the core from the catalog and `db.schema.visualization()` and kept in the workspace as the Overview's graph, so switching between Overview and Query redraws each tab's own graph on the one surface. The graph tools act on it only while the surface holds the Overview's graph. No web view was added.
- 2026-12-12, the owner confirmed that opening a store that is already open activates the open one, so there is one session per store (issue #156).
- 2026-12-13, issue #165 keeps each tab's viewport across tab switches: the page reports its zoom and pan, the shell keeps the last one per tab (`relatitor_core::shell::Viewports`, in memory only), and a tab switch sends the tab's graph and then its viewport, which the page shows in place of the fit. Checked on macOS in both themes: a Query graph zoomed to 2.5 came back at 2.5 after showing the Overview. The layout runs again after the switch, so the nodes may not sit where they were. This replaces the 2026-12-11 note that a reload redraws at the default zoom.
- 2026-12-13, the Explore tab's Graph lens (issue #337) draws on the same surface: its sample is kept in the workspace as the Explore tab's graph, and the surface is made or reloaded for the Explore tab only while the Graph lens shows (`OpenDatabase::draws_graph`); the Table, Map and Time lenses draw no web view. No web view was added.
- 2026-12-13, issue #436 adds one bridge command, `focus` (bridge version 7): after a search hit's sample arrives on the Explore Graph lens, Rust asks the surface to centre the hit's node at zoom 1 in the place of the sample's fit, and of any viewport the tab kept, once; the page then reports that viewport and the tab keeps it. When the surface holds another tab's graph at that moment, the request waits until it holds the Explore graph. Checked on macOS in both themes on the `lens` fixture (1,000 sampled members plus the hit): Member 1999 was centred, captioned and drawn selected, and came back at the same zoom and pan after showing the Query tab.
- 2026-12-25, proposed ADR-0058 gives browser comparisons temporary surfaces. Each open database keeps its own surface shared by its ordinary tabs.
