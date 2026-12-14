# Relatitor

A workbench for [Relate](https://relatedb.ai), the embedded graph database. Explore, query and edit a database or manage several databases on your device. It is written in Rust with GPUI and targets macOS, Windows, Linux and the web.

Databases open as read-only snapshots. In edit mode, changes are staged for review before you commit them in one transaction. You can also review and confirm operations such as saving an ontology or serving a database read-write.

![Relatitor in the dark theme with the New York Times articles database open: the Query tab with a graph of six global-warming articles about California and their topics, places, organisations and people, the labels and relationship types in the sidebar, and the selected California place in the inspector with its location point, world locator and relationships](docs/screenshots/inspector-node.png)

The pictures in this README were taken on a real database, the New York Times popular-articles store (about 650 MB, 128,980 nodes). [`docs/tour.md`](docs/tour.md) has the full set, with a caption each and how they were made.

## Status

**Version 0.2.0, the second alpha for macOS on Apple silicon.** Hands-on verification is on macOS only. Windows builds in CI. [Linux](docs/linux.md) has an experimental tarball and automated graph checks on X11 and XWayland. The [read-only browser viewer](web/README.md) has been tested locally in Chrome on macOS.

The features below describe this checkout. See the [release guide](docs/release.md) for packaged builds and [verification notes](docs/architecture.md#not-yet-confirmed) for outstanding hands-on checks.

## What it does today

- **Shell.** One window with a title bar, rail, database header, tabs, side panels and a status bar with the engine version. Several databases open at once, each with its own tabs and graph surface. Dark and light themes. Window position and panel sizes are kept between runs.
- **Opening.** A Relate database opens read-only, as a snapshot: from the open dialog (⌘O), by dropping a folder or a `.rl` file on the window, from a path on the command line, or from the recents on the home screen. A directory store can follow its writer live instead.
- **Overview.** Headline counts, labels and relationship types with counts, indexes, constraints, findings with the query that shows their evidence, and a graph of the schema.

  ![The Overview tab: headline counts, the schema graph of the seven labels, and the labels with counts beside the findings and indexes](docs/screenshots/overview-counts-schema.png)
- **Schema.** Every property of every label and relationship type, with a profile of any one on request.

  ![The Schema tab in the light theme, filtered to Article, with the profile of the section property](docs/screenshots/schema-profile.png)
- **Query.** A Cypher editor with highlighting and completion from the schema. Run, Explain and Profile under visible guardrails: a timeout that is always on, safe mode and a display limit. Parameters by type. Results as a graph, a table, a plan or raw JSON. History per database, pinned results, saved queries, and a library of queries shared by every database.

  ![The Query tab with a profiled statement in the Plan view: operators with estimates, rows, database hits and time](docs/screenshots/query-plan.png)
- **Inspector.** The selected node, relationship, label or type, with typed values, vector pictures, neighbours, copy actions, and Find similar through a vector index.

  ![Find similar on an article: ten neighbours through the article_embedding vector index, each with a picture of its vector and a score](docs/screenshots/inspector-find-similar.png)
- **Explore.** A row of lenses over one shared filter (a label, text and equals conditions, a date range, an area). The Graph and Table lenses show a label's nodes. The Time lens draws a year heatmap, months, weekdays and thin periods, with a date picker shaded by the data. The Map lens draws points on a built-in Natural Earth basemap, filters by box, circle, polygon or region, shades areas by count and draws lines between places. The Vectors lens plots embeddings and the Reader lens highlights extracted entities in their source text. Show Cypher shows the statement behind each read.

  ![The Time lens on Article.published for 2024: a year heatmap by day, the thin-period callout, counts by weekday and the date picker shaded by the data](docs/screenshots/time-heatmap.png)

  ![The Map lens: places on the Natural Earth basemap sized by degree, with curved lines between places named by the same articles](docs/screenshots/map-lines.png)
- **Search.** ⌘K opens a command palette of every action, database, recent, label and saved query, and searches the nodes of the database showing.

  ![The command palette searching for climate: Article hits from the fulltext index, each with a snippet and a score](docs/screenshots/palette-node-search.png)
- **Ask.** Use an OpenAI or Anthropic key to ask a question about one database. Inspect the context, query, planning steps and results. Sample values and follow-up rows are off by default. Supported write proposals go through edit review.
- **Ontology.** Start from the schema or an existing document. Edit the graph and YAML together, check for drift, review a diff and restore earlier versions.
- **Editing.** Create and connect nodes on the canvas, edit typed properties in the inspector or stage changes across a selection. Review the Cypher, check constraints and commit or discard.
- **Fleet.** Watch folders, compare structure and content, run a read across selected stores, and review backups, checkpoints or ontology copies.
- **Data transfer.** Import CSV or Parquet into a new store, plan a Neo4j or Aura transfer, or run an installed Relate extension.
- **Operate.** Serve the database over Bolt, HTTP and MCP on 127.0.0.1 with the installed `relate` CLI. Back up and convert to a new path, directory or `.rl` file, in Parquet, JSON or Markdown. Inspect the engine settings and adjust local session limits.

  ![The Serve panel serving the database read-only over HTTP and MCP on 127.0.0.1, with the command, a masked credential, the status and the log](docs/screenshots/operate-serve.png)
- **Settings and diagnostics.** About shows the app, engine and NVL versions and the commit a build came from. The log in the settings folder records notices and the thread name and source location of a panic.

  ![Settings in the light theme: theme, history, About with the app, engine and NVL versions and the build, credits and the log file](docs/screenshots/settings-about.png)

[`AGENTS.md`](AGENTS.md), "What the app does today", has the full list with issue numbers. [`docs/tour.md`](docs/tour.md) shows the earlier desktop screens in pictures.

## Getting a build

Alpha builds of the macOS app bundle are made by the release workflow; [`docs/release.md`](docs/release.md) says how they are made and how to open one on another Mac. You can also build the bundle yourself with `scripts/package-macos.sh`, or run the app from source as below.

Install the `relate` CLI at version 1.6.0 for Serve, import, Neo4j sync, extensions and CLI checks. The embedded engine handles local reads and staged edits. AI requests use the provider key you configure in Settings. Keys are stored in the system keychain.

## Build and run from source

You need Rust 1.100.1 through rustup, which reads `rust-toolchain.toml`, and Node and npm for the graph surface page. On Linux also install the [system dependencies](docs/linux.md). From the repository root:

```sh
(cd crates/relatitor/web && npm ci && npm run build)  # the graph surface page on every desktop platform
cargo run -p relatitor                                 # open the app
cargo run -p relatitor -- PATH                         # open the store at PATH (a folder or a .rl file)
cargo run -p relatitor -- --settings-dir /tmp/rt-try   # try it without touching your own settings
cargo test --workspace                                 # run the tests
```

### Browser viewer

The [browser build instructions](web/README.md) cover the static viewer and its tests. Drop a JSON-snapshot `.rl` file up to 32 MiB, or open a copy you explicitly saved in browser storage. Use Overview, read-only Query, Explore and the inspector. Explore uses a sample or the returned nodes. For Parquet stores, convert a copy on desktop first.

### Desktop settings

The app keeps its settings in `settings.rl` in the platform config folder (`~/Library/Application Support/Relatitor/` on macOS). `--settings-dir` puts them, and the log, in another folder for one run.

[`AGENTS.md`](AGENTS.md) lists every command, the debug modes and what each needs.

## Build plan

| Milestone | Scope |
|---|---|
| M0 · Foundations | Workspace, CI, engine embedding, shell, themes, graph surface host |
| M1 · One database, read-only | Overview, query workspace, inspector, vector pictures, typed cells |
| M2 · Lenses and operate | Time lens, Map lens with basemap, find similar, serve, back up and convert |
| M3 · Ask and ontology | Provider settings, question to Cypher, ontology studio |
| M4 · Editing | Edit mode, staging, canvas edits, checks, Linux port |
| M5 · Fleet | Discovery, fleet home, compare, query across, fleet actions |
| M6 · Import, sync, web and more lenses | Import, Neo4j sync, extensions, web build, Vectors lens, source reader, polygon search, region shading, findings |

See the [milestones](https://github.com/johnymontana/relatitor/milestones) and [issues](https://github.com/johnymontana/relatitor/issues).

## Where to look

| Path | What |
|---|---|
| [`AGENTS.md`](AGENTS.md) | How to work in this repository, for coding agents and people |
| [`docs/architecture.md`](docs/architecture.md) | Crates, layers, the graph bridge, the Ask loop |
| [`docs/adr/`](docs/adr/README.md) | Decision records, numbered, kept as a Relate markdown vault |
| [`docs/tour.md`](docs/tour.md) | The app in pictures, area by area, on a real database, and how the pictures were made |
| [`docs/release.md`](docs/release.md) | How the macOS bundle is built and released, and how to test an alpha |
| [`docs/design/`](docs/design/README.md) | Screens, colour tokens, basemap, user stories, CLI mapping |
| [`design/relatitor-design-brief/`](design/relatitor-design-brief/index.html) | The illustrated design brief: one HTML page with mockups of every screen in both themes. Download it and open it in a browser |
| [`crates/relatitor/`](crates/relatitor) | The GPUI app: shell, components, theme and the graph surface, with its web page in `web/` |
| [`crates/relatitor-core/`](crates/relatitor-core) | Everything with no UI: engine, sessions, results, catalog, query, inspector reads, the Explore lenses' statements, the basemap reader, the CLI runner and serve, settings, the graph model and bridge, the shell's state |
| [`web/`](web/README.md) | Static viewer, [Relate worker](crates/relatitor-web/) and browser tests |
| [`fixtures/`](fixtures/README.md) | Sources of the small test databases, and how to build them |
| [`spikes/nvl-gpui-desktop/`](spikes/nvl-gpui-desktop/README.md) | The first prototype of the graph surface, kept as a record. The app's surface replaced it |
| [`assets/brand/`](assets/brand/README.md) | The Relate logo and app icon the app uses. Relate brand files, not covered by the Apache licence |

## Decisions

Every decision made during design is an ADR in [`docs/adr/`](docs/adr/README.md). The folder is a Relate markdown vault, so the log can be read as files or queried as a graph:

```sh
relate query "MATCH (a:ADR)-[:IN_AREA]->(r:Area {name: 'map'}) RETURN a.id, a.title ORDER BY a.number" -d docs/adr --read-only
```

## Credits and licences

- **Relate** is the database this tool is for. Relatitor uses the Relate brand identity.
- **NVL**, the Neo4j Visualization Library, draws the graph. NVL's licence allows use only with Neo4j products. Neo4j has given permission for its use in Relatitor. NVL is not included in this repository.
- **Natural Earth** provides the basemap data, which is in the public domain: the tiers in [`assets/basemap/`](assets/basemap/README.md), built from it, and the point locator's land mask. Made with Natural Earth.
- **Fira Code** and **Public Sans** are embedded in the app under the SIL Open Font License 1.1. See [`assets/fonts/`](assets/fonts/README.md).

## Licence

Apache License 2.0. See [`LICENSE`](LICENSE).

The licence covers Relatitor's code and documents. It does not grant rights to the Relate name, logo or mascot. It does not cover NVL, which is not part of this repository, or the fonts, which keep their own licence.

The Relate logo and app icon in [`assets/brand/`](assets/brand/README.md) are the Relate brand, committed so that the app can be built from a fresh clone. They are not covered by the Apache licence. Read that folder's README for the usage rules. The rest of the Relate brand kit is not in this repository (ADR-0044).
