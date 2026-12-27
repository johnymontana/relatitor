# Relatitor in a browser

The read-only viewer (#90) uses GPUI on the page and Relate in a dedicated worker (#89). It opens multiple JSON `.rl` snapshots up to 32 MiB each within the [worker limits](#worker-ownership-and-limits). Files stay on the device. The viewer has no account, API key entry or model calls. Use desktop to convert other formats or to edit a store.

Start with [Inspect multiple Relate databases](quickstart.md) for a tested
two-catalogue comparison, an application that owns three databases and
a minimal worker and embed. See [measured resource limits](budgets.md)
and [package contents and restrictions](packages.md) before distributing builds.

![In Chrome, the browser viewer links Kim Stanley Robinson to three books and eight places. Five SET_IN arrows leave Red Mars.](../docs/screenshots/browser-query.png)

The [browser tour](../docs/tour.md#browser-viewer) opens a 7.7 MiB JSON copy of the desktop books catalogue in Chrome. This query returns the same eight rows and twelve nodes as the [desktop example](../docs/tour.md#query).

```cypher
MATCH (a:Author {name: 'Kim Stanley Robinson'})<-[w:WRITTEN_BY]-(b:Book)-[s:SET_IN]->(p:Place)
RETURN a, w, b, s, p LIMIT 25
```

To try the viewer without the archive, build the fixtures below and drop `fixtures/out/browser.rl` into the page. For your own data, use **Operate → Back up and convert** on the desktop. Choose a new `.rl` file and JSON, then check that the copy fits the 32 MiB limit. Editing and model features require the desktop app.

For [multi-agent review](../docs/tour.md#fleet-in-the-source-build), use the desktop source build. If you convert a saved composition to a JSON snapshot, you can query its stored `rt_sources`, `rt_status` and `rt_conflicts` properties in the viewer. The conflict list, field evidence and links to the original databases belong to the desktop workflow.

## Switch between databases

Choose or drop several files at once. Each gets a letter, even if two filenames match.
Select a database in the strip or focus its button and use Left, Right, Home or End.
Use Delete on that button or choose × to close it. A failed open has its own reason
and Retry button. Close a database to free a slot, then retry the waiting file.

Try `browser-a.rl` and `browser-b.rl` from the generated fixtures.
In **Query**, enter the following statement and put
`{"id":{"type":"INTEGER","value":2}}` in **Typed parameters**.

```cypher
MATCH (p:Place) WHERE id(p) = $id RETURN p LIMIT 1
```

Run it separately in each database. The inspector shows Earth in A and Mars (Planet)
in B. Switch back to restore the editor draft, parameters, last successful result,
lens and graph selection. A query can finish while you inspect another database.
Closing a database releases its worker and discards these session details.
Only **Keep a copy in this browser** persists a dropped file.

## Build and run

Start in the repository root. Use the pinned Rust toolchain, Node 22 or newer, and wasm-pack 0.15.1. wasm-pack uses the wasm-bindgen version in Cargo.lock. The viewer reuses the desktop NVL bundle. The browser tests use playwright-core. The published Relate dependency is described below.

```sh
rustup target add wasm32-unknown-unknown
cargo run --locked -p relatitor-core --example build_fixtures
npm ci --prefix crates/relatitor/web
cd web
npm ci --ignore-scripts
npm run build
npm test
python3 -m http.server 8000 --bind 127.0.0.1 --directory dist/site
```

The fixture builder recreates `fixtures/out/`. The test runs installed Chrome in a fresh profile with a temporary loopback server. Set `CHROME_PATH` to another Chromium executable when needed. For a manual check, open [the viewer](http://127.0.0.1:8000/). The Web viewer workflow uploads `viewer.zip` as the `relatitor-web-viewer` build artifact. Unzip it and serve that directory on HTTPS or localhost with `application/wasm` for all WebAssembly files. It contains no fixtures. See [browser packages](packages.md) for the typed SDK, embed loader and local builds.

- Drop `fixtures/out/browser.rl`. Overview counts 50 nodes and 120 relationships. Right-click a node, then choose **Show in Inspector**. Right-click empty space to fit the graph. Escape, a wheel gesture or a click outside closes the menu.
- Choose **Query**, run `MATCH (n:Person) RETURN n LIMIT 10`, and switch between Graph and Table. Select a result to inspect it. A write such as `CREATE (:Person)` is refused.
- **Explore** uses the node results of the last successful query or the overview sample. Try `browser-typed.rl` for Map and Time, `browser-vectors.rl` for Vectors and `browser-document.rl` for Reader. These views cover the returned data only. For desktop differences and tested platforms see [the architecture notes](../docs/architecture.md#the-browser-viewer).
- Only **Keep a copy in this browser** saves an original file in this origin's storage. **Open copy** reopens it. Clearing site data can remove the copy. Keep the original file.

See the [browser verification matrix](verification.md) for all CI commands, automated coverage and manual checks.

## Worker checks

To inspect the worker alone, run `python3 -m http.server 8001 --bind 127.0.0.1` from `web/` and open [the worker test page](http://127.0.0.1:8001/worker-test.html).

1. Drop `fixtures/out/browser.rl`. The page reports read-only access and Relate 1.6.0.
2. Run `MATCH (p:Person) RETURN count(p) AS total`. The typed integer is 30. Explain displays its plan. `CREATE (:Person)` is refused.
3. Choose **Keep a copy in this browser**, reload, select `browser.rl` and choose **Open copy**. The count is unchanged. Browser storage belongs to the current origin, including its port. Browser storage policies or clearing site data can remove it. Keep the original file.
4. Drop the ordinary Parquet `basic.rl` to see how to make a JSON copy. The worker also checks dropped and stored files against a 32 MiB limit before reading their contents.

## Session contract

Import `Session` from `session.js`. Each instance owns one dedicated worker. Await `open(file)` or `openStored(name)`, then `run(statement, params)` or `explain(statement, params)`. Parameters use the core's tagged values. `list()` lists this origin's copies. `keep()` writes the originally opened file once. `close()` terminates the worker and rejects queued requests.

```js
const result = await session.run("RETURN $n AS answer", {
  n: { type: "INTEGER", value: 42 }
});
console.log(result.rows[0][0]); // { type: "INTEGER", value: 42 }
```

Read-only access, safe mode, a 30 second statement timeout and the default 1,000 row display limit come from the core. JavaScript receives structured typed results with BigInt for integers beyond its safe number range. Use current Chrome on localhost or HTTPS for worker-only OPFS access. Other browsers have not been verified. See [the engine notes](../docs/architecture.md#the-browser-dependency) for limits and dependency provenance.

### Worker ownership and limits

The viewer uses `SnapshotPool` from `pool.js` to own local sessions. Call
`pool.open(file)` or `pool.open(savedName)` to reserve capacity. The returned
handle has a source identity, a `ready` promise, queued reads and `close()`.
A failed open, disconnected worker or 60 s worker watchdog releases the
reservation. Closing a handle cancels queued work and terminates its worker.
Keep the original File to retry with a new source identity. Call `pool.close()`
on final teardown.

The [resource budgets](budgets.md) allow four resident workers, three concurrent operations
and 64 MiB of aggregate snapshot input. Each source gets one turn at a time.
A saved copy reserves 32 MiB until the worker reports its actual size.
A capacity error asks you to release a source and retry. These limits bound
input and scheduling only. Decoded graphs and rendered results use additional
memory. The engine's 30 s statement timeout still applies.

## Published binding

The worker adapter for named stores uses the Apache-2.0 npm package
[@relate/relate-wasm 1.6.0](https://www.npmjs.com/package/@relate/relate-wasm/v/1.6.0).
The lockfile pins the tarball integrity. The site bundles its JS, trap detector,
read-only replacement for the storage snippet and Wasm under `dist/relate/`. File sessions do not import it.

The binding consumes ordinary JSON. Use tagged INTEGER, FLOAT, BOOLEAN, STRING,
NULL, LIST and MAP parameters. Construct other types in Cypher. The adapter
rejects unsupported inputs. Rust reads the raw envelope before JS can round
an ID. Column hints distinguish temporal values, UUIDs and paths. Nested
values without a domain tag, such as a date inside a list, retain their wire
representation (a string). Use a separate typed column to preserve that type.
A missing or unrecognized plan is an error on Explain.

A parse or read error and a 30 s timeout leave the session usable. A trap
requires a fresh worker. Both worker paths reject results exceeding 8 MiB
before transfer. For the published binding the raw envelope also has this
limit. Neither the transfer budget nor the first 1,000 displayed rows limits
the engine's allocations.

## Browser storage

Select **Copy** to inspect a saved snapshot, or **OPFS** for a named database.
Only this origin (scheme, host and port) is visible. Storage can be unavailable,
run out of quota or be evicted. Keep an independent original. A kept copy stays
at the time of import. Close and reopen an OPFS reader to see newer commits.
A busy database requires the owning writer to close before Retry. Alternatively,
the owner can [register its worker](live.md) and keep the writer open.

Discovery reads metadata for `relatitor/*.rl` and `relate/<name>/`. The upstream
1.6.0 snippet uses create-on-open even for read-only databases. At packaging
time we supply `readonly-opfs.js` at that import path instead. It requires
the existing catalog and all 64 slots, requests read-only sync handles and
refuses writes, truncation and flush. A missing or damaged store is never
initialized or repaired. Closing the dedicated worker releases its handles.
The original writer is separate from the static viewer. The local demo and
application SDK use it inside their own workers.

## Browser Fleet

Choose **Fleet** and **Refresh storage** to discover saved copies and named OPFS stores.
Listing, filtering, previewing and checking rows do not start database reads. Choose
**Open** to load one source. Use **Refresh catalog** to observe its counts, labels,
relationship types and schema facts again. Each fact reports its own coverage. A
failed refresh can leave a stale fact with its original observation time.

Choose **View sample graph** for the 200-row overview, or select a sample node
and **Inspect**. Follow a directed edge to inspect the neighbor. **Inspect in graph**
uses that source's own graph and inspector. Choose Overview to return to the sample.

Check open databases to review their letters and names. Filtering a checked
database out removes it from the selection. Reopening the same filename creates
a new session and requires selecting it again.

## Compare contents

Check two or more open databases in **Fleet** and choose **Contents**. Labels,
keys and types come from each catalog. The optional Overview sample previews
one node per label for small results. Review the field suggestions for each
source. A key absent from the catalog needs explicit acceptance for that row.
Choose **Compare contents**, then a pair. Tab to an original and press Enter
to inspect it. **Open in graph** uses the captured row in its own source.
Retry a failed read to keep the other observations and mappings.

Try `browser-a.rl`, `browser-b.rl` and `browser-c.rl` from the fixture builder.

- **Exact keys** on `Book.isbn` shows changed pages and C's duplicate and
  missing keys. **Normalized names** on `Place.name` ignores case and collapses
  whitespace. B contributes Mars (Planet).
- **Directed relationships** on `Book.title` and `Place.name` includes both
  directions. C reverses a SET_IN edge. Only participating nodes contribute
  keys. Each parallel edge counts separately.
- **Typed values** groups values by type and counts missing properties as NULL.
  The detail shows frequencies. A pair sharing only NULL has no percentage.
- **Vectors** compares `Book.embedding` by normalized title locally. The mean
  uses (cosine + 1) / 2 for unique names with finite, nonzero vectors of equal
  dimension. The optional model property compares stored text exactly. Different
  known models are excluded. Unknown compatibility stays visible. The metric
  shares desktop code and tests use a tolerance of 1e-10 percentage points.
  No embeddings are generated.

Other percentages divide the shared groups by their union. Unresolved groups
are excluded. Open **Executed read** to see the query, typed parameters and
time. Each source retains up to 200 rows, reading one more to detect truncation.
Truncated pairs have no overall score. Contents rejects responses above 1 MiB
and vector selections above 65,536 coordinates per source. Choose a narrower
label to reduce the input. These limits apply to returned data. They cannot
bound the engine's work.

## Compare schema

Use **Fleet → Schema → Compare selection** to line up catalog observations
from checked open databases. **Compare files…** also works with two through
eight local snapshots. It needs one free worker slot and reads files in order,
releasing each worker before opening the next. Letters in this matrix follow
the file picker order. An unreadable file keeps its column.

Change **Reference** to recalculate differences without reading the databases.
An exact count delta is the column minus the reference. Use arrow keys in the
matrix for each fact's coverage, timestamp and statement. Absent requires an
exact observation. A sample can only say that a field was not observed.
Unsupported metadata, stale facts and unavailable sources have separate
markers. Retry reads one column. Refresh all reads the entire set. Discard
releases the matrix and file references. Compare smaller groups if the combined
catalog exceeds 4 MiB or the matrix exceeds 2,000 rows.

## Query across

In Fleet, check both catalogue fixtures, then choose **Query across**. Confirm
the source letters before running. Use Ctrl+Enter or Command+Enter to run.

```cypher
MATCH (b:Book)-[r:SET_IN]->(p:Place)
RETURN b, r, p ORDER BY p.name LIMIT 25
```

Expect two rows from A and three from B. Add `WHERE p.name = $name` before
RETURN and put `{"name":"Mars"}` in Parameters for one from each. This
editor takes a JSON object. The core converts it to typed parameters for
each independent read. There is no shared transaction.

- **Stop** withdraws waiting work. Already running reads can finish under
  their own deadline. A late reply cannot replace the stopped result.
- Switch between **Grouped** and **Stacked**. Choose a source cell to see
  the typed row, or a node or relationship to inspect its source graph.
  Choose **Fleet** again to return to the same result.
- Check failures to retry only those original sessions and the original draft.
  The observation selector distinguishes runs by completion time. It keeps
  the previous result and most recent successful observation within a 24 MiB history budget.
- **Copy shown**, **CSV** and **JSON** include coverage and only loaded rows
  in expanded groups. CSV uses tagged JSON cells to retain types. Closed
  groups still contribute status and counts. Parameters and error payloads
  are omitted. Selected data can be sensitive. Review before exporting.
- The runner limits input from workers to 16 MiB per run, 256 data columns
  and 250,000 aligned cells. A limited source has its own outcome.

### Compare result graphs

After the query above, choose **Compare graphs**. Select a completed open
source for each pane. Fit, zoom, pan and inspect independently. On narrow
windows the panes stack. Tab to each table and use Up, Down, Home or End,
then Enter. Selecting a node or edge shows the original returned values.
No further read is needed.

Open **Link selections by key**. Enter `Book` and `isbn` on each side.
Choose **Add mapping** and enter `Place` and `name` on each side. Choose
**Link selections** to apply the mappings. Exact keys keep their types.
Normalized names lower-case text and collapse whitespace. Local IDs never
link records across sources. Selecting Red Mars highlights its counterpart.
Earth is #2 in A and #3 in B. Mars (Planet) in B has no counterpart in A.
For ambiguous keys, choose a candidate explicitly. Edges require mapped
endpoints in the same direction.

Each pane accepts at most 1,000 nodes and 2,000 relationships. Include both
endpoints in the query. Narrow large results with a filter or limit. A
truncated result only describes the rows shown. **Return to results**
releases both temporary graph pages. Reopening the same pair restores the
settled positions and camera while the observation and sessions are current.

### Overlay the pair

From Compare graphs, enter the Book and Place mappings above, then choose
**Overlay graphs**. A and B have four projected nodes and three directed
relationships. Inspect **Red Mars** to compare the page counts. The graph
uses label colours and text markers for shared, conflicting, unresolved and
one-sided records. Use the source checkboxes to hide or show contributions.
Inspecting a shared record still shows both originals. Use **Open original**
to return to that record in its own graph. Arrow keys move along the table
and Enter selects a row.

The projection has the same limits as one pane. Hide a source or narrow
the read if the union exceeds those limits. Edits to mappings and source
changes dismiss the overlay. It makes no persistent changes.

### Snapshot differences

Run the catalogue read above in **Query across**. Choose **Snapshot
differences**, select A and B and freeze the baseline and candidate. Map
Book by isbn and Place by name, then **Compare captures**. The extra place
and SET_IN edge are added. Select Red Mars to see the old and new page counts.
**Reverse sides** reverses the comparison and key mappings. Filter by a
change type to narrow both the table and the graph. A filtered edge keeps
its endpoints, marked as context when outside the filter.

You can freeze just one side, return to results, run a later query on the
same source and freeze the other side. The two slots keep independent typed
copies (8 MiB per side, 16 MiB combined including mappings) until you replace
or discard them or close the page. Capture details include statement,
parameters, columns, timestamp, source identity and coverage. Inspecting
frozen records never queries a database. Discarding a slot leaves Query
across's separate recent observation list unchanged.

Differences describe graph elements in returned rows. Include both endpoints
for each relationship. Different query text, parameters or columns make
results incompatible. Partial, stale and failed captures cannot establish
deletion. Missing keys remain unresolved. Duplicate matches stay ambiguous.

## Live inspection

Try the [three-worker launch review](playground.md) through the
[embedded inspector](embed.md) or [Chrome panel](extension.md). Use the
[owner SDK](sdk.md) for [read grants](live.md), [commit notifications](changes.md)
and [opt-in traces](trace.md). The [wire protocol](protocol.md) describes
the messages and trust boundaries. See [recovery steps](quickstart.md#limits-privacy-and-recovery)
for storage, origin, CSP, consent and connection failures.
