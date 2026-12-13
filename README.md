# Relatitor

A workbench for [Relate](https://relatedb.ai), the embedded graph database. Open one database to explore, query and edit it, or step back and manage every Relate database on your device.

**Status: M0 Foundations and M1 are built; M2 is in progress.** M1, verified on macOS only, built the Overview and Schema tabs, the inspector and the Query tab, with its Cypher editor, completion, guardrails, parameters and the Graph, Table, Plan and Raw result views. In M0, the workspace, CI on three platforms, test fixtures, engine sessions and typed results, settings, the theme, fonts and icons, base components, the app shell, and the graph surface with its typed bridge and keyboard scoping are in. The build plan is in GitHub milestones M0 to M6. The design was approved on 11 Dec 2026. This repository also holds the decisions, the written and illustrated design, and the graph surface prototype.

## What works today

- The app opens its main window: title bar, rail, database header, tabs, side panels and a status bar with the engine version. The Overview, Query and Schema tabs work; the tabs not built yet (Explore, Ask, Ontology, Operate) and fleet home show an empty state that names the milestone they arrive in.
- It opens a Relate database read-only, as a snapshot: from the open dialog (⌘O), by dropping a folder or a `.rl` file on the window, from a path on the command line (`relatitor PATH`), or from the recents on the home screen. The mode pill shows `Read-only · snapshot`; a directory store can switch to `Read-only · live` to follow its writer. Several databases can be open at once, each with its own tabs and graph surface. The core crate opens a store read-only and runs parameterized Cypher with timeouts, row limits and safe mode, and its tests do.
- Settings ends with an About section: the app, engine and NVL versions, and the credits. The app menu's About Relatitor shows it.
- Dark and light themes, following the system or pinned in Settings. Window position and panel sizes are kept between runs.
- A gallery of every colour token and component, and debug modes that check the graph surface: see [`AGENTS.md`](AGENTS.md), "Commands".

## Platforms

| Platform | State |
|---|---|
| macOS | Builds, runs and hosts the graph surface. Checked by the self-test and probes, which use events made inside the app, and by a first pass with keys and pointer events from outside it. What that pass could not check is in issue #119 |
| Windows | Builds and passes the tests in CI, with the graph surface in a WebView2 child window. Never run |
| Linux | Builds and passes the tests in CI. Draws a labelled placeholder where the graph goes. Never run |
| Web | Not started (M6) |

## Build and run

You need Rust 1.100.1 through rustup, which reads `rust-toolchain.toml`, and on macOS and Windows Node and npm for the graph surface page. From the repository root:

```sh
(cd crates/relatitor/web && npm ci && npm run build)  # macOS and Windows: the graph surface page
cargo run -p relatitor                                 # open the app
cargo test --workspace                                 # run the tests
```

On macOS, `scripts/package-macos.sh` builds `dist/Relatitor.app` and a zip of it; [`docs/release.md`](docs/release.md) covers signing and releases.

[`AGENTS.md`](AGENTS.md) lists every command, the debug modes and what each needs.

## What it will do

- **Query.** Write Cypher with completion from the schema. Read results as a graph, a table, a plan or raw JSON. Timeouts, row limits and safe mode are on by default.
- **See data by its type.** Points on a map with a bundled basemap, dates on a calendar, embeddings as pictures and as a scatter plot, source documents beside what was extracted from them.
- **Ask.** Plain-language questions become Cypher that is planned with `EXPLAIN` and repaired before it runs. Bring your own Anthropic or OpenAI key.
- **Model.** View and edit the ontology as a graph and as its document.
- **Edit.** Staged changes, reviewed as Cypher, committed in one transaction.
- **Manage a fleet.** Find, compare, query across, back up and serve many databases.

Relatitor opens databases read-only until you choose to edit. It is written in Rust with GPUI and targets macOS, Windows, Linux and the web.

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
| [`docs/design/`](docs/design/README.md) | Screens, colour tokens, basemap, user stories, CLI mapping |
| [`design/relatitor-design-brief/`](design/relatitor-design-brief/index.html) | The illustrated design brief: one HTML page with mockups of every screen in both themes. Download it and open it in a browser |
| [`crates/relatitor/`](crates/relatitor) | The GPUI app: shell, components, theme and the graph surface, with its web page in `web/` |
| [`crates/relatitor-core/`](crates/relatitor-core) | Everything with no UI: engine, sessions, results, settings, the graph model and bridge, the shell's state |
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
