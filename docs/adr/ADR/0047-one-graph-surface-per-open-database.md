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
