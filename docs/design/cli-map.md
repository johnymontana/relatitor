# From the Relate CLI to the app

The table maps database actions to Relate v1.6.0 commands and procedures (ADR-0007). [App-only actions](#actions-that-change-only-the-apps-view) have a separate table.

This map covers `main`. The milestone column preserves the original plan. See the [roadmap](../../ROADMAP.md) for changes since v0.3.1 and [Architecture](../architecture.md) for implementation and verification by area.

Opening a snapshot, reading the Overview catalog and running or planning a query all involve Relate. Navigation, panels and theme controls belong to the shell (#11). The developer modes `--selftest`, `--key-probe`, `--popup-probe` and `--gallery` are outside the action registry. The status bar shows `ENGINE_VERSION` from the build (ADR-0049).

| Relate | In Relatitor | Milestone |
|---|---|---|
| `db.schema.* · SHOW INDEXES · SHOW CONSTRAINTS · MATCH` | Fleet Compare (`fleet.compare`, #79). Load read-only snapshots of two to eight databases, compare counts, labels and types, properties, indexes and constraints. A locked or failed column keeps available checkpoint facts. | M5 |
| `db.schema.* · SHOW INDEXES · SHOW CONSTRAINTS · MATCH` | Retry an unavailable schema in Contents (#668). The row button retries that store. The palette action `fleet.retry_comparison` retries the first unavailable store. Review its fields before comparing. | M5 |
| `relate query --read-only` | Compare contents (`fleet.run_comparison`, #80, #668, #709, #710). Recheck the chosen fields with `db.schema.nodeTypeProperties()` in each participating snapshot. Show statements and parameters per database, including zero statements for skipped stores. Distinguish empty sets, NULL-only matches, excluded vectors and unavailable reads from measured scores. | M5 |
| `relate query --read-only` | Query across (`fleet.run_across`, #81, #665, #669, #673). Run one parameterized statement on checked stores under the default guardrails in independent snapshots. Stack the typed results with each source's letter and context name from the run. Count data rows separately from per-store outcomes. | M5 |
| `relate clone` | Preview and confirm timestamped backups from Fleet with `fleet.backup` (#82) | M5 |
| `.checkpoint` | Preview and confirm one writer lease at a time with `fleet.checkpoint` (#82) | M5 |
| `CREATE · db.ontology.set · MATCH` | From empty Fleet, `fleet.try_example` builds three temporary 2.4 databases and searches locally for “export API”. The guided review stages a note and link in memory (#682). | Fleet |
| `relate query --read-only` | Review both context names and record IDs in Compare (#680). Check the selected destination task and map a linked clarification to three distinct string properties on the note type (`fleet.clarify`, #679). Choosing properties changes only the local draft. The destination's Edit and Review controls handle the separate write. | Fleet |
| `relate query --read-only` | Search local text and follow relationships (`fleet.search_local`). Jump to match and Show coverage use the displayed results locally (#671). In Compare, inspect the routes to each node in its snapshot and choose one for citation using the local results (#666). | Fleet |
| `relate query --read-only` | Search selected uncovered fields in one context with the current text (`fleet.search_fields`, #670). | Fleet |
| `relate query --read-only` | [Recorded retrievals](screens.md#recorded-retrievals) (`fleet.check_retrievals`, #705) checks an explicit event mapping against one verified source. Opening an event in Explore rechecks the event, directed link and target. | Fleet |
| `relate query --read-only` | Check local indexes and review the OpenAI embedding request separately (`fleet.review_meaning`) before a combined search. | Fleet |
| `relate query --read-only` | [Find references](screens.md#find-references-to-a-decision) (`fleet.find_references`, #707) checks recorded replacements in the original store and task citations in each selected store. **Open source in graph** rechecks the original decision. The review is read-only. | Fleet |
| `relate query --read-only · CREATE · relate clone` | [Compose](screens.md#compose-stores) (`fleet.compose`) reads snapshots in one ontology group. Optional semantic matching sends reviewed names to OpenAI only after approval. `CREATE` populates a temporary graph with `rt_sources`, `rt_status` and, where needed, `rt_conflicts` as JSON text. Conflict review and field inspection use that snapshot. **Save as .rl…** clones it. | Fleet |
| `relate query --read-only` | [Mark reviewed](screens.md#since-review) (`fleet.mark_reviewed`, #704) saves the previewed database’s verified checkpoint in settings. It saves local node IDs only if the complete set fits within 1,024 entries. | Fleet |
| `relate query --read-only` | Read additions checks the previewed store for node IDs absent at review and shows evidence from the same snapshot (`fleet.read_additions`, #704). | Fleet |
| `db.ontology.get` | Review the selected paths and check their stored ontology names in read-only snapshots (`fleet.check_names`, AF22). | Fleet |
| `db.ontology.set` | `fleet.ontology` shows a separate diff before confirming one document for several stores (#82). | M5 |
| `relate info` | Headline numbers when a database is opened (M1). Fleet registry (#76) and preview panel (M5). The registry reads the last checkpoint without opening a session. Its label names are limited to those in the catalog. Layout, codec, size, counts, index and constraint catalog, all read without opening the store. Counts and the catalog are there only for Parquet stores, not JSON or Markdown codec stores. Built: the Overview's headline tiles show the totals, indexes and constraints from the cold read at once, and the size on disk from file metadata; for a JSON or Markdown codec store they read "unknown" until the store is counted. | M1, M5 |
| `relate query --csv · --json` | Copy and export a result. Built (issue #25): in the Query tab's Table view, Export CSV (the action `table.export_csv`) writes the kept rows, in the order shown, as `relate query --csv` writes them: the same cell text, RFC 4180 quoting, a tab as `\t`, and a `'` before a cell that starts with `=`, `+`, `-`, `@` or a carriage return. The app makes the file itself; it does not run the CLI. Export JSON (`table.export_json`) writes an array of objects keyed by column, each value typed as the Raw tab shows it, not the shape `relate query --json` writes. Copy (⌘C in the table, `table.copy`) puts the selected cell's text, or the selected rows as TSV under a header, on the clipboard. A result the row limit cut copies and exports the rows kept, and says so (ADR-0048). | M1 |
| `relate clone` | `edit.create_backup` copies the directory to the reviewed path and checks both counts before a separate Commit (#721). | M4 |
| `OpenMode::ReadOnly` | `edit.open_backup` opens the verified pre-commit copy from the receipt (#721). | M4 |
| `MATCH … WHERE id(n) = $id · bounded neighbours` | `edit.inspect_committed` reads a surviving node or relationship from the current receipt page in the inspector (#713). | M4 |
| `MATCH … WHERE id(n) = $id · bounded neighbours` | The inspector (issue #31). Built: selecting a node reads it by id (`MATCH (n) WHERE id(n) = $id RETURN n LIMIT 1`), counts its relationships by type and direction (with `LIMIT $groups`, 200), and reads each group's neighbours 50 at a time with `ORDER BY id(r) SKIP $skip LIMIT $limit`; Show more reads the next 50. A relationship is read with its two ends. Every value is a parameter, and each statement runs under the session's safe mode and the default 30 s timeout. Labels and relationship types come from the catalog the Overview loads. Expand neighbours (issue #33, `graph.expand`, the graph tools, a double click on a node, and each relationship group's Expand button in the inspector) reads the node by id, then its relationships and the nodes at their other ends with `MATCH (n)-[r]-(m) WHERE id(n) = $id WITH DISTINCT r, m RETURN r, m ORDER BY id(r) LIMIT $limit` (a group adds `AND type(r) = $type` and its direction), capped at 100, with the Query tab's timeout and the session's safe mode; it adds them to the Query graph's view, never to the store. | M1 |
| ``MATCH (n:`Label`) RETURN n LIMIT 25 · bounded sample`` | The Query sidebar's labels and relationship types (issue #34). Built: a click on a label loads ``MATCH (n:`Label`) RETURN n LIMIT 25`` into the editor and runs it under the tab's guardrails, as Run does; a click on a type loads ``MATCH (a)-[r:`TYPE`]->(b) RETURN a, r, b LIMIT 25``. The name is quoted by the core, since a label cannot be a parameter, and 25 is a constant the core writes (provisional). Option-click inserts `:Label` at the editor's cursor and runs nothing. The labels, types and their counts are the catalog the Overview loads (`db.schema.*` and the counts), so they match it. | M1 |
| `relate query · --param · --mode envelope` | The query workspace. The envelope's column types drive typed result tables. Built: the Query tab runs the statement in its editor with Run (⌘↵, the action `query.run`); its Params panel passes typed values as parameters, and a `$name` with no value is reported before anything runs. Stop (the action `query.stop`) is the engine's cancel token, like Ctrl-C in `relate query`: it shows Stopping until the engine returns. A second statement while one runs is refused, not queued. | M1 |
| `db.ontology.get · db.schema.* · SHOW INDEXES · MATCH` | `ask.review_context` previews the next Ask request locally with the current sharing choices (#701). | M3 |
| `EXPLAIN` | `ask.review_write` resolves Ask write targets in edit mode and opens the review without committing (#72). | M4 |
| `EXPLAIN` | `ask.send` (⌘Enter or Ctrl+Enter in the focused question field, #700) plans a generated statement and runs it only after clean validation as a read. Query corrections stop after planning. Any write awaits review. | M3 |
| `EXPLAIN · PROFILE · notifications` | A Plan tab with each notification and its remedy shown beside the query. Also the validation step behind Ask. Built: Explain (the action `query.explain`) plans the statement without running it; Profile (the action `query.profile`) runs it with `PROFILE` in front. The Plan view (#27) draws the operator tree with estimated rows, and for Profile the rows, db hits and time of each operator, beside the notifications with their severity, description and remedy; an operator a notification names is marked "Warning". A remedy that is a statement (such as `CREATE INDEX`) can be copied into the editor or to the clipboard and is never run. | M1 |
| `EXPLAIN, then relate query` | The library of saved queries, kept for every database (issue #54). Built: the Query sidebar's Library section runs a library query (its row's Run, or the action `library.run` for the one last loaded) by loading it into the editor and planning it with `EXPLAIN` first, on a runner of its own, under the tab's guardrails and timeout. A plan with no warning runs through Run, as `relate query` does. A warning, such as the engine's unknown label, type or property, shows a card with each notification's title and code, and nothing runs until Run anyway. When safe mode will not plan a read with no `LIMIT`, the card says it cannot check and why, and offers Run anyway. A check that fails shows the failure and runs nothing. A database's own saved statements are not checked. | M2 |
| `--read-only[=snapshot\|live]` | The default way to open. Live follows another process's commits as they land. Built: the action `database.open` (⌘O, the open dialog), drops on the window, command-line paths and the recents open a snapshot; the action `database.toggle_live`, or a click on the mode pill, switches a directory store between a snapshot and live. | M1 |
| `--safe · --timeout · --max-rows` | Guardrail switches in the query toolbar. The timeout is always on; the row limit is a display limit (ADR-0048). Built: pills for the timeout (`Timeout 30 s`, presets and a field, no way to turn it off), safe mode (`Safe mode on`, which reopens the store and refreshes the snapshot when changed, refused while a statement runs) and the row limit (`Show first 1,000 rows`, or `Show all rows` after the All rows choice, which keeps every row; memory use is then bounded only by the timeout), each changed in a popover. Defaults come from the app settings. | M1 |
| `db.schema.nodeTypeProperties · db.schema.relTypeProperties · bounded MATCH` | Schema tab property profiles. Built (issue #20): the Schema tab lists every property of every label and relationship type from the catalog the Overview loads, with the types `db.schema.nodeTypeProperties()` and `db.schema.relTypeProperties()` report (a property with values of two types lists both), mandatory or not, and marks: indexed, constrained, mixed types, and date stored as text once profiled. Long property names and observed types wrap in the row, including each reported `NOT NULL` qualifier (#697). A Profile button per row runs bounded statements of the form ``MATCH (n:`Label`) WITH n LIMIT $sample WITH n[$property] AS v ...``, the property name always a parameter, under the session's safe mode and the default timeout: the share of a sample of up to 10,000 nodes or relationships that have it, distinct values up to 1,000, the range of numbers and dates, the length range of strings, whether a sample of 200 strings reads as ISO dates, and the dimension and sparsity of a sample of 100 vectors. One profile at a time, with Stop. Filter by label or type, and search by property name. | M1 |
| `db.schema.* · SHOW INDEXES · SHOW CONSTRAINTS · db.stats.retrieve` | Overview and Schema tabs, property profiles, the findings list. Built: the Overview counts labels and relationship types, lists indexes by kind and constraints, and shows the catalog-level findings, each with a statement that opens in Query. The action `overview.reload` runs it all again. The background checks (#98) share a bounded sample per label and open evidence by matching the example ids as parameters. The vector dimension check reads `SHOW INDEXES YIELD name, type, options`, where Relate 1.6.0 gives a vector index's dimension. `db.stats.retrieve` carries no counts in Relate 1.6.0 and is not used. | M1 |
| `CALL db.schema.visualization($synthesize)` | The schema graph on the Overview and the local starter questions in Ask share observed endpoints with `$synthesize` set to false (#19, #722). Overview reads under the session’s safe mode with the default timeout and draws labels as nodes and relationship types as edges. The action `overview.reload` reads it again. | M1 |
| `--namespace · SHOW SETTINGS` | Namespace switcher and a settings viewer. Built: the namespace pill in the query toolbar lists the namespaces the store reports with `SHOW DATABASES`, in its order (`neo4j`, `system`, and `system_ontologies`, which says "ontology preview on" when the preview is on; every namespace the app knows until the list is read), and a click switches to one. Its popover also holds the engine settings viewer: `SHOW SETTINGS`, read-only, with a search field, each setting's value and its default when different, and an icon with "preview on" beside a preview feature that is on. Both are read once, when the Query tab is made, under the default 30 s timeout and the session's own safe mode. The action `show.settings` opens that popover. The same viewer also shows in the Operate tab's Limits and durability panel (issue #232), under the headline settings and the preview features that are on, read when the panel is first shown and again after the store is reopened. | M1 |
| `SHOW DATABASES` | The namespaces a store has. Built: the action `show.databases` loads the statement into the Query tab and runs it under the tab's guardrails, in the namespace the pill shows. | M1 |
| `SHOW FUNCTIONS · SHOW PROCEDURES` | The functions and procedures the engine offers. Built: the actions `show.functions` and `show.procedures` load the statement into the Query tab and run it. `show.indexes` (`SHOW INDEXES`) and `show.constraints` (`SHOW CONSTRAINTS`) do the same. | M1 |
| `db.ontology.get · MATCH · valueType` | `ontology.drift` compares a validated draft with data. Overview checks the stored document. Each finding opens a bounded evidence query with parameters (#83). | M5 |
| `db.ontology.set($ontology)` | `ontology.save` opens a review of type, property and YAML changes. Only confirmation writes, for a draft or a restore (#64). | M3 |
| `db.schema.* · SHOW CONSTRAINTS` | `ontology.from_schema` makes an unsaved draft from observed definitions and endpoints. `ontology.from_data` asks the configured model to suggest descriptions and aliases after showing what leaves the device (#65). | M3 |
| `db.ontology.get · set · drop · apply` | The Ontology tab (#63) reads the stored YAML for a local graph and editor. Built in core (#62) with the preview enabled at open. Save uses `set($ontology)` for reviewed YAML, including a draft read from a file. `drop()` removes the document. A separate `apply()` replaces the graph type with constraints from the stored document. Each takes the writer lease for one confirmed edit. | M3 |
| `Vector and fulltext indexes · SEARCH` | Find similar, a search box that uses fulltext indexes, vector health badges. Built (issue #52): Find similar in the inspector (the action `inspector.find_similar`) runs `db.index.vector.queryNodes` with the selected node's own vector, `MATCH (n) WHERE id(n) = $id WITH n LIMIT 1 CALL db.index.vector.queryNodes($index, $k, n[$property]) YIELD node, score WITH node, score WHERE id(node) <> $id RETURN node, score ORDER BY score DESC, id(node) LIMIT $limit`, with the node's id, the index name, the property and the counts as parameters; the count is the person's, from 5 to 100 (default 10), and `$k` is one more so the node itself can be left out. It runs as a background read with the default 30 s timeout and the session's safe mode, which it passes. Scores are Relate's rebounded cosine, `(cos + 1) / 2`: 1.0 identical, 0.5 orthogonal, 0 opposite. `SEARCH` is not used: Relate 1.6.0 marks `queryNodes` deprecated in its favour, but `SEARCH` needs the index name written into the statement, which a parameter cannot give. The search box over fulltext indexes is built as the command palette's Nodes group (issue #53): it runs `CALL db.index.fulltext.queryNodes($index, $text) YIELD node, score RETURN node, score ORDER BY score DESC, id(node) LIMIT $limit` for each fulltext index on nodes, with the index name, the typed text made into an index query (its query syntax escaped, the last word also as a prefix) and the cap of 20 as parameters; with no fulltext index it runs the filter compiler's text match, `MATCH (n:Label) WHERE toLower(toString(n[$textProperty])) CONTAINS toLower($text) RETURN n LIMIT $limit`, on a name-like property of each of the eight largest labels, at most 25 nodes each. All of a search runs in one background read with the default timeout and the session's safe mode. `SEARCH` works for fulltext indexes in 1.6.0 but needs the index name in the statement, so the procedure is used here too. | M2 |
| `point() · point.withinBBox · point.distance · point indexes` | Map shading (#96, `explore.map_shade`, `explore.map_shade_countries`, `explore.map_shade_states`). Count WGS-84 points per region in the app. Map polygon search (#95, `explore.map_draw_polygon`, `explore.map_close_polygon`). Read bounding-box candidates by id and test each in the app. Enter closes the outline when the map has focus. Coordinates accepts typed values for Box, Circle and Polygon through the same area filter (#719). A drawn box or circle becomes one of the two predicates. A polygon is narrowed by its bounding box and finished in the app. Built (issue #41, core only): the filter compiler writes `point.withinBBox` for a box and `point.distance` for a radius, with the coordinates as parameters; a polygon becomes its bounding box and is marked for the app's second step. Built (issue #50): the Map lens's Box and Circle tools (actions `explore.map_draw_box` and `explore.map_draw_circle`) draw a box or a circle, with handles to move and resize it, that becomes the shared filter's area, so every lens honours it; a box across the antimeridian is split into two `point.withinBBox` joined by `OR`, with the edges 180 and -180 as parameters. | M2 |
| `date() · datetime() · duration · date.truncate` | The Time lens, the date picker and the Map lens’s monthly brush (#415). Counts per day, week or month are grouped in Cypher. The brush can follow one relationship to a dated node and filters places with `EXISTS`. Built (issue #41, core only): the filter compiler writes a half-open date range (`>= $from AND < $to`) and counts per day, ISO week, month or year with `date.truncate($grain, ...)`, the unit passed as a parameter. | M2 |
| `MATCH` | `reader.compare` reads chunks from other open sessions by position or text. It compares entities and directed relationships against the stored extraction and groups unmatched stores (#717, #696). The Reader follows next-chunk links and reads incident relationships before staging a merge (#94). | M6 |
| `id(n) IN $ids` | `vectors.graph` opens the selected nodes in Query (#92). | M6 |
| `id(n) IN $ids · UNWIND $selection.hits` | `vectors.table` opens ids, labels and properties for points, groups and lassos. For selected neighbours it matches each hit by id and returns rank, score and node in rank order with `LIMIT $limit` (#92, #695). | M6 |
| `SHOW INDEXES · db.ontology.get · MATCH` | `vectors.meaning` reads the declared index dimension and local model metadata. Opening the search sends nothing to OpenAI (#93). | M6 |
| `db.index.vector.queryNodes` | `vectors.submit_meaning` sends the typed text to OpenAI for embedding, checks the dimension and uses the vector as a parameter to rank nodes locally (#93). | M6 |
| `vector.similarity.cosine · db.index.vector.queryNodes` | The Vectors lens (#92) shows the filtered projection, then uses Find similar on the full indexed vectors for a selected node. | M6 |
| `OpenMode::Writable` | Edit in the database header or `database.toggle_edit` takes the writer lease. Leaving releases it and returns to the previous read mode (#66). For an unbootstrapped vault, the header shows Why read-only? and the command opens the same explanation without requesting a writer. Back up and convert opens the `operate.back_up` panel (#715). The status bar shows an edit refusal only for that open database (#716). | M4 |
| `e[$source] AS original` | `edit.convert_dates` previews one inferred property by id, original value and property names on all nodes with a label or relationships of a type. Each valid date becomes one parameterized SET in a single group for review (#74). | M4 |
| `RETURN DISTINCT id(n)` | `edit.bulk_filter` explicitly chooses All filtered and reads every matching node id under the current Explore filter for preview and staging (#71, #686). | M4 |
| `MATCH (n) WHERE id(n) IN $ids OPTIONAL MATCH (n)-[r]-()` | Before confirming a bulk detach delete and in Review, count additional relationships by id and show types and sample endpoints (#685). | M4 |
| `.begin · .commit · .rollback · .checkpoint` | `edit.commit` commits the reviewed changes (#72). The core compiles each staged edit to one parameterized statement, resolves temporary ids in one transaction and rolls it back on any failure. An optional checkpoint precedes the transaction (#67). | M4 |
| `relate clone · --to-snapshot-format` | Back up, duplicate, move between directory and .rl, convert between Parquet, JSON and Markdown. Built (issue #56): the Operate tab's Back up and convert panel copies the database showing with the embedded engine's clone (`relate::Database::clone`, the API behind `relate clone`), not the CLI. It shows the equivalent command, `relate clone [--to-snapshot-format parquet\|json\|markdown] SOURCE TARGET`, with Copy; the form follows the target's `.rl` suffix. This build offers every format into a directory and into a `.rl` file; a Markdown copy is refused by the engine unless every node has a unique `name`. While the copy runs the panel shows the time passed; the engine's clone has no progress and no stop. Afterwards the source and the copy are opened read-only and counted (`MATCH (n) RETURN count(n)`, `MATCH ()-[r]->() RETURN count(r)`, under the background timeout) and the panel says whether the counts match. An existing target is never overwritten: the panel says so before anything is written and offers the next free name. The action `operate.back_up` shows the panel. | M2 |
| `POST /db/neo4j/query/v2/tx` | A locked store offers `database.connect_served` (#78). Type the HTTP port on 127.0.0.1 and optionally a credential. Each statement runs in a managed READ transaction, then rolls back. Disconnect closes the database. | M5 |
| `Markdown vault stores` | Open the folder with the equivalent of `relate query -d <folder> --read-only`. Unbootstrapped notes and committed ontologies load in memory without changing the folder. Fleet shows the bootstrap state and the inspector shows the full note body (#84). | M5 |
| `relate serve --bolt · --http · --mcp` | Serve switches per database, a connection string to copy, a handoff to Neo4j Browser or an MCP host. Built (issue #332): the Operate tab's Serve panel runs `relate serve --database PATH --host 127.0.0.1 [--bolt P] [--http P] [--mcp P] [--read-only]` through the installed CLI and the core's supervisor, each value its own argument, and shows that command with the credential's variable named: `RELATE_AUTH=<secret> relate serve …`, with the full path of the CLI found in place of `relate` once it is known (issue #460). The credential, `relatitor:` and 32 random bytes as base64url, is made by the app on the first Start, kept in the system keychain and given to the child only in `RELATE_AUTH` (ADR-0053), so serve writes no `<dir>.auth-token` file; the panel shows it masked, with Show, Copy and New credential. Read-only by default; read-write (no `--read-only`) asks first, then the child holds the writer lease and the app follows the store live (ADR-0054); a `.rl` file is served read-only only. Readiness is a TCP connect to each port on loopback. The panel shows the status and the last lines of the log, stops the child on Stop, on closing the database and on quit, never restarts it, and offers snippets to copy for Bolt, Neo4j Browser, the Python driver, the HTTP Query API (`/db/neo4j/query/v2`) and an MCP host (HTTP, or `--mcp stdio --read-only`), each with `<credential>` in place of the credential. Only 127.0.0.1 is offered; unauthenticated serving beyond loopback is refused. The action `operate.serve` shows the panel and starts nothing. | M2 |
| `relate import · --check` | Import wizard (`operate.import`, #85, #703). Set roles, names, types and skipped columns in the sample table or advanced header. Check the prepared CSV or Parquet copies with `--check --json`, then confirm import into a new store. | M6 |
| `relate pull · relate push --dry-run` | Sync with Neo4j or Aura (`operate.sync`, #86). Review the pull command or the local JSON dry run before confirming a push. | M6 |
| `relate run · relate extension` | Extensions (`operate.extensions`, #87). List local packages, review their arguments and run into a new database. | M6 |
| `relate query --max-traversal-depth · --logical-graph-size-limit · --expression-memory-limit · --concurrent-logical-workspace-limit · --timeout · --max-rows` | `operate.limits` adjusts a local reader’s opening limits and Query’s timeout and row display limit (#88). | M6 |
| `relate --version --json · relate upgrade --check · relate skill check` | The status bar shows the embedded version and checks the CLI version in the background (#88). Relate 1.6.0 supplies no machine output for the two tool checks. Both statuses read “unknown” and the tooltips give the manual commands. | M6 |
| `relate query --read-only --safe` | Browser viewer (#90, #757). Open or drop several JSON snapshots, switch or close individual sessions, count nodes and relationships, run the sample or a statement from Query with typed JSON parameters, and inspect its results. Explore and Fit use those results. Keep a copy saves the original file in the browser only. | M6 |
| `relate query --read-only --safe` | Browser Contents (#766). Read mapped labels or directed edges from checked snapshots with bound parameters. Review typed keys, normalized names, frequencies and local vector scores. Retry one failed read. Inspect an original in its own graph using the captured row. | M6 |
| `relate query --read-only --safe` | Browser Schema (#764). Compare two to eight catalog snapshots, change reference and inspect coverage with arrow keys. Retry one column or refresh all. | M6 |
| `relate query --read-only --safe` | Browser app registrations (#772). Review host capabilities, attach selected sources, refresh live facts and optionally Explain the current draft. Close and detach release viewer access only. | M6 |
| `relate query --read-only --safe` | [Live changes](../../web/changes.md) (#777). Opt in per browser source to refresh only the built-in overview and catalog on SDK commits. Worker change notifications have no CLI equivalent. | M6 |
| `relate query --read-only --safe` | Browser Fleet (#761). List storage metadata without opening databases. Open a source or refresh its catalog for counts and schema facts. Inspect a sample node and up to 50 incident edges through parameterized reads. Filtering and reviewing checked sources are local actions. | M6 |
| `relate query --read-only --safe` | Browser Query across (#763). Run one statement per reviewed session with a typed parameter map. Stack, group, stop, inspect, retry selected failures and copy or export shown rows locally. | M6 |

## Rows with no published crate

The app embeds the Relate engine crates (ADR-0005, ADR-0045), and most rows above are reached through them. Relate 1.6.0 publishes no crate for these, so only the `relate` CLI offers them today:

- `relate serve` (Bolt, HTTP, MCP)
- `relate import` (CSV and Parquet)
- `relate pull` and `relate push`
- `relate run` and `relate extension`
- `relate upgrade --check` and `relate skill check`

The app uses the installed `relate` CLI through a small trait in the core when the command offers machine output (ADR-0046). It checks `relate --version` against the engine version and reports a mismatch, reads only machine output (`--json` or `--mode envelope`), passes values as arguments, never interpolated, and serves on loopback only (ADR-0040).

`--max-rows` is a CLI flag, not an engine option. The app keeps the row limit itself, after the engine has produced every row, so it is a display limit ("Show first N rows"), not protection. All rows keeps every row; memory use is then bounded only by the statement timeout, which is always on (ADR-0048).

## Actions that change only the app's view

These actions change what the window shows and run nothing in Relate, so they map to no Relate command (ADR-0007). Every action, these included, is registered in `crates/relatitor/src/shell/registry.rs`, and a test checks that each registered action has its row in this file. Shortcuts are written for macOS; on Windows and Linux ⌘ is Ctrl and ⌥ is Alt.

Browser DevTools → Relatitor panel (#776) mounts the shared browser-only workbench. Database reads use the same Fleet, Query across and Compare controls documented above. Hiding or closing the panel releases its read session.

Browser DevTools → Connect (#775) pairs an explicitly enabled localhost application with the inspected tab. Disconnect and Retry manage only the inspection session. These controls run no CLI commands.

Browser Query across → Compare graphs (#767) is a browser-only view of completed results. Choose a pair, fit or zoom one graph, inspect a record or link selections by explicit keys. These controls issue no query and have no desktop palette binding.

### Shell and palette

| Action id | Title | Shortcut |
|---|---|---|
| `database.next_edit_problem` | Reveal the next staged problem and its field in Review (#73, #684, #687) | none |
| `database.previous_edit_problem` | Reveal the previous staged problem and its field in Review (#687) | none |
| `fleet.maintenance` | Review actions for selected Fleet databases (#82) | none |
| `fleet.next_ontology_removal` | Jump to the next removal for the current Copy ontology destination (#711) | none |
| `fleet.toggle_ontology_diff` | Switch between grouped changes and the YAML line diff for that destination (#711) | none |
| `shell.show_overview` | Show the Overview tab | ⌘1 |
| `shell.show_query` | Show the Query tab | ⌘2 |
| `query.explain_failure` | Open a masked, editable copy of the failed attempt in Ask (#723) | none |
| `ask.cancel_correction` | Cancel a Query correction and return to the original Ask draft (#723) | none |
| `ask.replace_in_editor` | Load a checked correction into the Query editor as one undoable edit (#723) | none |
| `ask.new` | Clear the question, trace and follow-up context of the selected database | none |
| `ask.stop` | Stop the active Ask request | none |
| `ask.toggle_starter_schema` | Show or hide the cached schema behind the starter questions in the Ask tab. Choosing a question appends it to the draft without sending (#722). | none |
| `shell.show_ask` | Show the Ask tab. Expand to tab in the rail also closes the panel and focuses the draft (#700). | ⌘3 |
| `shell.show_explore` | Show the Explore tab | ⌘4 |
| `shell.show_ontology` | Show the Ontology tab | ⌘5 |
| `ontology.history` | View or refresh local ontology history. Preview a version, then compare its model and YAML with the stored document before confirming a restore. | — |
| `ontology.validate` | Validate the draft in the Ontology tab | ⌘Enter with the YAML editor focused |
| `shell.show_schema` | Show the Schema tab | ⌘6 |
| `shell.show_operate` | Show the Operate tab | ⌘7 |
| `shell.next_tab` | Show the next database tab | Ctrl+Tab, ⌥⌘→ |
| `shell.previous_tab` | Show the previous database tab | Ctrl+Shift+Tab, ⌥⌘← |
| `fleet.reset_demo` | Discard the demo stage and remove its three temporary stores (#682) | none |
| `fleet.watch_folder` | Add a watched folder | none |
| `fleet.reveal` | Reveal the previewed database | none |
| `fleet.toggle_target` | Toggle the focused database or all matching members of its group (#667) | Space in the Fleet table |
| `fleet.activate_entry` | Preview the focused database or toggle a group’s expansion (#667) | Enter in the Fleet table |
| `fleet.search_contexts` | Preview selected contexts and paths for search | none |
| `fleet.review_handoff` | [Review a cited handoff](screens.md#copy-a-cited-handoff) (#706). Opening the draft is local. The separate **Copy handoff** button rechecks the cited records in read-only snapshots before copying the preview. | none |
| `fleet.stop_search` | Stop Fleet search and keep completed results | none |
| `fleet.use_selection` | Use the selected source passage as the local clarification excerpt (#678) | none |
| `fleet.restore_source` | Restore the starting excerpt for this source property (#678) | none |
| `fleet.tag` | Tag selected databases | none |
| `fleet.edit_name` | Focus the context name field for the previewed database | none |
| `fleet.reset_name` | Return to the name suggested from the database path | none |
| `fleet.since_review` | Hide or show rows whose checkpoint matches the last local review (#704) | none |
| `fleet.clear_reviews` | Review the number of saved baselines before clearing local review history (#704) | none |
| `fleet.group_filename` | Group by filename | none |
| `fleet.group_ontology` | Group by cached ontology name and show each database’s version (#681) | none |
| `fleet.compare_contents` | Choose fields from each loaded schema or type them. Review unobserved keys per row before comparing (#710). | none |
| `fleet.switch_to_writer` | Switch to the first verified local editor in the comparison. Each row's Switch to database button goes to that editor (#672). | none |
| `fleet.stop_comparison` | Stop content comparison reads | none |
| `fleet.comparison_queries` | Show the statements and parameters for the comparison | none |
| `fleet.query_across` | Choose query targets. On a failed read, Details shows the reason. Copy puts the database name and explanation on the clipboard. Safe-mode refusals include a bounded example (#669). | none |
| `fleet.stop_across` | Cancel queued and active fleet reads | none |
| `fleet.group_across` | Group results by database with the same source letters and context names. Enter or Space on a heading hides or shows its rows. Each problem keeps one status line in either view (#674). | none |
| `fleet.export_across` | Review a completed Query across run, copy checked rows as TSV or export all shown rows as CSV or JSON with source coverage. Include database paths only by request (#675). | none |
| `shell.show_fleet` | Show fleet home | none |
| `shell.show_database` | Show the current database | none |
| `shell.show_settings` | Show the settings page | ⌘, |
| `app.about` | About Relatitor (shows the settings page; its About section lists the versions and credits) | none |
| `app.image_settings` | Review the active database’s opt-in to load HTTPS previews. A thumbnail click opens the larger view (#99). | none |
| `app.clear_image_cache` | Clear cached images for every database in this settings folder (#99). | none |
| `app.limit_defaults` | Save opening limits and Query defaults for new local sessions in Settings (#88). | none |
| `app.model_settings` | Set up the model provider, API key and model. In Ask, Add API key and Choose model focus the missing field. Back to Ask returns to the draft. Retry repeats the local keychain check (#699). Test lists models directly from the provider. Choose sharing settings per database. | none |
| `palette.open` | Open the command palette. Browse all available actions followed by up to 200 other entries. Typing returns up to 200 ranked matches. Node results appear separately. | ⌘K |
| `app.theme_auto` | Follow the system theme (the Settings switch's Auto; the choice is saved in the app's settings store) | none |
| `app.theme_dark` | Use the dark theme | none |
| `app.theme_light` | Use the light theme | none |
| `app.show_shortcuts` | Show the keyboard shortcuts: the settings page, scrolled to its list of every registered shortcut | none |
| `app.quit` | Wait for pending edits and check every database for staged changes before quitting (#683) | ⌘Q on macOS; none on Windows and Linux |
| `shell.toggle_ask` | Open or close the global Ask panel | none |
| `shell.toggle_sidebar` | Collapse or restore the left sidebar (Query tab only) | ⌘B |
| `shell.toggle_inspector` | Collapse or restore the inspector (database tabs only) | ⌥⌘B |
| `database.close` | Close this database: drop its session, which releases the store, and its graph surface | none |
| `edit.review_backup` | Review the proposed backup path for staged deletes (#721) | none |
| `edit.cancel_backup` | Cancel the request and ignore any eventual result (#721) | none |
| `edit.skip_backup` | Return to Review without requiring a copy. Commit stays separate (#721) | none |
| `edit.open_verification` | Load the committed target’s parameterized lookup into Query after confirming any replacement. Nothing runs (#713) | none |
| `edit.dismiss_receipt` | Dismiss the current database’s receipt (#713) | none |
| `edit.review` | Review the net typed property changes, expand long values locally and inspect individual statements with their typed parameters. Show in Review locates the affected change and marks its typed value or missing field. Remove note and link removes a Fleet clarification as one group (#72, #676, #684, #687, #688) | none |
| `edit.expand_review` | Expand or restore Review at the current change (#677) | none |
| `edit.review_statement` | Toggle Cypher and typed arguments for the selected change (#677) | Enter on the Review list |
| `edit.hide_review` | Hide Review and restore focus (#677) | Esc in Review |
| `edit.undo` | Undo one edit or group | none |
| `edit.redo` | Restore the last undone edit or group | none |
| `edit.copy_script` | Copy the reviewed statements with typed parameter blocks | none |
| `edit.discard` | Confirm clearing all staged changes and undo history | none |
| `edit.bulk_selection` | Preview one or more selected graph or table elements and stage a grouped edit (#71, #686) | none |
| `database.next` | Show the next open database | none |
| `database.previous` | Show the previous open database | none |

### Query

| Action id | Title | Shortcut |
|---|---|---|
| `table.copy` | Copy the selected cells (in a result table) | ⌘C |
| `editor.show_completions` | Show completions: open the completion list at the cursor (in the Cypher editor) | Ctrl-Space; ⌥⎋ on macOS |
| `query.pin_result` | Pin the result: move the current rows into a pinned tab, in a row under the result tabs, at most five; nothing runs again | none |
| `query.toggle_wrap` | Toggle soft wrapping in Query (#698) | ⇧⌘L or Ctrl+Shift+L |
| `query.toggle_editor` | Expand or collapse the Query editor (#698) | ⇧⌘E or Ctrl+Shift+E |
| `query.toggle_result_statement` | Show or hide the original Cypher for the last successful result after a failed run or an edit (#714) | none |
| `history.clear` | Clear the statement history of this database, in the app and in the settings store (asks first) | none |
| `sidebar.open_row_menu` | Open the More menu on the focused saved or library row | Shift+F10 |
| `saved_query.save` | Save the statement in the editor, with its parameter values and their types, or only their names when Keep parameter values is off, for this database in the settings store; asks for a name. The sidebar also renames, deletes (asks first) and loads a saved statement, which runs nothing | none |
| `saved_query.copy_to_library` | Copy a saved statement (Copy to library in its row's More menu, or the one last loaded) to the library of saved queries kept for every database, with its description and its parameters as kept; a name the library has is refused | none |
| `saved_query.move_to_library` | Move a saved statement to the library: copied, then removed from this database's list; a name the library has is refused and nothing moves | none |
| `library.copy_to_database` | Copy a library query (Copy to this database in its row's More menu, or the one last loaded) to this database's saved statements; a name the database has is refused. The Library section also loads (runs nothing), renames, describes and deletes (asks first) a library query | none |
| `library.import` | Import a library file: the versioned JSON that Export writes, at most 1 MiB, read and checked by the app; each query is bounded and checked, a name the library has gets ` (2)`, and the report says what was added, renamed and left out. Nothing in it runs | none |
| `library.export` | Export the library as versioned JSON (`relatitor-query-library`, version 1), the format Import reads; kept parameter values are written to the file, and the section says so | none |
| `library.export_cypher` | Export the library as Cypher: each statement ending in `;`, under `//` comments with its name, description and parameters, for reading and for `relate query` | none |

### Query result graph

| Action id | Title | Shortcut |
|---|---|---|
| `graph.zoom_in` | Zoom the graph in one step, from wherever the user's own zoom left it (Query result and schema graph) | none |
| `graph.zoom_out` | Zoom the graph out one step (Query result and schema graph) | none |
| `graph.create` | Stage a node in the Query graph (#70). On macOS, enter typed rows with schema and stored ontology hints or switch to Advanced JSON (#689). The form locates JSON errors and the status bar confirms the staged node (#690). | none |
| `graph.draw` | Draw a relationship and review or reverse its direction before staging (#70, #691). The status bar confirms the staged relationship (#690). | none |
| `graph.connect` | Choose two visible nodes by caption or #ID, then review or reverse the relationship before staging (#691). The form reports JSON errors and the status bar confirms staging (#690). | none |
| `graph.edit` | Highlight the clicked element and open the inspector’s typed editor to change or add a property for review (#70, #712). | none |
| `graph.delete` | Stage deletion of selected graph elements (#70). | none |
| `graph.inspect` | Show the selected graph element in the Inspector (#69). | none |
| `graph.fit` | Fit the whole graph into view (Query result and schema graph) | none |
| `graph.toggle_select` | Switch a drag on the graph between drawing a selection box and panning (Query result and schema graph) | none |
| `graph.style` | Open the graph style panel: per label its colour slot, caption, size and colour by a property; per relationship type its caption and width. Saved in the app's settings store, not in Relate (Query result) | none |
| `graph.remove_from_view` | Remove the selected nodes and relationships from the Query graph's view; nothing is read or written in the store (Query result, issue #33) | none |
| `graph.reset_view` | Reset exploration and show hidden elements again. Pending edits stay on the graph (#33, #692) | none |
| `graph.layout_force` | Lay the Query graph out by force (issue #33) | none |
| `graph.layout_hierarchy` | Lay the Query graph out as a hierarchy (issue #33) | none |
| `graph.relayout` | Unpin every node of the Query graph and lay it out again (issue #33) | none |
| Legend eye | Hide or show a label’s nodes and their relationships. The chip keeps its count and pending changes stay the same (#33, #692) | Enter when focused |

### Inspector

| Action id | Title | Shortcut |
|---|---|---|
| `inspector.add_property` | Open the typed editor for a new property on the selected node or relationship in edit mode. Add, change, remove and revert affect the stage only (#68) | none |
| `inspector.add_label` | Open the label input for the selected node in edit mode. Add, remove and revert affect the stage only (#68) | none |
| `inspector.copy_json` | Copy the selected element as JSON: a node or relationship in the typed form the Raw tab shows, or a label or type with its count, properties, indexes and constraints | none |
| `inspector.copy_cypher` | Copy a statement that matches the selected node or relationship by its id, written into the statement so it runs as pasted | none |
| `inspector.open_in_query` | Open a statement that matches the selected node or relationship in the Query tab, with its id as the `$id` parameter in the Params panel; runs nothing (issue #243) | none |
| `inspector.show_on_schema_graph` | Show the selected label or relationship type on the Overview's schema graph: the Overview, with the label's node or the type's arrows selected; runs nothing (issue #252) | none |
| `inspector.open_in_schema` | Open the selected label or relationship type in the Schema tab, filtered to it with the search cleared; runs nothing, the catalog it lists is the Overview's (issue #252) | none |

### Overview

| Action | Effect | Shortcut |
|---|---|---|
| `overview.restore_findings` | Restore all findings dismissed for this database. Each finding has its own Dismiss button (#98). | none |

### Explore

| Action id | Title | Shortcut |
|---|---|---|
| `explore.show_cypher` | Show the active lens's statement and parameters, including the exclusive date bound `$to` when present (#718), with Copy and Open in Query. Open in Query loads the nodes statement by default (#42) or the counts on Time (#410). On Map it loads and runs the side panel's places statement (#417) | none |
| `explore.clear_filter` | Remove every condition of the Explore filter; the label stays (issue #42) | none |
| `explore.lens_graph` | Show the Graph lens of the Explore tab (issue #42) | none |
| `explore.lens_table` | Show the Table lens of the Explore tab (issue #42) | none |
| `explore.lens_map` | Show the Map lens, when the data has a point property (issue #42) | none |
| `explore.lens_time` | Show the Time lens when the data has a date property (#42). Selecting days on the heatmap reveals the active end in the calendar (#694). | none |
| `reader.mapping` | Set the document roles for this database or return to detection (#94) | none |
| `reader.previous` | Read the previous source chunk (#94) | none |
| `reader.next` | Read the next source chunk (#94) | none |
| `reader.rename` | Stage the selected entity name. Each occurrence shows the pending name and offers `edit.review` (#94, #696) | none |
| `reader.unlink` | Stage removal of the selected entity’s links to the current chunk. The pending row opens Review (#94, #696) | none |
| `reader.merge` | Choose the entity to keep, excluding entities with conflicting staged edits (#94, #696) | none |
| `vectors.fit` | Fit the projected points in view (#92) | none |
| `vectors.lasso` | Draw a selection on the Vectors lens (#92) | none |
| `vectors.select_neighbours` | Select the neighbour results on the Vectors lens (#92) | none |
| `explore.lens_vectors` | Show the Vectors lens, when the data has a vector property (issue #42) | none |
| `explore.lens_reader` | Show the Reader lens, when the data has a document shape (issue #42) | none |
| `explore.map_matches` | Review Natural Earth name matches, keep a place as a dot or preview a conflicting outline on this map. Each switch identifies the caption, node id and candidate region. Escape returns focus to Review matches. Filters use stored coordinates (#97, #693, #719). | none |
| `explore.map_clear_area` | Remove the search area of the Explore filter, as the Map lens's Clear area and the area chip's × do (issue #50) | none |

### Operate

| Action | Effect | Shortcut |
|---|---|---|
| `operate.jump` | Search the six Operate sections and scroll to a heading in the current database (#720). | ⇧⌘O or Ctrl+Shift+O |

Browser Compare graphs → Overlay graphs (#768) projects returned records locally. Toggle sources, inspect conflicts and open either contributor with the table or graph. This viewer-only control has no separate CLI action.

Browser Query across → Snapshot differences (#769) freezes two returned results locally. Reverse sides, filter the graph and table, inspect original records and discard captures. This browser-only view issues no CLI commands.

Browser Fleet → Timeline (#779) reviews opt-in worker events in embed and panel. Explain read classifies explicitly reviewed text. Pin last read and Capture again reuse Query across and Snapshot differences. These controls are browser-only.
