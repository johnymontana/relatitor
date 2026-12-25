# Test fixtures

Small, deterministic Relate databases for tests and manual checks. The sample databases used during design are not in the repository; these stand in for them.

## Build

```sh
scripts/build-fixtures.sh
```

The script runs `cargo run -p relatitor-core --example build_fixtures --locked`, which builds the fixtures in process with the embedded engine, the same `relate` 1.6.0 the app links (ADR-0005, ADR-0045). It needs no `relate` CLI. It deletes `fixtures/out/` and builds it again from the Cypher files in `fixtures/src/`, so running it twice gives the same stores. Each desktop fixture is built as a directory store, `fixtures/out/<name>/`, and as a single file, `fixtures/out/<name>.rl`. `fixtures/out/` is ignored by git. Each desktop fixture is under 50 KB except `lens`, about 120 KB in either form. At the end it prints the counts the engine reads back from every store.

The example and tests share `crates/relatitor-core/tests/support/builder.rs` and `store.rs`.

- Each Cypher file runs through the engine's own script runner, `relate::run_script_wire`, which splits statements on `;` the way the CLI does: not inside strings, backtick names or comments. Each statement commits on its own.
- The `ontology` fixture opens its store with the ontology preview and stores `src/ontology.yaml` with `CALL db.ontology.set($ontology)`, the document passed as a parameter.
- Eight extra JSON bundles support the browser tests. See [basic](#basic) and [Browser catalogues](#browser-catalogues). The sizes and counts here refer to the desktop fixtures.
- Each `.rl` file is copied from the directory store with `relate::Database::clone`, the engine API behind `relate clone`.
- A statement that fails stops the build with exit status 1 and a message naming the file and the statement's number in it, for example `fixtures/src/typed.cypher: statement 4 failed: ...`.

## Fixtures

The counts are what `relate info --database fixtures/out/<name>` reports, for the directory store and the `.rl` file alike, and what the engine reads from each store's checkpoint manifest (`relate_storage::store_info_uri`). `indexes` counts the entries `relate info` lists, which include the index behind a uniqueness constraint and leave out the built-in lookup indexes. `crates/relatitor-core/tests/fixtures.rs` reads this table and checks the built fixtures against it through the engine and, when the CLI is installed, through `relate info`; `tests/fixture_builder.rs` builds every fixture into a temporary folder and checks it too. Keep the table's layout when you change it.

| fixture | nodes | relationships | indexes | constraints |
|---|---|---|---|---|
| basic | 50 | 120 | 2 | 1 |
| typed | 28 | 20 | 1 | 0 |
| vectors | 20 | 0 | 2 | 0 |
| document | 17 | 33 | 0 | 0 |
| ontology | 50 | 120 | 2 | 1 |
| findings | 40 | 60 | 3 | 1 |
| lens | 2037 | 4163 | 0 | 0 |

### basic

Source: [`src/basic.cypher`](src/basic.cypher).

- The build also makes `fixtures/out/browser.rl`, a JSON snapshot of the same graph for the browser worker (#89). Browser viewer checks use the same JSON conversion of `typed`, `vectors`, `document` and `lens`, under `browser-typed.rl`, `browser-vectors.rl`, `browser-document.rl` and `browser-lens.rl` (#90, #760).
- Labels: `Person` (30), `Company` (10), `City` (10).
- Relationships: `WORKS_AT` (30, with `since`), `LIVES_IN` (30), `KNOWS` (60, with `weight`).
- Range index `company_name` on `:Company(name)`.
- Uniqueness constraint `person_id_unique` on `:Person(id)`.

### typed

Source: [`src/typed.cypher`](src/typed.cypher). Values a type profiler has to recognise (ADR-0020).

- `Event` (20): `on` is a `DATE` and `startsAt` a `ZONED DATETIME` in eight time zones, monthly from January 2024 to December 2025 with no events from July to October 2024. `reported` is a date stored as text, `year` an integer year, `code` of mixed types (an integer, `year * 100 + month`, in even months and a string, `EV-` and the event id, in odd ones), `url` a URL and `summary` long text (over 600 characters).
- `Place` (8): `location` is a WGS-84 `POINT`, one in each of eight countries, with point index `place_location`. `url` is a URL and `image` an image URL.
- `HELD_IN` (20): each event to one place.

### vectors

Source: [`src/vectors.cypher`](src/vectors.cypher).

- `Item` (20): `embedding` is a `VECTOR<FLOAT32>(8)` and `embeddingList` the same values as a `LIST<FLOAT>`. Items 0 to 17 are dense, item 18 is sparse (one non-zero coordinate) and item 19 is the all-zero vector.
- Vector index `item_embedding` on `:Item(embedding)`, 8 dimensions, cosine.
- Fulltext index `item_text` on `:Item(text)`.

### document

Source: [`src/document.cypher`](src/document.cypher). The document shape.

- One `Document`.
- Ten `Chunk` nodes with `index` and `text`, each `(Chunk)-[:FROM_DOCUMENT]->(Document)` (10), joined in order by `(Chunk)-[:NEXT_CHUNK]->(Chunk)` (9).
- Six `Entity` nodes, each `(Entity)-[:FROM_CHUNK]->(Chunk)` for the chunks that mention it (14).

### ontology

Sources: [`src/basic.cypher`](src/basic.cypher) and [`src/ontology.yaml`](src/ontology.yaml).

- The `basic` graph, plus a stored ontology document (Ontology Graph Spec 1.2.0) describing it, set with `CALL db.ontology.set($ontology)`.
- Reading it back needs the ontology preview: `relate query --preview ontology --read-only --database fixtures/out/ontology "CALL db.ontology.get()"`.

### findings

Source: [`src/findings.cypher`](src/findings.cypher). The catalog-level problems the Overview reports (issue #18, ADR-0041).

- Labels: `Station` (4), `Sensor` (6), `Reading` (30). No node has the labels `Ghost` or `Phantom`.
- Relationships: `AT` (6, sensor to station), `FROM` (30, reading to sensor), `NEXT` (24, each reading to the next one of the same sensor).
- Range index `ghost_name` on `:Ghost(name)`, a label with no nodes.
- Existence constraint `phantom_id_exists` on `:Phantom(id)`, a label with no nodes.
- Range index `station_name` on `:Station(name)`.
- Vector index `sensor_embedding` on `:Sensor(embedding)`, 4 dimensions, cosine. Sensors 0 to 3 store 4-dimensional vectors; sensors 4 and 5 store 3-dimensional ones, which Relate 1.6.0 accepts.
- `Reading` has no index at all. It is far below the Overview's threshold for an unindexed label; tests use a lower one.

### lens

Source: [`src/lens.cypher`](src/lens.cypher). What the M2 lenses need and the other fixtures lack (issue #335). No index or constraint.

- `City` (12): `name`, and `location`, a `POINT`. Eleven are WGS-84 points in Portugal and Spain; one, `Gridtown`, is the Cartesian point `point({x: 3.0, y: 4.0})`, a place that cannot be mapped. No point index.
- `ROAD` (14), city to city: a chain through all twelve cities and three shortcuts, so place-to-place paths of three roads and more exist. `km` is a float and `opened` a `DATE`, a dated relationship property.
- `Record` (24): `on` is a `DATE` from 2020 to 2023, `year` its integer year, and `noted` a date stored as text. Eighteen `noted` values are the ISO date of `on`; six do not parse: `spring 2024`, `31/02/2024`, `2024-13-01`, `2023-02-29`, `n.d.` and the empty string. `ABOUT` (24): each record to one city.
- `Member` (2,000): `id` and `name`, joined by `LINKS` (4,000), member `i` to `(i + 1) % 2000` and to `(i * 5 + 3) % 2000`. One connected graph, with no self loop and no repeated pair.
- `Hub` (1): 125 members, those whose `id` is a multiple of 16, point to it by `IN_HUB`, so it has more than 100 neighbours (the large-expansion notice).

The members are there to see a force layout that takes longer than the 3 s render check, and the refit when it settles (issues #266, #293). A few hundred nodes are not enough for that on an Apple-silicon Mac: 300 and 700 nodes settled in about 2 s, 2,000 in about 5 s. The run used for the check:

```sh
RELATITOR_SHELL_START='open:fixtures/out/lens,query,run:MATCH p=(:Member)-[:LINKS]->(:Member) WITH p LIMIT 4000 RETURN collect(p) AS paths;wait:1,wait:8' \
  cargo run -p relatitor -- --settings-dir "$(mktemp -d)" --theme dark
```

The paths come back in one row, so the "Show first 1,000 rows" limit does not cut them. About 2.5 s after the run the graph is still spreading past the view; the 3 s timer fits it; when the layout settles, at about 5 s, the page fits it again, whole and with a margin.

## Browser catalogues

The standard fixture build also makes three small JSON snapshots. Their source directories are temporary. Only the `.rl` files remain in `fixtures/out/`. The browser tests read the [expected results](src/browser-catalogues.json) from source control and pass each file to an independent worker.

```cypher
MATCH (b:Book)-[r:SET_IN]->(p:Place)
RETURN b, r, p ORDER BY p.name LIMIT 25
```

- **[A](src/browser-a.cypher)** (`browser-a.rl`) returns Earth and Mars. Red Mars has 512 pages.
- **[B](src/browser-b.cypher)** (`browser-b.rl`) returns Earth, Mars and Mars (Planet). The same ISBN, `9780553560732`, now has 528 pages. Local node 2 is Earth in A and Mars (Planet) in B.
- **[C](src/browser-c.cypher)** (`browser-c.rl`) returns Mars. The edge for Earth points back to the book. Two books share the ISBN, one lacks it, and the books carry two comparable vectors and one with a different dimension. Red Mars also has a boolean and a date.

Adding `WHERE p.name = 'Mars'` before `RETURN` gives one row in each catalogue. The native fixture test compares nodes and directed relationships from two fresh builds. After [building the viewer](../web/README.md#build-and-run), run the worker checks alone from `web/` with `node --test --test-name-pattern="browser catalogues" browser.test.js`. They include same-name files, invalid and oversized input, write refusal, delayed and reordered replies, disconnection and cleanup.

## Agent context in Fleet

The [release 2.4 example](../docs/design/agent-context-fleet/design.md) uses three synthetic stores built on demand from [agent-context](src/agent-context/). They stay in the test’s temporary folder. The standard fixture build above leaves these out of `fixtures/out/`. No prebuilt fixtures, CLI, network or credentials are needed.

- **Docs** (`docs.rl`, Agent Memory 1.2.0) stores the statement `S-1` about keeping the legacy download endpoint through 2.4. Follow `EXTRACTED_FROM` to message `M-8` and `CITES` to decision `D-17`. A separate `MENTIONS` link goes to unrelated message `M-9`.
- **Coding** (`exporter.rl`, Agent Memory 1.3.0) has the open task `T-42`, “Remove export API in 2.4”, and an existing `(Note)-[:ABOUT]->(Task)` link. A note can hold `text`, `citation` and `excerpt`.
- **Compatibility run 81** (`run-81.rl`, Test Results 1.0.0) records “Export API compatibility test passed.” in `TestResult.result`. It has no vector index.

The desktop [2.4 demo](../docs/tour.md#search-agent-contexts) builds its own temporary copies from these sources. Only the demo adds [demo.cypher](src/agent-context/demo.cypher) to the Docs script. It names the export API in D-17 so a local text search finds the decision without embeddings. The guided example ends with discarding the staged clarification. These stores contain no replacement decision or retrieval events.

In tests, use `AGENT_QUERY` (“export API”) with `AGENT_VECTOR` as the recorded reply. The four synthetic coordinates exercise the cosine index on `Statement.embedding` locally. The statement does not contain the search phrase. Run `cargo test --locked -p relatitor-core --test fleet_agent_examples` to check the stored documents, index and paths.

In a core test with `mod support;`, keep the temporary directory alive until all readers close.

```rust
let root = tempfile::tempdir().unwrap();
let stores = support::builder::agent_context(&root.path().join("stores")).unwrap();
```

A headless GPUI test in `crates/relatitor/src/shell/home/tests.rs` can include the same builder with `#[path = "../../../../relatitor-core/tests/support/store.rs"] mod store;`. Use a fresh temporary `root` as in `watch_group_preview_and_tag_fixture_copies`. Create the root first, then call `store::agent_context(&root.join("stores"))`. The builder creates the watched folder and refuses an existing one. Both callers get `stores.docs`, `stores.coding` and `stores.compatibility` as paths. Keep settings separate with `SettingsStore::at(root.join("settings"))` and remove the temporary root after closing the test window.

## Compose demo

For the [Compose walkthrough](../docs/start-words.md#compose-demo), use the `compose-demo` start word in a current debug build. It creates separate stores for a [planner, researcher and coder](../crates/relatitor-core/src/fleet/compose/example.rs). The same IDs illustrate two different disputes here. D-17 has conflicting statuses and T-42 has competing assignees. See the [agent evidence example](../docs/agent-evidence.md) for replacement links and recorded retrievals.

## In tests

Tests find fixtures through `crates/relatitor-core/tests/support/mod.rs`:

```rust
mod support;

#[test]
fn reads_basic() {
    let Some(store) = support::fixture("basic") else {
        return; // skipped, with a message on stderr
    };
    // ... open `store` read-only ...
}
```

`support::fixture(name)` returns the directory store and `support::fixture_rl(name)` the `.rl` file. When a fixture has not been built, they print a line saying the test is skipped and how to build the fixtures, and return `None`.

Only the checks that compare with the CLI use `support::relate_cli()`. Like the app, it looks for `relate` on `PATH` first, then in the usual install folders. On macOS and Linux these are `~/.local/bin`, `~/.cargo/bin`, `/opt/homebrew/bin` and `/usr/local/bin`, in that order. On Windows it checks `%LOCALAPPDATA%\Programs\relate`. If the CLI is missing, the helper prints a skip message and returns `None`.

Set `RELATITOR_REQUIRE_FIXTURES=1` to make a missing fixture fail the test instead of skipping it. Set `RELATITOR_REQUIRE_RELATE_CLI=1` to make a missing `relate` CLI fail the CLI checks too.

CI builds the fixtures and requires them on macOS, Windows and Linux. After the build step it runs the example, then the tests with `RELATITOR_REQUIRE_FIXTURES=1`, so a broken fixture source fails the build step and a missing fixture fails the tests; neither can pass as a skip. The `relate` CLI is not installed on the runners, so only the CLI checks skip there. To do the same locally:

```sh
scripts/build-fixtures.sh
RELATITOR_REQUIRE_FIXTURES=1 cargo test --workspace
```

Tests never write to a fixture. A test that needs to change one copies it first.
