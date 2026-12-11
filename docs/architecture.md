# Architecture

A Rust workspace with the interface in GPUI and everything else in a core crate that has no UI dependency. The core talks to Relate in process. Decisions are in `docs/adr/`. This page shows how they fit together.

## Scopes

| Scope | What | Where |
|---|---|---|
| Fleet | Every Relate database the app knows about on this device | Home, Compare, Query across |
| Database | One store, opened read-only by default | Overview, Query, Ask, Explore, Ontology, Schema, Operate |
| Element | One node, relationship or type | The inspector |

## Layers

### Interface: `crates/relatitor` (GPUI)

| Part | Does |
|---|---|
| Shell | Window, rail, tabs, command palette, docked panels |
| Editors and tables | Cypher editor with highlighting, virtualized result table, YAML editor |
| Inspector | Property rows, vector pictures drawn natively |
| Lenses | Map, Time, Vectors and Reader, drawn natively |
| Graph surface | NVL in a web view inside the GPUI window (ADR-0008) |

### Core: `crates/relatitor-core` (no UI dependency, ADR-0004)

| Service | Does |
|---|---|
| Fleet registry | Watched folders, metadata cache, lock and serve status |
| Sessions | Read-only snapshot, live follow, writer lease, timeouts |
| Edit staging | Pending changes to parameterized Cypher, one transaction |
| Ontology service | Get, validate, save, drift against data |
| Ask service | Context builder, generate, EXPLAIN, repair loop |
| Fan-out | One query to many stores, results stacked |
| Type profiler | Finds points, dates, vectors, image links, text that reads as a date, and the document shape |
| Filter compiler | Area, time and text filters to one parameterized statement |
| Projection | Principal components over a label's vectors, cached per property |

### Engine

| Target | Engine |
|---|---|
| Desktop | The Relate Rust crate, embedded. No subprocess, no server (ADR-0005) |
| Web | Relate compiled to WebAssembly, with OPFS storage in a worker (ADR-0013) |
| Remote | Connect to a store another process is serving over HTTP or Bolt, offered when a store is locked by its writer (ADR-0038) |

### Outside the app

| Service | Use |
|---|---|
| Anthropic or OpenAI | Ask, ontology drafting, search by meaning. Key in the system keychain (ADR-0034) |
| Neo4j and Aura | Pull and push over the HTTP Query API |
| Extensions | Installed `relate run` packages |

## The graph surface

The graph is drawn by NVL in a web view. Everything else is drawn by GPUI.

| Platform | Host | State |
|---|---|---|
| macOS | WKWebView created with wry, hosted in GPUI's `NativeView` | Validated by the spike |
| Windows | Child WebView2 positioned from GPUI layout | Designed, not yet run |
| Linux | Child WebKitGTK view, X11 or XWayland only | Not built |
| Web | NVL as a DOM element over GPUI's canvas | Not tested |

Rules:

- **Rust owns the graph** (ADR-0009). The page is a view. Rust sends snapshots and commands over a typed bridge. A gesture that would change data is a proposal that Rust validates and stages.
- **Commands queue until the page is ready.** Every script is wrapped, so a failure in the page comes back to Rust as an error.
- **Keyboard** (ADR-0010). While the page has focus it sees plain keys first and GPUI bindings also fire. Plain-key bindings are scoped to GPUI focus. Command shortcuts stay with GPUI.
- **Popups** (ADR-0011). Native GPUI popups on macOS. In-page popups on Windows and Linux, where the child view draws above everything GPUI draws.

The prototype and its self-test are in `spikes/nvl-gpui-desktop`. Its README lists what was checked and what was not.

## From question to valid Cypher (ADR-0032)

1. **Load context.** The ontology if one is stored, otherwise the inferred schema, plus the index catalog.
2. **Generate.** The chosen model drafts one parameterized statement.
3. **Plan, do not run.** `EXPLAIN` returns errors and notifications with remedies.
4. **Repair.** Feed the engine's response back. Stop after four attempts.
5. **Classify.** Read or write. A write stops and asks the user.
6. **Run.** Read-only session, timeout, row limit.
7. **Show.** Rows, the final Cypher and the full trace.

## What Relate's design asks of the app

| Fact about Relate | What the app does |
|---|---|
| One writer per database. A `.rl` file cannot be read while its writer has it open | Edit mode takes and releases the lease cleanly and shows when another process holds it |
| Ontology procedures are a preview feature, switched on at open | The app opts in for its own sessions |
| Vector indexes are exact scans | Find similar shows progress on large labels |
| No polygon predicate, only `point.withinBBox` and `point.distance` | A polygon search sends its bounding box to the engine and tests points in Rust |
| Dates filter only when they are dates | The app spots dates kept as text and offers a conversion through edit mode |
| In the browser: JSON snapshots, one thread, OPFS only in a worker | Large Parquet stores are a desktop job |

## Not yet confirmed

- How the Relate crate is consumed from Rust and which of its API is stable. The first engine issue in M0 settles this.
- A GPUI popover drawn over the web view on macOS.
- The Windows, Linux and web graph surface hosts.
- The binary format for basemap tiers.
