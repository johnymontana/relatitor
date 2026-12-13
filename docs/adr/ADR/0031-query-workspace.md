---
type: ADR
id: ADR-0031
number: 31
title: "Query workspace: one result at a time, guardrails on, styling from the start"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
IN_AREA:
  - "[[Area/query]]"
DEPENDS_ON:
  - "[[ADR/0006-read-only-by-default]]"
  - "[[ADR/0008-nvl-in-a-web-view]]"
---
# ADR-0031: Query workspace: one result at a time, guardrails on, styling from the start

## Context

The Query tab does the job Neo4j Browser does for a server. Design questions were whether results stack, which safety limits apply by default, and how much graph styling the first release carries.

## Decision

- One result at a time, with history, and the option to pin a result in its own tab.
- A result can be read as a graph, a table, a plan or raw JSON.
- A statement timeout, safe mode and a row limit are on by default and sit in the toolbar beside the session namespace.
- Explain shows the plan and the engine's notifications with their remedies, without running anything.
- Styling ships from the start: colour and caption per label, size by a property, colour by a property, relationship width and caption.

## Consequences

- An exploratory query cannot hang the app.
- Style settings are saved per database, with the label colour assignment (ADR-0017).
- 2026-12-11, the guardrails exist in the core (#5, PR #112; #7, PR #106). `RunOptions` carries the timeout, row limit, safe mode and namespace. The default guardrails in the app settings are 30 s, safe mode on and 1,000 rows. The design sets the timeout and safe mode but no row limit number; 1,000 was chosen in #7. The engine has no row limit: it produces every row and the app keeps the first ones, so the limit does not bound memory (ADR-0045). Safe mode is fixed when a store is opened, so changing it reopens the store for a read-only session.
- 2026-12-11, ADR-0048 amends this decision in part. The row limit is a display limit ("Show first N rows") and is never presented as protection. A statement timeout is always on, also with safe mode off; its length can change but it cannot be removed. Defaults are 30 s, safe mode on and 1,000 rows. Changing safe mode reopens the store, tells the user the snapshot was refreshed, and is refused while a statement runs.
- 2026-12-12, the Query tab is built in part (issue #23): the editor, Run, Explain, Profile and Stop, the Params panel with typed values, the guardrail and namespace pills, notices and a status line, with one result tab bar for Graph, Table, Plan and Raw. The four result views are drawn by #24, #25, #27 and #28; history is #29. A second statement while one runs is refused, not queued.
- 2026-12-12, history and pins are built (issue #29). Each statement that ends is kept per database in the settings store, newest first, capped at 500, and read back off the UI thread when the Query tab is made, so it survives a restart. The sidebar lists it with search and a Clear that asks first; a click loads the statement and its kept parameters into the editor and runs nothing. Parameter names are always kept; values only with the Settings switch "Keep parameter values in history", off by default. Pin moves the current rows, not a copy, into a tab beside the result tabs; a new statement leaves pins as they are, closing one frees its result, and at most five can be open. A pin reads as a table only; a plan from Explain cannot be pinned yet.
- 2026-12-12, the Query sidebar's labels, relationship types and saved statements are built (issue #34). A click on a label or type runs a bounded sample the core writes (`LIMIT 25`) under the tab's guardrails; Option-click inserts the name at the cursor. Counts are the catalog the Overview loads. Saved statements are kept per database in the settings store with their parameter values, each with its type, and survive a restart; a click loads one and runs nothing. Since a value can be a secret (ADR-0034), the name field says so.
- 2026-12-12, saving a query has a 'Keep parameter values' switch, on by default (owner decision, issue #156); with it off only the parameter names are stored and the query loads with them empty. The settings store records the choice on the SavedQuery node; no schema version change (#273).
- 2026-12-12, a sixth pin closes the oldest pin and says so in the notice line (owner decision, issue #156); pins are still not saved.
- 2026-12-12, the owner confirmed the history and pins as built: 500 history entries per database, a Clear that asks first, a pin that shows the table only, at most five pins, a click on a saved query or a history entry that loads and runs nothing, and a click on a label or relationship type that runs the bounded sample (issue #156).
- 2026-12-12, pinned tabs have a row of their own under the result tabs, with Pin still at the right of the result tab row. Each tab shows the pin icon and the time it was pinned and is never cut; its tooltip names it with the first line of its statement. Five pins fit on one line at 1280 by 800 with the sidebar and inspector open (issue #310).
- 2026-12-12, the owner decided for saved queries reusable across databases (#54): when safe mode refuses the EXPLAIN check of a saved query from another database, the app says it cannot check it and why, and lets the person run it. The library exports as versioned JSON, and also as a `.cypher` file (#324).
- 2026-12-12, in Relate 1.6.0 safe mode, the app's default, refuses even to plan an unbounded read: EXPLAIN MATCH (a:Person), (b:Company) RETURN a, b is rejected with SafeModeViolation. With a LIMIT, or with safe mode off, the plan and its notifications come back; planning a write is allowed. The Query tab's notice for a refused Explain says that a LIMIT is needed (#218).
- 2026-12-12, saved queries reusable across databases are built (issue #54). The Query sidebar has a Library section under Saved queries, one list for the whole app in the settings store (schema version 5), saved whole after each change. A saved statement is copied or moved into it and a library query copied into a database; a name the other list has is refused. Every library query is checked with `EXPLAIN` on the database showing before it runs, on a runner of its own under the tab's guardrails: a clean plan runs; a warning, such as an unknown label, or safe mode's refusal shows a card and runs only with Run anyway. Import reads at most 1 MiB of the versioned JSON, bounds and checks each query, renames a clash with ` (2)` and runs nothing.
- 2026-12-13, the Params panel has a Time kind (issue #351, provisional: one kind rather than Time and Local time). `09:30`, `09:30:15` and `09:30:15.250` bind as Relate's `LOCAL TIME`; with `Z` or an offset such as `+02:00` they bind as `ZONED TIME`, as `valueType` reports in Relate 1.6.0. A zone's name in brackets is refused, since a time of day has no date to fix its offset. A saved or history statement that holds a time loads with the Time kind.
