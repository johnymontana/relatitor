# Relatitor

Relatitor is a desktop workbench for [Relate](https://relatedb.ai), an embedded openCypher graph database. Open a local graph, follow its connections, run Cypher and review edits. With **Fleet**, you can also compare databases, run one read across several stores and back them up together.

**[Download v0.3.0 Alpha for macOS (Apple silicon, ZIP)](https://github.com/johnymontana/relatitor/releases/download/v0.3.0/Relatitor-0.3.0-macos-arm64.zip)** · [Release notes](https://github.com/johnymontana/relatitor/releases/tag/v0.3.0)

[Screenshot tour](docs/tour.md) · [Fleet walkthrough](docs/tour.md#fleet) · [Agent contexts](#search-agent-contexts-in-fleet) · [Build from source](#build-and-run-from-source) · [Browser viewer](web/README.md)

![Six articles about California and global warming connect to places, people, organisations and topics. The inspector shows California’s coordinates and incoming articles.](docs/screenshots/inspector-node.png)

[Run this query](docs/tour.md#inspector) to see the connections around six articles. The graph contains 75 nodes. Select California and the inspector can reach all 818 articles linked to it in the archive, even those outside the result.

## Getting started

**0.3.0** is the fourth alpha for Apple silicon Macs running macOS 11 or later. It brings [agent context search and linked clarifications](#search-agent-contexts-in-fleet) to Fleet. The [release notes](https://github.com/johnymontana/relatitor/releases/tag/v0.3.0) cover changes since 0.2.1 and include the ZIP’s SHA-256 checksum.

**Upgrading from 0.1.0 or 0.2.x?** Quit Relatitor and back up `~/Library/Application Support/Relatitor/settings.rl` before opening 0.3.0. The app upgrades this file automatically. Earlier alphas need the old file to load and save your settings. See [backup and rollback](docs/release.md#testing-an-alpha-on-another-mac).

Download [`Relatitor-0.3.0-macos-arm64.zip`](https://github.com/johnymontana/relatitor/releases/download/v0.3.0/Relatitor-0.3.0-macos-arm64.zip), unzip it and move `Relatitor.app` to Applications. The signed and notarized app includes the Relate 1.6.0 engine and graph view.

1. Drop a Relate folder or `.rl` file on the window, or choose **Open…**. Each store opens as a read-only snapshot. Directory stores can follow a writer live. You can also [open a folder of Markdown notes](docs/tour.md#markdown-vaults).
2. In **Overview**, drag the grip below the schema graph and click **Fit**. Select a label to see its properties, indexes and constraints. In **Schema**, profile a property to check its coverage, types and values.
3. In **Query**, click a label for a bounded sample. Use **Graph**, **Table**, **Plan** or **Raw** to inspect the result. Press ⌘K to search nodes, saved queries and actions. Use the database name in the header to switch between open stores.

| [Inspect the schema](docs/tour.md#overview) | [Run a parameterised query](docs/tour.md#query) |
|---|---|
| ![The enlarged schema graph has Article selected. Its eight properties appear in the inspector.](docs/screenshots/overview-counts-schema.png) | ![String and Date parameters narrow the results to recent Climate articles.](docs/screenshots/query-params.png) |

**Explain** shows the plan. **Profile** runs the statement and measures it. A timeout is always on. **Show first** limits displayed rows only. Pin a result, export CSV or JSON, keep a query with its database or copy it to the shared **Library**.

**Opening files from Finder.** Finder support is new in the [macOS bundle built from this source](docs/release.md#building-one-locally). In the published 0.3.0 alpha, use **Open…** or drop the file on the window.

With the new bundle, double-click a `.rl` file if Relatitor is your default. To open it once, Control-click and choose **Open With → Relatitor**. To [change the default](https://support.apple.com/guide/mac-help/mh35597/mac) for all `.rl` files, choose **Get Info → Open with**, select Relatitor and click **Change All**. Installing the app leaves your choice in place.

To [check Finder opening](docs/release.md#testing-finder-opening), use fixture copies in a disposable macOS account. Double-click one file with the app quit, then another while it’s running. Both should open as read-only snapshots in the same window.

## Work across databases

[Fleet](docs/tour.md#fleet) combines recent databases with watched folders. See sizes, checkpoint counts, active writers, tags and groups without opening each store. Click a row to preview it. Check the boxes beside the stores you want to work on.

![Fleet has seven databases, a watched folder and a group of headline extracts. Three state extracts are checked while the preview shows the full archive’s indexes.](docs/screenshots/fleet-home.png)

| [Compare schemas](docs/tour.md#compare-schemas) and [contents](docs/tour.md#compare-contents) | [Query across](docs/tour.md#query-across) |
|---|---|
| ![The topic overlap matrix shows 31 names shared by California and Florida and 40 shared by California and Texas.](docs/screenshots/fleet-contents.png) | ![One parameterised statement ranks sections separately in three databases. Eight rows are grouped by source.](docs/screenshots/fleet-across.png) |

- **Compare** two to eight databases. Check counts, properties, indexes and constraints, then compare names, directed relationships, values or vectors. California and Texas share 40 of the 107 distinct topics in their combined extracts.
- **Query across** runs a read on each selected store. Results carry their source, and a locked store or failed query gets its own status row.
- Open **[Actions…](docs/tour.md#fleet-actions)** to preview timestamped backups, checkpoints and ontology changes. Check the proposed paths, diffs and skips before confirming. Each store gets a separate outcome.

### Search agent contexts in Fleet

Use **Search contexts…** to find evidence across your agents’ databases. In the [Fleet walkthrough](docs/tour.md#search-agent-contexts), a coding agent has a task to remove the export API in release 2.4. Searching three databases turns up a decision to keep the “legacy download endpoint” through that release.

| [Trace a search result to its source](docs/tour.md#follow-a-claim-to-its-source) | [Compare the evidence](docs/tour.md#compare-the-evidence) |
|---|---|
| ![Fleet traces a match for export API through message M-8 to the release decision D-17.](docs/screenshots/fleet-context-search.png) | ![Compare records shows decision D-17, task T-42 and the passing compatibility test. The decision and task are selected for a clarification.](docs/screenshots/fleet-evidence-compare.png) |

**Search locally** checks text and connections on your device. Optional [search by meaning](docs/model-client.md#setting-up-fleet-context-search) asks you to review the text and models before sending a request to OpenAI. This example uses a recorded embedding.

[Add a linked clarification](docs/tour.md#add-a-linked-clarification) to put the decision where the coding agent can find it. Review the wording, citation and exact excerpt, then commit the note and its link together. The original task stays open.

![The new note cites D-17 and links to task T-42 alongside an earlier migration note. The inspector shows the excerpt and the guidance to revisit removal after 2.4.](docs/screenshots/fleet-clarification-linked.png)

## Explore the data

The six [Explore lenses](docs/tour.md#explore) share a filter bar. Start in **Graph** or **Table**, then switch lenses as the data allows. **Show Cypher** reveals the statement and parameters behind a view.

| [Time](docs/tour.md#time) | [Map](docs/tour.md#map) |
|---|---|
| ![July 2024 is highlighted in the heatmap and calendar. The selection covers 922 articles.](docs/screenshots/time-date-picker.png) | ![Curves link places mentioned together in articles. Thicker lines represent more shared paths.](docs/screenshots/map-lines.png) |
| Select a day or range, spot gaps and compare counts by week, month or year. | Draw an area, shade regions or follow paths between places on the offline Natural Earth map. |
| **[Vectors](docs/tour.md#vectors)** | **[Reader](docs/tour.md#reader)** |
| ![Article embeddings grouped by section, with a selected article and its nearest neighbours.](docs/screenshots/vectors-articles.png) | ![Reader highlights Senate and California and compares the same headline in a second database.](docs/screenshots/reader-headlines.png) |
| Lasso a group or select a point to find neighbours in the full local vector index. | Follow a document’s chunks, inspect highlighted entities and compare extraction runs. |

## Ask a question and check the Cypher

Which topics lead the Climate section? In the [tour example](docs/tour.md#ask), **Ask** checks the proposed Cypher with Relate. The answer depends on the filter. The archive has 543 articles tagged Global Warming in the Climate section, compared with 252 tagged articles whose titles contain “climate”.

| [Review the checked query](docs/tour.md#ask) | [Edit an ontology](docs/tour.md#ontology) |
|---|---|
| ![Ask shows a recorded draft, the Climate parameter and the five topic counts computed locally.](docs/screenshots/ask-section.png) | ![Selecting Article reveals its YAML definition and typed properties beside the ontology graph.](docs/screenshots/ontology-studio.png) |

In **Ontology**, edit the graph or YAML, validate the draft, check for drift and review changes before saving. Start from the schema locally or use **Draft from data** for model-assisted descriptions. Both use local property types and relationship endpoints.

**AI is optional.** Ask and Draft from data use OpenAI or Anthropic. Search by meaning requires a compatible OpenAI embedding model. Configure a key in **Settings → AI provider**. Keys stay in the system keychain. Requests can incur charges. Sharing sample values and previous result rows is off by default. [Review what each feature sends](docs/model-client.md#what-leaves-the-device). The tour uses recorded Ask replies and real local query results.

## Review edits

Choose **Edit** on a working copy. Create nodes and relationships on the canvas, edit typed properties and labels, or apply a change to a selection or filter. Inspect the staged statements, parameters and validation results. Undo, remove or discard changes, or commit them in one transaction.

![Review shows the staged Weekend reading property for three articles, with validation, undo, discard and commit controls.](docs/screenshots/edit-review.png)

## Operate and share a snapshot

[Operate](docs/tour.md#operate) can back up a store, convert its snapshot format, verify the copy and adjust session limits. Install the matching `relate` 1.6.0 CLI to serve on loopback over Bolt, HTTP or MCP, import CSV or Parquet, sync with Neo4j or Aura, or run installed command extensions.

| [Back up and convert](docs/tour.md#operate) | [Open a local snapshot in Chrome](docs/tour.md#browser-viewer) |
|---|---|
| ![Back up and convert verifies all 120 nodes and 183 relationships in the California copy.](docs/screenshots/operate-backup.png) | ![The browser viewer draws 38 links from twelve articles to eighteen places in the JSON extract.](docs/screenshots/browser-query.png) |

## Platforms

| Platform | Current support |
|---|---|
| macOS | [Download v0.3.0 Alpha](https://github.com/johnymontana/relatitor/releases/download/v0.3.0/Relatitor-0.3.0-macos-arm64.zip) for Apple silicon on macOS 11 or later. Desktop hands-on testing has been on macOS. |
| Windows | Builds and tests in CI. Interactive WebView2 checks and packaging are outstanding. |
| Linux | [Experimental tarball](docs/linux.md) with automated graph checks on X11 and XWayland. |
| Browser | [Read-only viewer](web/README.md) tested in Chrome. Open local JSON-snapshot `.rl` files up to 32 MiB. Use a small extract for larger stores. |

The [feature inventory](AGENTS.md#what-the-app-does-today) links features to issues. See [milestones](https://github.com/johnymontana/relatitor/milestones), [open issues](https://github.com/johnymontana/relatitor/issues) and [remaining verification](docs/architecture.md#not-yet-confirmed).

## Build and run from source

Install Rust through rustup (the repository pins 1.100.1), Node.js and npm. CI uses Node 22. On Linux, install the [system dependencies](docs/linux.md) first.

```sh
(cd crates/relatitor/web && npm ci && npm run build)
cargo run --locked -p relatitor
cargo run --locked -p relatitor -- /path/to/store.rl
```

For an isolated debug session, give the app a temporary settings directory and keep credentials in memory for that run.

```sh
RELATITOR_SECRETS=memory cargo run --locked -p relatitor -- --settings-dir "$(mktemp -d)"
```

The desktop app normally keeps its settings, query history and saved queries in `settings.rl` in the platform config folder. Use [the contributor guide](CONTRIBUTING.md) for tests and fixtures, [the release guide](docs/release.md) for local Mac packaging, and [the web instructions](web/README.md) for the separate Wasm build.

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
