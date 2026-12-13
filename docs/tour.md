# A tour of Relatitor

Every picture here is a capture of the app's own window, taken on 13 Dec 2026 from a debug build of the `main` branch, with a real database: the New York Times popular-articles store, a single-file Relate store of about 650 MB with 128,980 nodes (articles, topics, people, organisations, places, photos and list snapshots) and 509,601 relationships. The store is not in this repository. The database opens read-only, as always; the only things written were the app's own settings, in a temporary folder, and one backup copy, deleted afterwards.

Most pictures use the dark theme; three use the light theme. How they were made is at the end.

## Overview

![The Overview tab in the dark theme: headline counts (128,980 nodes, 509,601 relationships, 7 labels, 6 relationship types, 13 indexes, 41 constraints, 654.2 MB, .rl file in Parquet), the schema graph of the seven labels, and the labels with their counts beside the findings and indexes](screenshots/overview-counts-schema.png)

Headline counts, the schema as a graph, the labels and relationship types with counts, the findings and the indexes. This store has no catalog-level findings, so the Findings list says so.

## Schema

![The Schema tab in the light theme, filtered to Article: eight properties with their types, mandatory, indexed and constrained marks, and the profile of section: 100% of a sample of 10,000, 50 distinct, length 4 to 20](screenshots/schema-profile.png)

Every property of a label, with its types and marks. Profile samples one property on request, here `Article.section`.

## Query

![The Query tab with a profiled statement over Geo, Article and Topic in the Plan view: five operators with estimates, rows, database hits and time, and the notifications panel](screenshots/query-plan.png)

Run, Explain and Profile under the guardrails shown above the editor: the timeout, safe mode and the row limit. The Plan view shows each operator with its estimate and, after Profile, its rows, database hits and time.

![The Query tab with two typed parameters in the Params panel, section as a String set to Climate and since as a Date set to 2022-01-01, and the table of Climate articles they select, newest first](screenshots/query-params.png)

Parameters by type in the Params panel; the statement takes `$section` and `$since`.

![The Query tab's sidebar with two saved queries, a library entry copied from one of them with its notice, and the history; the table shows the twenty topics with the most articles](screenshots/query-saved-library.png)

Saved queries for this database, the library shared by every database, and the history.

## Inspector

![A graph result of six recent global-warming articles about California and their topics, places, organisations and people, with the California place node selected and the inspector showing its location point with a world locator, its name, and its 818 ABOUT_GEO relationships listed by article title](screenshots/inspector-node.png)

The inspector shows the selected node with typed values, here a WGS-84 point with a locator on the world map, and its relationships by type and direction.

![The inspector's Find similar on an article about heat pumps: ten neighbours through the article_embedding vector index, each with a picture of its vector and a score from 0.854 down, with Show as graph, Select all, Compare and the statement](screenshots/inspector-find-similar.png)

Find similar lists a node's nearest neighbours through the vector index on its label, here `article_embedding`.

## Command palette

![The command palette opened with the text climate: a Nodes group of Article hits from the fulltext index, each with a snippet and a score](screenshots/palette-node-search.png)

⌘K opens the palette. Two or more characters also search the nodes of the database showing, here through the store's fulltext index on article titles and abstracts.

## Explore

![The Explore tab's Graph lens with the filter Article where section = 'Climate': a sample of the label's nodes, and Show Cypher open with the statement and its three parameters](screenshots/explore-graph-show-cypher.png)

A row of lenses over one shared filter. Show Cypher shows the statement the filter compiles to, with its parameters, and opens it in Query.

![The Explore tab's Table lens on the Geo label with one removable condition chip, name contains 'New': 69 places such as New York City, New Jersey and New Zealand, with their location points and names](screenshots/explore-table-conditions.png)

The Table lens pages through the same kind of filter; here a text condition on places, added from the Add control and removable from its chip.

### Time

![The Time lens on Article.published for 2024: a heatmap of the year by day with weekday rows, the busiest day, a callout naming the thin periods in the data, the counts by weekday, and the date picker shaded by the day counts](screenshots/time-heatmap.png)

The Time lens counts a label's nodes per day of a date property. The callout names periods that are thin against their neighbours: this store has one article from 1873 and then none until 1929.

![The Time lens in the light theme at the Month grain: bars for each month of 2024, with counts from 587 to 936](screenshots/time-months.png)

The same year by month, in the light theme.

![The Time lens with July 2024 chosen as a range in the date picker: the days outlined on the heatmap, the shared filter chip published from 2024-07-01 to 2024-08-01, 922 nodes, and the top values by title](screenshots/time-date-picker.png)

The date picker chooses a day, week, month or range. Its range is the shared filter, so the same chip shows on every lens.

### Map

![The Map lens on Geo.location: 3,965 places drawn on the built-in Natural Earth basemap as dots sized by their number of relationships, with the size legend, the statement and the top places](screenshots/map-points.png)

The Map lens draws a label's points on the basemap built into the app, sized by degree, with the statement it ran and the top places in view.

![The Map lens with a box drawn over western Europe: 568 places in the area, found by point.withinBBox in the engine in 2.7 s, with the chip location inside a box](screenshots/map-box-search.png)

Box and Circle search an area; the area becomes part of the shared filter and runs in the engine.

![The Map lens with lines for the path Geo, ABOUT_GEO, Article, ABOUT_GEO, Geo: curved lines between places that appear in the same articles, their width following how many articles join them, capped at 500 pairs](screenshots/map-lines.png)

Lines join places through a path chosen from the schema, here two places named by the same article.

## Operate

![The Operate tab's Serve panel serving the database read-only over HTTP on port 7690 and MCP on port 7691 on 127.0.0.1, with the relate serve command, a masked credential, the status, the log and connection snippets](screenshots/operate-serve.png)

Serve runs the installed `relate serve` on 127.0.0.1 only, read-only by default, with a credential the app makes. The credential is masked; the command shows `<secret>` in its place.

![The Back up and convert panel after a backup to an .rl file, copied in 42 s with counts that match the source, above the Limits and durability panel with the engine's checkpoint and format settings](screenshots/operate-backup-limits.png)

Back up and convert copies the database with the engine's clone and checks the counts of the copy. Below it, the engine settings, read-only.

## Settings

![Settings in the light theme: the theme choice, the switch for keeping parameter values in history, About with the Relatitor, Relate engine and NVL versions, the build, the credits and the log file, and the start of the keyboard shortcuts](screenshots/settings-about.png)

## Not shown

- Completion in the Cypher editor: it appears while typing, and these captures were made without a keyboard or pointer.
- A finding on Overview: this store has none.
- The home screen, the open dialog and several databases open at once: they show little with one store.

## How the captures were made

So they can be made again:

1. Build the web bundle and a debug build, which reads start words: `(cd crates/relatitor/web && npm ci && npm run build)`, then `cargo build -p relatitor`.
2. Copy the store to a temporary folder and open the copy, never the original.
3. Use a new settings folder for every run (`--settings-dir`), and `RELATITOR_SECRETS=memory` so the Serve credential never reaches the keychain. Put a folder with a link to the `relate` CLI first in `PATH`, so the Serve panel shows that path rather than one in a home folder.
4. Size the window to 1440 by 900 points: run the app once with the settings folder, quit, and set `window_width` and `window_height` on the `AppSettings` node of its `settings.rl` with the `relate` CLI; copy that folder for each run.
5. Start the app with `--theme dark` or `--theme light` and `RELATITOR_SHELL_START` holding the words for the state (see [`start-words.md`](start-words.md)). Wait for `relatitor: start: all done` on standard error, then capture the window by the number the app prints: `screencapture -x -o -l <window number> shot.png`.
6. Downscale the 2x captures to 1,600 px wide: `sips --resampleWidth 1600 shot.png --out docs/screenshots/<area>-<what>.png`.

The words for each picture, after `open:<path of the copy>`:

| Picture | Theme | Start words |
|---|---|---|
| `overview-counts-schema` | dark | `overview,wait:6` |
| `schema-profile` | light | `schema-profile:Article:section,wait:2` |
| `query-plan` | dark | `query,profile:MATCH (g:Geo {name: 'Ukraine'})<-[:ABOUT_GEO]-(a:Article)-[:HAS_TOPIC]->(t:Topic) WHERE a.published >= date('2024-01-01') RETURN t.name AS topic, count(*) AS articles ORDER BY articles DESC LIMIT 10;,view:plan` |
| `query-params` | dark | `query,run:<statement>;,param:section:string:Climate,param:since:date:2022-01-01,run:<statement>;,view:table`, where the statement is `MATCH (a:Article {section: $section}) WHERE a.published >= $since RETURN a.published AS published, a.title AS title ORDER BY published DESC LIMIT 25` |
| `query-saved-library` | dark | `query`, two `run:` words, `save:People most written about,library-copy:People most written about`, a third `run:`, `save:Top topics,view:table` |
| `inspector-node` | dark | `query,run:MATCH (g:Geo {name: 'California'})<-[r:ABOUT_GEO]-(a:Article)-[:HAS_TOPIC]->(:Topic {name: 'Global Warming'}) WITH g, r, a ORDER BY a.published DESC LIMIT 6 MATCH (a)-[r2:HAS_TOPIC\|ABOUT_ORGANIZATION\|ABOUT_GEO\|ABOUT_PERSON]->(n) RETURN g, r, a, r2, n LIMIT 150;,view:graph,select:node:0,wait:3` |
| `inspector-find-similar` | dark | `query,run:MATCH (a:Article) WHERE a.title CONTAINS 'Heat Wave' RETURN a LIMIT 1;,select:node:0,similar,wait:2` |
| `palette-node-search` | dark | `overview,search:climate,wait:1` |
| `explore-graph-show-cypher` | dark | `filter-label:Article,explore-add:equals:section:Climate,lens:graph,show-cypher,wait:2` |
| `explore-table-conditions` | dark | `filter-label:Geo,explore-add:text:name:New,lens:table,wait:2` |
| `time-heatmap` | dark | `lens:time,time-property:Article.published,time-year:2024,wait:2` |
| `time-months` | light | the same, then `time-grain:month` |
| `time-date-picker` | dark | the same as `time-heatmap`, then `date-pick:range:2024-07-01:2024-07-31` |
| `map-points` | dark | `lens:map,map-property:Geo.location,wait:2` |
| `map-box-search` | dark | the same, then `map-tool:box,map-box:-12:34:32:60` |
| `map-lines` | dark | the same as `map-points`, then `map-lines:0` |
| `operate-serve` | dark | `operate,serve:http:7690,serve:mcp:7691,serve-start,wait:2` |
| `operate-backup-limits` | dark | `operate,backup:<new path>,wait:60,wait:20,scroll:backup-panel`; the clone of this store takes about 40 s, longer than a step waits |
| `settings-about` | light | `settings,wait:2` |

Every picture was looked at full size before it was committed, for paths under a home folder, user names, email addresses and secrets. The paths that show are under `/tmp`.
