# From the Relate CLI to the app

Every action in Relatitor maps to something Relate already does (ADR-0007). This table is that mapping. Verified against Relate v1.6.0.

| Relate | In Relatitor | Milestone |
|---|---|---|
| `relate info` | Fleet rows and the preview panel: layout, codec, size, counts, index and constraint catalog, all read without opening the store. | M1 |
| `relate query · --param · --mode envelope` | The query workspace. The envelope's column types drive typed result tables. | M1 |
| `EXPLAIN · PROFILE · notifications` | A Plan tab with each notification and its remedy shown beside the query. Also the validation step behind Ask. | M1 |
| `--read-only[=snapshot|live]` | The default way to open. Live follows another process's commits as they land. | M1 |
| `--safe · --timeout · --max-rows` | Guardrail switches in the query toolbar. | M1 |
| `db.schema.* · SHOW INDEXES · SHOW CONSTRAINTS · db.stats.retrieve` | Overview and Schema tabs, property profiles, the findings list. | M1 |
| `--namespace · SHOW SETTINGS` | Namespace switcher and a settings viewer. | M1 |
| `db.ontology.get · set · drop · apply` | Ontology studio. Needs the ontology preview enabled at open. | M3 |
| `Vector and fulltext indexes · SEARCH` | Find similar, a search box that uses fulltext indexes, vector health badges. | M2 |
| `point() · point.withinBBox · point.distance · point indexes` | The Map lens. A drawn box or circle becomes one of the two predicates. A polygon is narrowed by its bounding box and finished in the app. | M2 |
| `date() · datetime() · duration · date.truncate` | The Time lens and the date picker. Counts per day, week or month are grouped in Cypher. | M2 |
| `vector.similarity.cosine · db.index.vector.queryNodes` | The Vectors lens: nearest neighbours on the full vectors, beside a two-dimensional plot. | M6 |
| `.begin · .commit · .rollback · .checkpoint` | Staged edits committed as one transaction, with a checkpoint first when asked. | M4 |
| `relate clone · --to-snapshot-format` | Back up, duplicate, move between directory and .rl, convert between Parquet, JSON and Markdown. | M2 |
| `Markdown vault stores` | Open a folder of Markdown notes as a graph, in memory, without changing the folder. | M5 |
| `relate serve --bolt · --http · --mcp` | Serve switches per database, a connection string to copy, a handoff to Neo4j Browser or an MCP host. | M2 |
| `relate import · --check` | Import wizard for CSV and Parquet with a dry run that reports counts and the resolved schema. | M6 |
| `relate pull · relate push --dry-run` | Sync panel for Neo4j and Aura with the push plan shown before anything is sent. | M6 |
| `relate run · relate extension` | Extension runner: git-to-graph, fs-to-graph and others build a new database from a source. | M6 |
| `relate upgrade --check · relate skill check` | Engine version and agent skill status in the status bar. | M6 |
