# Relatitor

Relatitor is a desktop workbench for [Relate](https://relatedb.ai), an embedded graph database. Open a local database, explore its schema, run Cypher and inspect the results on a graph, a map or a timeline. Use Fleet to compare databases and run the same read across several of them.

**[Download the macOS alpha for Apple silicon](https://github.com/johnymontana/relatitor/releases)** · [Take the screenshot tour](docs/tour.md) · [Build from source](#build-and-run-from-source) · [Try the browser viewer](web/README.md)

![Six New York Times articles linked to California, with their topics, people, organisations and places. The inspector shows California’s coordinates and 818 incoming links.](docs/screenshots/inspector-node.png)

This graph starts with six articles tagged with both California and Global Warming. Selecting California reveals links to other articles, including ones outside the query result. The [tour](docs/tour.md) uses a New York Times popular-articles database with 45,336 articles, 128,980 nodes and 509,601 relationships.

## Getting started

On an Apple silicon Mac running macOS 11 or later, download the archive ending in `-macos-arm64.zip` from the [newest published alpha](https://github.com/johnymontana/relatitor/releases). Unzip it and move `Relatitor.app` to Applications. The database engine and graph view are bundled.

**Upgrading from 0.1.0?** Quit Relatitor and back up `~/Library/Application Support/Relatitor/settings.rl` before opening a 0.2.x build. It upgrades this file automatically. Versions 0.2.0 and 0.2.1 use the same settings format. See [backup and rollback](docs/release.md#testing-an-alpha-on-another-mac).

1. Drop a Relate folder or `.rl` file onto the window, or choose **Open**. Each database opens as a read-only snapshot. Directory stores can also follow a writer live.
2. Check **Overview** for counts, indexes, findings and the schema graph. In 0.2.1, drag the grip below the graph to give it more room, then click **Fit**. Open **Schema** to profile a property, or press ⌘K to search nodes and actions.
3. In **Query**, choose a label in the sidebar for a bounded sample. Switch between Graph, Table, Plan and Raw. Use **Explain** to see the plan or **Profile** to measure a run. The timeout is always on. “Show first” only limits the rows displayed.

## Ask a question and check the Cypher

Which topics appear most often in the Climate section? Ask drafted a parameterised query, checked it with the local engine and returned 543 articles tagged Global Warming. The [two versions of this question](docs/tour.md#ask) show how searching titles instead changes the answer.

![Ask shows the Climate section question, the checked Cypher with its parameters and a ranked table of five topics. Both optional sharing switches are off.](docs/screenshots/ask-section.png)

Ask and **Ontology → Draft from data** work with OpenAI or Anthropic. Set a provider, model and key in **Settings → AI provider**. Desktop keys live in the system keychain. Model calls can incur charges. The app sends structural information such as the ontology or schema and indexes. Ask also sends your question and thread context. Sharing sample values and previous result rows is off by default. [See what each feature sends](docs/model-client.md#what-leaves-the-device).

In **Ontology**, edit the graph and YAML together, compare the document with the database and review changes before saving. You can [start from the schema locally or review a generated draft](docs/tour.md#ontology).

## Explore the data

The six Explore lenses share filters. Start in **Graph** or **Table**, narrow a date range in **Time**, then use **Show Cypher** to inspect the statement and parameters. **Reader** highlights entities in linked source text.

![The Time lens highlights July 2024 in the year heatmap and counts 922 articles in the selected range.](docs/screenshots/time-date-picker.png)

In **Map**, draw a box, circle or polygon, select a region, or [connect places mentioned in the same article](docs/tour.md#map). The built-in Natural Earth map works offline.

![Countries shaded by the number of geocoded places, with the legend, unmatched points and top places alongside the map.](docs/screenshots/map-regions.png)

In **Vectors**, colour a projection by property, select a point and compare its nearest neighbours. The projection below samples 20,000 article embeddings. Local similarity uses all 384 dimensions. **Search by meaning** requires an OpenAI embedding model compatible with the index.

![Article vectors coloured by section with a selected article, its vector and ten nearest neighbours in the inspector.](docs/screenshots/vectors-articles.png)

## Review edits

Choose **Edit** on a working copy. Create nodes and relationships on the canvas, change typed properties in the inspector or edit a selection together. Review the staged Cypher, parameters and checks. Commit the group in one transaction or discard it.

![Three selected articles have a pending collection property. Review shows the parameterised updates and the Commit and Discard controls.](docs/screenshots/edit-review.png)

## Work across databases

**Fleet** lists recent stores and watched folders without opening each database. Compare schemas and contents, query a selection, or preview a batch of backups, checkpoints or ontology copies. Here the same query counts articles by section in a small California extract and the full archive.

![Fleet groups article counts by database. The extract has four sections and the full store shows its five most frequent sections.](docs/screenshots/fleet-across.png)

**Operate** can [back up a store, convert its snapshot format and adjust session limits](docs/tour.md#operate). Install the matching `relate` 1.6.0 CLI to serve on loopback over Bolt, HTTP or MCP, import CSV or Parquet into a new database, transfer data to or from Neo4j or Aura, and run installed command extensions.

## Platforms

| Platform | Current support |
|---|---|
| macOS | [Alpha releases](https://github.com/johnymontana/relatitor/releases) for Apple silicon. Desktop hands-on testing has been on macOS. |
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
