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
| Settings | App settings and per-database preferences in the platform config folder. API keys go to the system keychain through `Secrets` (ADR-0034) |

### Engine

| Target | Engine |
|---|---|
| Desktop | The Relate Rust crate, embedded. No subprocess, no server (ADR-0005) |
| Web | Relate compiled to WebAssembly, with OPFS storage in a worker (ADR-0013) |
| Remote | Connect to a store another process is serving over HTTP or Bolt, offered when a store is locked by its writer (ADR-0038) |

#### The desktop dependency

Confirmed by the engine spike (issue #3). `crates/relatitor-core/tests/engine_spike.rs` proves each entry point below against stores it builds in a temporary directory.

| | |
|---|---|
| Crate | `relate` from crates.io, pinned `=1.6.0` in `crates/relatitor-core/Cargo.toml`. It is the engine's embedding facade. Source: github.com/relatedb/relate |
| Second crate | `relate-storage`, pinned `=1.6.0`, only for the cold metadata read. The facade does not re-export it. Both pins move together |
| Licence | Apache-2.0, both crates |
| Minimum Rust | 1.99 (`rust-version`). Builds and tests with our 1.100.1 alongside gpui 0.3.0 |
| Features | Default `parquet` (Parquet snapshots), which we use. `rkyv-codec`, `vortex-store` (experimental codecs) and `research` stay off |
| UI crates | None. `tests/no_ui_dependencies.rs` passes with the engine in the tree |
| Version in the app | `relatitor_core::engine::ENGINE_VERSION`. The crate has no public version constant, so a test keeps ours equal to what `Cargo.lock` resolves |
| Third crate | `relate-model`, pinned `=1.6.0`, only for the vector coordinate types inside `relate::Value`, which the facade does not re-export. It moves with the other two. `chrono` is read for the date and time types inside `relate::Value`; the engine already depends on it |

Results reach the rest of the app through `relatitor_core::result` (issue #6): `Value`, `ResultSet`, `Notification` and `Plan`, which do not depend on the engine crate, so the web engine can produce them too. `relatitor_core::engine::convert` is the one module that reads the engine's result types. A plain run, `EXPLAIN` and `PROFILE` all convert through `convert::result_set`, which also applies the app's row limit. Column types come from the engine, which names them from the first row, so an empty result keeps its columns with every type `ANY`.

Pinning to an exact version means an engine upgrade is its own pull request, as for gpui (ADR-0003). The engine version decides which store formats the app can read.

API entry points:

| Need | Entry point |
|---|---|
| Open a directory store | `Database::open(path)` writable, `Database::open_read_only(path)` |
| Open a `.rl` file | The same calls. A path ending in `.rl` is a single-file bundle. A bundle opens read-only only while no writer holds it |
| Open in memory | `Database::open(":memory:")` |
| Read-only snapshot (ADR-0006) | `Database::open_read_only`, or `OpenOptions::with_mode(OpenMode::ReadOnly)`. Writes and checkpoints are refused. A missing store is not created |
| Live (`--read-only=live`) | `OpenOptions::with_mode(OpenMode::Follow)`: read-only, tails the writer's WAL. Directory stores only. `OpenMode::Ephemeral` loads a copy and releases the source |
| Writer lease (edit mode) | `OpenMode::Writable`, the default. `Database::promote` and `demote` move a follower to and from the lease |
| Options | `Database::open_with(uri, OpenOptions)`: preview features, safe mode, memory and traversal limits, WAL directory, snapshot codec |
| Session | `Database::connect()` or `connect_typed(Namespace)` returns a `Connection`. `Connection::set_access_mode(AccessMode::Read)` refuses writes per connection. `set_statement_timeout` bounds a statement. `begin`, `commit`, `rollback` for explicit transactions |
| Parameterized statement | `Connection::query_with_params(cypher, BTreeMap<String, Value>)`. `query_with_params_cancellable` takes a `CancelToken` |
| Result | `QueryResult`: `header.columns`, `header.column_types` (one of 18 type names per column, from the first row), `header.query_type` (read, write, read-write, schema), `rows: Vec<Vec<Value>>`, `stats`, `bookmark` |
| `EXPLAIN` with notifications | Run `EXPLAIN …` through `query`. `QueryResult::plan_root()` is the plan tree and `notifications()` the notifications, each with code, severity, title and remedy. Nothing executes, so it also plans writes on a read-only store |
| Wire envelope | `query_result_to_wire`, `plan_wire_json`, `query_stats_to_wire`: the JSON shapes the CLI's `--mode envelope` prints |
| Store metadata without opening (`relate info`) | `relate_storage::store_info_uri(path)` returns `StoreInfo`: layout (directory or `.rl` with superblock version), total bytes, WAL segments past the checkpoint, and for Parquet stores the manifest (format version, per-part row counts, indexes, constraints, checkpoint LSN). No lock, works beside a live writer |
| Ontology preview (ADR-0035) | `OpenOptions { preview: PreviewFeatures::none().with_feature(PreviewFeature::Ontology), .. }`. Without it the `system_ontologies` namespace and `db.ontology.*` are hidden |
| Copy and convert | `Database::clone(source, dest, CloneOptions)`, with `to_snapshot_format` to convert |

#### Sessions

`relatitor_core::session` (issue #5) is the one way the rest of the app opens a store and runs Cypher. Nothing above it names an engine type.

| | |
|---|---|
| `Engine`, `EngineSession` | Traits in `relatitor_core::engine`. `describe` reads a store cold, `open` returns an `EngineSession` that runs and plans statements. `RelateEngine` is the desktop implementation; the web build supplies its own (ADR-0013) |
| `Store` | Location (path or memory), form (directory, `.rl`, memory, Markdown vault), snapshot format, the Parquet manifest's format version, the `.rl` superblock version and the engine version. Read with `relate_storage::store_info_uri`, without a lock |
| `SessionKind` | `Snapshot` (the default), `Live` (directory stores only) and `Writer`. `Session::open` refuses `Writer`; edit mode will open it (ADR-0006) |
| `run(statement, params, options)` | `RunOptions` carries timeout, row limit, safe mode and namespace. Values travel only as `Params` |
| `explain(statement, params)` | `Connection::classify`: plan, notifications and read or write, nothing run, writes planned on a read-only store |
| Threads | Each session has its own thread. `run` and `explain` return a `Pending` at once, to poll, wait on or cancel. Dropping the session cancels its running statement, refuses queued ones and releases the store before `drop` returns |
| Ontology preview | On for the app's sessions (ADR-0035) |

What the engine offers for each guardrail, as of Relate 1.6.0:

| Guardrail | Engine | What the session does |
|---|---|---|
| Timeout | `Connection::set_statement_timeout`, a typed `TimedOut` error | Sets it per statement |
| Cancel | `query_with_params_cancellable` with a `CancelToken`. Checked while rows are produced and in long loops; the connection stays usable | Passes `Pending::cancel` on to the engine's token. A statement still queued never starts |
| Row limit | None | The engine produces every row; `convert::result_set` keeps the limit and records the total. Memory is not bounded by the limit |
| Safe mode | `OpenOptions::safe_mode`, fixed at open | When a statement asks for the other setting, a read-only session on disk opens the store again (for a snapshot, a newer snapshot). A store in memory and a writer refuse the change |
| Namespace | `Connection::set_namespace` between statements | Sets it per statement |
| Read-only | A read-only open refuses writes | Also sets `AccessMode::Read`, so a write is refused before any work |

Errors are `SessionError`: locked by a writer, store format newer than the engine (naming both versions), not found, timed out, cancelled, rejected statement (read-only, safe mode or invalid, with the engine's status code), I/O, unsupported and engine failures. Locked, timed out, cancelled and I/O are typed in the engine. A store too new, a missing store and a safe-mode refusal are known only from the engine's message, so `engine::embedded` matches the text and its tests pin the wording.

#### Gaps between the Rust API and the CLI

| Gap | Affected issues |
|---|---|
| `relate import` (CSV and Parquet) lives in `relate-import`, which is not published. The app cannot embed it | #85 |
| `relate serve` (HTTP, Bolt, MCP) lives in unpublished crates. Serving a store from the app needs the CLI or a new decision | #55 |
| `relate pull` and `push` (Neo4j and Aura) are CLI only | #86 |
| `relate run` and `relate extension` are CLI only | #87 |
| `relate upgrade --check` and `relate skill check` are CLI only. The engine version itself is covered by `ENGINE_VERSION` | #88 |
| `--max-rows` is a CLI session flag, not an engine option. The app limits rows itself. `--timeout` maps to `set_statement_timeout`, `--safe` to `OpenOptions::safe_mode`, which is fixed at open, so changing it reopens the store | #5, #23 |
| A store too new for the engine fails with a plain storage error, `unsupported snapshot version N`. There is no typed variant, and the readable version range is private. The app can name the store's format version (from the cold read) and the engine version, but must match on the message to know the cause | #5, #17 |
| The cold read has no counts or catalog for JSON and Markdown codec stores, only for Parquet. The CLI's `relate info` has the same limit | #18, #76, #84 |
| `relate-storage` is a second dependency because the facade does not re-export the cold read | #76 |
| `Database::ontology_document` and the direct ontology commit calls are `#[doc(hidden)]`. Use the `db.ontology.*` procedures through Cypher, which are public | #62 |
| The WebAssembly build (`relate-wasm`) is not published. The web target needs a git dependency or a published package | #89 |
| The CLI's table, CSV, Markdown and TOON renderers (`relate-formatter`) are not published. The app draws its own tables, so this costs nothing | none |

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
- **One message set, typed on both sides.** The graph model and the messages live in `relatitor-core` (`graph`); the page mirrors them in `web/src/bridge.ts` and reports a version at ready. Ids travel as text, because JavaScript numbers cannot hold every 64-bit id. When the page reloads, Rust sends the theme, the style and a full snapshot of the graph and its selection.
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

- A GPUI popover drawn over the web view on macOS.
- The Windows, Linux and web graph surface hosts.
- The binary format for basemap tiers.
