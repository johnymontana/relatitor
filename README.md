# Relatitor

Relatitor is a desktop workbench for [Relate](https://relatedb.ai), an embedded openCypher graph database. Open a local graph, follow connections, ask questions in Cypher or plain English, and review changes before you write them.

**[Download v0.3.1 Alpha for macOS (Apple silicon, ZIP)](https://github.com/johnymontana/relatitor/releases/download/v0.3.1/Relatitor-0.3.1-macos-arm64.zip)** · [Release notes](https://github.com/johnymontana/relatitor/releases/tag/v0.3.1) · [Screenshot tour](docs/tour.md) · [Build from source](#build-and-run-from-source) · [Browser viewer](web/README.md) · [Roadmap](ROADMAP.md)

**New on `main`** · [Compare what agents know](#compare-what-agents-know), inspect conflicting evidence, trace which runs retrieved a decision and pick up where you left off. These desktop features need a [source build](#build-and-run-from-source). The published alpha predates them.

![Red Mars is selected in a graph of Kim Stanley Robinson’s books. Five blue place nodes surround it. The inspector shows the book’s description and publication year.](docs/screenshots/query-books.png)

**How many places in *Red Mars* are actually Mars?** The catalogue links the book to five places. Three are named `Mars`, `Mars (Planet)` and `Marte (Planeta)`. [Run the query](docs/tour.md#query) to see how eight rows become a graph of twelve nodes.

## Getting started

**0.3.1** is the fifth alpha for Apple silicon Macs running macOS 11 or later. The [release notes](https://github.com/johnymontana/relatitor/releases/tag/v0.3.1) cover changes since 0.3.0 and include the ZIP’s SHA-256 checksum.

**Upgrading from 0.1.0 or 0.2.x?** Quit Relatitor and back up `~/Library/Application Support/Relatitor/settings.rl` before opening 0.3.1. The app upgrades this file automatically. If you’re already on 0.3.0, the settings format stays the same. See [backup and rollback](docs/release.md#testing-an-alpha-on-another-mac).

Download [`Relatitor-0.3.1-macos-arm64.zip`](https://github.com/johnymontana/relatitor/releases/download/v0.3.1/Relatitor-0.3.1-macos-arm64.zip), unzip it and move `Relatitor.app` to Applications. The signed and notarized app includes the Relate 1.6.0 engine and graph view.

- **Starting with an empty Fleet?** Choose **Try the 2.4 example** to [resolve a conflict between three agents](docs/tour.md#search-agent-contexts) in temporary databases. You can also [open this repository’s Markdown notes](docs/tour.md#markdown-vaults). Both work without a key.
- **Already have data?** Drop a Relate folder or `.rl` file on the window. It opens as a read-only snapshot. Pick a label in [Overview](docs/tour.md#overview) or press ⌘K to search for a node, saved query or action.

**Opening files from Finder.** In a [macOS bundle built from this source](docs/release.md#building-one-locally), double-click a `.rl` file if Relatitor is your default, or choose **Open With → Relatitor**. To [change the default](https://support.apple.com/guide/mac-help/mh35597/mac) for all `.rl` files, choose **Get Info → Open with**, select Relatitor and click **Change All**. The [Finder test checklist](docs/release.md#testing-finder-opening) covers launch and reopening. In the published 0.3.1 alpha, use **Open…** or drop the file on the window.

## Follow a story through the graph

Five *New York Times* Climate articles share a link to California. Select the yellow California node and the inspector finds **818 incoming links** in the archive. You can follow one to a story outside the current result.

![A graph of 49 nodes connects five articles to topics, organisations, people and places. California’s inspector shows a location and incoming articles.](docs/screenshots/inspector-node.png)

[Try the query and inspect its plan](docs/tour.md#inspector). Switch between **Graph**, **Table**, **Plan** and **Raw**, pin rows for comparison or export CSV or JSON. If the next run fails, [the last successful result](docs/tour.md#last-successful-result) keeps the statement that produced it.

## Explore the data

**Which places make the news together?** In [Map](docs/tour.md#map), a curve joins two places mentioned in the same article. Thicker curves mean more shared articles. Draw a boundary to filter the graph, or shade regions by how many places they contain.

![Turquoise arcs cross the Atlantic between clusters of places in North America and Europe on the offline Natural Earth map.](docs/screenshots/map-lines.png)

The six [Explore lenses](docs/tour.md#explore) share filters. Select July 2024 in [Time](docs/tour.md#time), switch to **Table** and see all 922 articles for that month. **Show Cypher** reveals the date boundaries and parameters.

**What else is worth reading?** Each dot below represents an article, coloured by section. Pick one in [Vectors](docs/tour.md#vectors) to find neighbours using all 384 dimensions. In this archive, a story about a Texas town’s beer festival leads to a story about barbecue.

![A zoomed plot of article embeddings sits beside ten ranked neighbours, the selected article’s vector and the query that found them.](docs/screenshots/vectors-articles.png)

## Work across databases

Open three extractions of the same podcast interview. In [Reader](docs/tour.md#reader), check each name against the speaker’s words. Here, Simon Willison mentions *Grand Theft Auto V* and Microsoft Excel in the same sentence.

![Reader highlights people, companies, software and a game in the interview. The side panel lists the nine entities and eight relationships extracted from this passage.](docs/screenshots/reader-interview.png)

[Fleet](docs/tour.md#fleet) lets you [compare names and duplicates](docs/tour.md#compare-contents) across the three graphs. [Query across](docs/tour.md#query-across) runs the same read on each and groups the answers by source. You can also review [backups, checkpoints and ontology changes](docs/tour.md#fleet-actions) for the selected stores.

### Search agent contexts in Fleet

A coding task says to remove the export API in 2.4. A decision in a different database promises to keep it. [Trace the evidence](docs/tour.md#follow-a-claim-to-its-source), compare the records and [stage a cited note](docs/tour.md#add-a-linked-clarification) on the task. Local search works offline.

### Compare what agents know

In a desktop build from `main`, check two to eight databases that share an ontology name and choose [**Compose**](docs/tour.md#compose-stores). Relatitor opens a temporary read-only graph. The original databases stay separate. [**Conflicts**](docs/tour.md#review-conflicts) lists disputed values and competing targets, including those outside the current graph view.

Three agents might all record decision D-17 while only one names its owner. Select the decision and [check each field in the inspector](docs/tour.md#check-field-evidence) to see who supplied the value and who omitted it. The source letters identify stores, which can share an underlying source.

| Question | Where to look on `main` |
|---|---|
| Which tasks still cite the old decision? | In **Search contexts…**, choose [Find references](docs/tour.md#find-references-to-a-decision) on the original decision. Check the replacement, release and active tasks separately from exceptions and mentions. |
| Did a run retrieve that decision? | Inspect [recorded retrievals](docs/tour.md#recorded-retrievals) in the agent’s store. A logged retrieval establishes access. Whether the run followed the guidance is a separate question. |
| What should I pass to another agent? | Review the exact text of a [cited handoff](docs/tour.md#copy-a-cited-handoff) before copying it. |
| Where should I resume tomorrow? | Choose **Mark reviewed** on a Fleet preview. [Since review](docs/tour.md#since-review) hides unchanged checkpoints and flags uncertain observations. |

Try the [three-store Compose demo](docs/start-words.md#compose-demo) without an API key, or see [how to record decisions, citations and retrieval events](docs/agent-evidence.md) in your own stores.

## Ask a question and check the Cypher

“Where are Kim Stanley Robinson’s books set?” In this [live OpenAI example](docs/tour.md#ask), the first answer returned the author, books and places. A follow-up added the relationships that connect them in the opening graph.

![Ask shows a checked Cypher statement, its author parameter and eight local rows with WRITTEN_BY and SET_IN relationships.](docs/screenshots/ask-relationships.png)

**AI is optional.** Ask and Draft from data support OpenAI and Anthropic. [Search by meaning](docs/tour.md#search-by-meaning) uses compatible OpenAI embeddings. Configure a key in **Settings → AI provider**. The desktop app saves it in the system keychain. Requests can incur charges. Sharing sample values and earlier result rows is off by default. [Review what leaves the device](docs/model-client.md#what-leaves-the-device).

## Review edits

Select *Red Mars*, enter **Edit** and add it to a reading list. [Review](docs/tour.md#editing) shows the old and new values, the statement and its typed parameters. Undo, discard or commit the changes together. Relatitor checks every open database for staged work before quitting.

## Operate and share a snapshot

[Operate](docs/tour.md#operate) can serve a store locally, import CSV or Parquet, or make a backup in a different format. For a small read-only graph, create a [JSON snapshot for the browser viewer](docs/tour.md#browser-viewer).

## Platforms

| Platform | Current support |
|---|---|
| macOS | [Download v0.3.1 Alpha](https://github.com/johnymontana/relatitor/releases/download/v0.3.1/Relatitor-0.3.1-macos-arm64.zip) for Apple silicon on macOS 11 or later. Desktop hands-on testing has been on macOS. |
| Windows | Builds and tests in CI. Interactive WebView2 checks and packaging are outstanding. |
| Linux | [Experimental tarball](docs/linux.md) with automated graph checks on X11 and XWayland. |
| Browser | [Read-only viewer](web/README.md) tested in Chrome. [Compare multiple databases](web/quickstart.md) from JSON snapshots up to 32 MiB each, saved copies and existing origin stores. Inspect opt-in app workers through the embed or local Chrome DevTools extension. |

The [feature inventory](AGENTS.md#what-the-app-does-today) links features to issues. See [milestones](https://github.com/johnymontana/relatitor/milestones), [open issues](https://github.com/johnymontana/relatitor/issues) and [remaining verification](docs/architecture.md#not-yet-confirmed).

## Build and run from source

Install Rust through rustup (the repository pins 1.100.1), Node.js and npm. CI uses Node 22. On Linux, install the [system dependencies](docs/linux.md) first.

**Use separate settings when trying `main`.** It uses settings schema 15. The 0.3.1 download uses schema 13. Both can show version 0.3.1, so check **Settings → About → Build**. For a debug build with temporary settings and credentials held in memory, run the following from the repository root in a POSIX shell.

```sh
(cd crates/relatitor/web && npm ci && npm run build)
RELATITOR_SETTINGS_DIR="$(mktemp -d)" || exit 1
export RELATITOR_SETTINGS_DIR
export RELATITOR_SECRETS=memory
cargo run --locked -p relatitor
```

Only debug builds honour `RELATITOR_SECRETS=memory`. Release builds use the system keychain even with a separate settings folder. To try the planner, researcher and coder example, quit the app and use the same shell.

```sh
RELATITOR_SHELL_START=compose-demo cargo run --locked -p relatitor
```

To open a store directly, run `cargo run --locked -p relatitor -- /path/to/store.rl`. The desktop app normally keeps settings, query history and saved queries in `settings.rl` in the platform config folder. [Back it up before switching builds](docs/release.md#testing-an-alpha-on-another-mac). Use [the contributor guide](CONTRIBUTING.md) for tests and fixtures, [the release guide](docs/release.md) for local Mac packaging, and [the web instructions](web/README.md) for the separate Wasm build.

## Where to look

| Path | What |
|---|---|
| [`ROADMAP.md`](ROADMAP.md) | What is available in the alpha, what is on `main` and what remains open |
| [`docs/agent-evidence.md`](docs/agent-evidence.md) | A worked example of three agent stores with a disputed decision and recorded runs |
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
