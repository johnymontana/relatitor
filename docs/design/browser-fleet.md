# Browser Fleet

The [implementation tracker](https://github.com/johnymontana/relatitor/issues/752) follows [ADR-0058](../adr/ADR/0058-browser-fleet.md). The source build supports multiple JSON snapshots, existing OPFS stores and registered application workers. The [quickstart](../../web/quickstart.md) walks through standalone, embedded and local Chrome inspection. The sections below describe the design constraints. Check the [tested matrix](../../web/verification.md), [budgets](../../web/budgets.md) and [build inventory](../../web/packages.md) for current support. Public hosting, web store publication, cross-origin discovery, shared transactions and time travel are outside this implementation.

## Entry points and test gates

| Entry point | Who grants access | What to verify |
|---|---|---|
| Standalone viewer | The user chooses or drops files, or selects an existing copy or database in this origin. No ambient access to running applications. | [Multiple files](https://github.com/johnymontana/relatitor/issues/757) and [Query across](https://github.com/johnymontana/relatitor/issues/763). Compare the catalogues below, follow a match and close one source. |
| Embedded inspector | The developer enables registration in the host. The user reviews the app, origin and sources before connecting through a dedicated port. | [Mount and dispose](https://github.com/johnymontana/relatitor/issues/773) and [playground](https://github.com/johnymontana/relatitor/issues/774). Inspect memory, knowledge and conversation stores, commit a change in the host, then detach and keep using the app. |
| Chrome DevTools | The user connects the panel to the inspected document. Its development host must independently allow those registrations. Extension storage is separate from page storage. | [Tab isolation](https://github.com/johnymontana/relatitor/issues/775), [panel](https://github.com/johnymontana/relatitor/issues/776) and [timeline](https://github.com/johnymontana/relatitor/issues/779). Compare two sources, inspect a permitted trace, then navigate and confirm access has ended. |

Run [cross-surface checks](https://github.com/johnymontana/relatitor/issues/781) in both themes with keyboard navigation and named controls. Provide tables for graph selections and textual status alongside colour. Report an actual docked panel check separately from a test of its page.

## Sources and ownership

Fleet lists metadata only. Selecting a row previews known facts. Opening it or explicitly refreshing requests data. Show the source letter, storage kind, read mode, availability and observation time. Unknown counts remain unknown until measured.

| Source | Discovery and owner | Reading and lifetime | Refresh and failure |
|---|---|---|---|
| Dropped JSON `.rl` | User supplies a File. Relatitor owns a dedicated snapshot worker. | Check size before reading. Open a read-only in-memory snapshot until close. | Rerun against the same bytes. Choose a file again for newer data. Reject corrupt, oversized or unsupported inputs individually. |
| Kept `.rl` | List filenames in this origin's `relatitor/` directory. Relatitor owns the snapshot worker. | Read original bytes, close the storage handle and use the same snapshot path. The copy can outlive the page. | Reopen explicitly. A missing copy, quota failure or unavailable storage leaves file drops usable. |
| Named origin-private file system (OPFS) database | Inspect existing entries under this origin's `relate/<name>/`. Relatitor owns an isolated reader. | Revalidate identity and completeness. Require a read-only, non-creating snapshot. Release exclusive handles promptly. | Reopen for a fresh snapshot. If a safe open cannot be guaranteed, refuse. For a lock, offer Retry or host registration. |
| Registered memory or OPFS database | An authorized host lists its chosen registrations. The application owns each worker and database. | Only the owner executes allowed reads between transactions. Access lasts until detach, revoke, navigation or connection loss. | Request a new observation. Report busy, denied or disconnected separately. Require new consent after disconnect. |

**Locked store.** If the app holds `opfs://knowledge`, a second read-only open can still fail on an exclusive file handle. Never break the lock, initialize missing files or open for writing. The user can close the host's store and retry, or inspect via its registered worker. Do not silently substitute one route for the other.

**Persistence.** Only **Keep a copy in this browser** writes the original dropped bytes to OPFS. Serialize creation across tabs, refuse collisions and remove an incomplete new copy on failure. The origin includes the port. Clearing site data can remove copies. No automatic saving of live reads, parameters, captures, traces or grants. Copy and export require explicit actions and retain source and coverage information.

## Responsibilities

| Component | Owns |
|---|---|
| Rust core | Source and request identities, typed results, validity checks, scheduling policy, generated parameterized reads, coverage, comparison and graph models. Keep native filesystem discovery and threads out of the portable modules. |
| Rust GPUI [browser shell](../../crates/relatitor/src/browser.rs) | Active source, per-source workspace, tabs, selection, inspector, layout and validated bridge commands. |
| Browser adapters | File controls, text editing, OPFS access, worker pool, timers, port transfer and message validation. [Session](../../web/session.js) currently owns one [worker](../../web/worker.js) that serializes one snapshot's requests. The registry coordinates these sessions. |
| Graph page | Render Rust snapshots in NVL, acknowledge readiness and report scoped gestures and viewports. Rust can restore each view from its own state. |
| Host SDK | Registration, authorization, transaction boundaries, execution limits and optional diagnostics. Keep raw handles in the application. |

## Opening local sources

```text
File selection or explicit Open
    → reserve source identity and check budgets
    → start owned worker → validate snapshot
        success → load totals and sample → show this source's Overview
        failure → settle this entry, release resources, offer recovery
```

A source ID is opaque and unique within the workspace. Its generation identifies one open instance. Replacement, reset or reopening must use a fresh identity pair. Names, letters and locators are display or discovery data. Bind a graph element to **(source ID, generation, node or relationship, exact local ID)**. Apply the same rule to endpoints. Preserve 64-bit values through typed wire JSON or a lossless codec. Never round them through a JavaScript Number.

For example, drop the [fixture catalogues](https://github.com/johnymontana/relatitor/issues/754) as two files both named `books.rl`. Show **A · books.rl** and **B · books.rl**, including the letters in their accessible names. Selecting node 2 in A opens Earth. Selecting node 2 in B opens Mars (Planet). Linking books by ISBN can highlight a counterpart. Equal local IDs alone cannot.

Switching databases restores the active tab, editor text, parameters, latest successful result, Explore lens, selection and inspector. Share one ordinary graph surface among Overview, Query and Explore in each database. Save each tab's positions and viewport. Dismiss popups on switch. Route callbacks by owning surface, source generation and displayed run, even while another source has focus.

Closing drops that source's surface, queued work and references. Close owned sessions and release their workers. Detach borrowed sessions. Invalidate comparisons using the source. If active, focus the next database, then the previous if there is no next one. Last close returns to the start screen. Final page teardown closes all sessions.

## Attaching a live source

```text
Development host → register selected workers with explicit capabilities
User → review target and Connect
Inspector ↔ host → verify peer, origin, session and protocol version
    → bind dedicated channel → authorize selected registrations
    → expose read-only proxies in Fleet
```

Registration is development-only and disabled by default. Validate the intended window and exact origin before transferring a port. For DevTools, bind the extension route to the inspected tab, frame and document as well as the connection generation. Reject unknown methods, unapproved sources, mismatched versions, replays and oversized messages before dispatch. Never install a global query listener, evaluate Cypher as JavaScript or scan page objects. Same-origin scripts can share access to page data. Use trusted development pages only. An origin check cannot isolate hostile scripts already running in the app.

The host serializes inspection with app operations. A statement executed with `readOnly: true` can see pending writes on its own connection. Defer or reject reads during an open or failed transaction until commit or rollback. Require the owner to enforce single-statement read access and finite limits on every request and restore host settings on all exits. Refuse attachment if the owner cannot guarantee these boundaries. Never expose scripts, reset, arbitrary execution options or a raw database object.

| Missing capability | Inspector behavior |
|---|---|
| Schema facts or neighbor reads | Mark unavailable facts and limit inspection to returned elements. |
| Plan | Explain why the plan is unavailable. If a new Explain is allowed, request it explicitly and label it as a new observation. |
| Commit events | Show last observed time and manual refresh. With events, mark affected views stale and coalesce only opted-in refreshes of bounded reads. |
| Tracing | Show no timeline data. Require separate consent for bounded host diagnostics and again for sensitive details. Default metadata excludes statements, parameters, rows, raw errors and plans. |

## Query and compare

```text
Run → freeze statement, typed parameters and reviewed source generations
    → allocate run ID → enqueue a request per source
    → verify target and authority → owner executes a bounded read
    → verify reply against pending request → record outcome by source
    → show stacked or grouped results in reviewed order
```

A run ID identifies one execution across its targets. Each request ID identifies a single pending operation within its source generation and run. Validate the operation and consume a reply once. Reject obsolete, duplicate and withdrawn responses, including errors. A failed draft leaves the last successful result labelled with its original statement. Stop withdraws queued work and invalidates pending replies. Terminate an unresponsive worker only if Relatitor owns it.

For the two catalogues, run `MATCH (b:Book)-[r:SET_IN]->(p:Place) RETURN b, r, p ORDER BY p.name LIMIT 25`. Expect two rows in A and three in B. Adding `WHERE p.name = $name` before RETURN with the string parameter Mars gives one row each. Show elapsed time and coverage per source. Distinguish empty success, failure and truncation. The reads observe independent points in time.

Compare uses explicit field mappings. Show uncertain matches and all contributors. Side-by-side and linked panes use at most two temporary surfaces. Overlay and difference use one with a map from displayed elements back to each source record. Retain direction and conflicting values. Incomplete observations cannot establish deletion. Release comparison surfaces on exit or loss of an input. These views do not create a queryable [Compose database](graph-composition/design.md).

### Limits

- Preserve the [snapshot limits](../architecture.md#the-browser-dependency) of 32 MiB per input, 128 MiB logical graph and 16 MiB per expression. Overview samples at most 200 rows. Use safe mode and a 30 s statement timeout by default. Always enforce a finite timeout. Displaying 1,000 rows does not cap engine memory.
- Serialize per source and run at most three reads concurrently. Bound resident engines separately. Reserve aggregate input capacity before loading bytes. Queue fairly or tell the user which resource to release. Never evict active work silently.
- Budget transferred results, visible graphs, captures and trace buffers separately. Refuse oversized transfers or mark incomplete coverage and offer a narrower query. [Measure limits](https://github.com/johnymontana/relatitor/issues/780) before increasing concurrency. No per-engine limit bounds total page memory.

## Disconnect and reattach

```text
Revoke, detach, navigation or port loss
    → invalidate grant and generation → reject outstanding work
    → purge live data and dependent views → disconnect port
Fresh Connect → verify peer again → new grant and generation → new reads
```

If the host revokes B during a query across local A and live B, keep A's result and show a disconnected outcome for B. Drop B's data from graphs, tables, selections, comparisons, captures, traces and pending exports. Ignore a late success from B. Already exported files remain outside the inspector's control. Reconnecting a source called B cannot restore the old selection or permissions. The host keeps its handle and can continue writing.
