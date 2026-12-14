# A tour of Relatitor

This walkthrough follows a question through a New York Times popular-articles database. Which topics appear most often in the Climate section, and how do the articles connect to places? The screenshots come from Relatitor 0.2.0 on macOS and its read-only browser viewer, captured on 14 December 2026.

[Overview](#overview) · [Ask](#ask) · [Ontology](#ontology) · [Query](#query) · [Inspector](#inspector) · [Explore](#explore) · [Time](#time) · [Map](#map) · [Vectors](#vectors) · [Reader](#reader) · [Editing](#editing) · [Fleet](#fleet) · [Operate](#operate) · [Browser](#browser-viewer) · [Settings](#settings) · [Capture instructions](#how-the-captures-were-made)

## Overview

Open a folder or `.rl` file to start with a read-only snapshot. This 654.2 MB Parquet store contains 128,980 nodes and 509,601 relationships. Its 45,336 articles link to topics, places, people, organisations, photos and snapshots of the lists on which they appeared. **Overview** found no drift from the stored ontology.

![Overview shows seven labels around Article, six relationship types, 13 indexes, 41 constraints and no findings.](screenshots/overview-counts-schema.png)

### Schema

Before asking a question, look up how the database represents a section. Select **Article** in Schema and profile **section**. The sample has 50 distinct values among 10,000 articles. The neighbouring rows show that publication dates are typed dates and embeddings are lists of floats.

![Schema lists eight Article properties, their types and constraints, with the profile of section expanded.](screenshots/schema-profile.png)

## Ask

These are live OpenAI `gpt-4.1-mini` runs. Relatitor sent the question, structural context and index metadata. Planning and execution happened locally. Both optional sharing switches stayed off. [What leaves the device](model-client.md#what-leaves-the-device) describes the context for each feature, including feedback sent when a draft needs repair.

### What does “Climate articles” mean?

> Which five topics appear most often in Climate articles? Show the topic name and article count, highest first.

In 0.2.0 the checked query searched the **title** for “climate”, ignoring case. The most frequent topic is Global Warming, with **252** articles. A successful plan confirms that the query can run. Read the predicate to see which question it answers.

![Ask displays the title search, the keyword parameter and the five leading topics. Global Warming has 252 articles.](screenshots/ask-title.png)

Since [#538](https://github.com/johnymontana/relatitor/issues/538), Ask prefers the named section for “Climate articles”. To reproduce the title search, ask for articles whose titles contain “climate”, ignoring case. To test the section explicitly, start a new question and specify the field.

> Which five topics appear most often in articles where the section is exactly Climate? Show the topic and article count, highest first.

This time the draft tests `a.section = $section`. The leading topic is the same, now with **543** articles. Both five-row results were checked against independent read-only queries on the same snapshot. Choose **Open in Query** to inspect or change the generated statement and its parameters.

![Ask shows the checked section predicate, Climate parameter and five topics with counts of 543, 394, 173, 103 and 103.](screenshots/ask-section.png)

### Ask for a graph

> Show a graph of 12 articles about California. Return the articles, their ABOUT_GEO relationships and the California place node.

Returning nodes and relationships makes **Graph** available in the Ask tab. Switch back to **Table** to inspect each row. The narrower Ask panel shares the conversation with the tab.

![Ask draws twelve articles around the California node below the question, planned statement and bound parameters.](screenshots/ask-graph.png)

## Ontology

Open **Ontology** on the original snapshot to see the model the database supplies. The graph, YAML and list of types describe the same seven node types and six relationship types. **Drift** compares the document with the database.

![The stored NYT Most Popular ontology shows Article at the centre, its YAML properties and all node and relationship types.](screenshots/ontology-studio.png)

On a separate copy with the ontology removed, **Draft from data** sent the inferred schema and index details to OpenAI. The returned document passed validation and remained unsaved. You can also choose **Start from the schema** to work locally.

![The unsaved OpenAI draft has Article selected. The inspector lists embedding as FLOAT and published as STRING.](screenshots/ontology-draft.png)

**Check the draft before saving.** In 0.2.0 the model misclassified `published` as a string and `embedding` as a single float. Since [#537](https://github.com/johnymontana/relatitor/issues/537), Relatitor takes the types from the local catalog and uses the model for descriptions. Compare the draft with [Schema](#schema). On this archive you should see `DATE` and `LIST<FLOAT>`. Review the descriptions and diff before confirming a save.

## Query

To reproduce the section count, add a String parameter named `section` with value `Climate` in **Params**. Run this statement on a database with the same schema.

```cypher
MATCH (a:Article {section: $section})-[:HAS_TOPIC]->(t:Topic)
RETURN t.name AS topic, count(DISTINCT a) AS articles
ORDER BY articles DESC LIMIT 5
```

Use typed parameters for dates too. Here `since` is a Date set to 1 January 2022. The table shows the 25 newest matching articles.

![The Params panel has section set to Climate and since set to 2022-01-01 above a table of publication dates and titles.](screenshots/query-params.png)

**Explain** plans a query. **Profile** runs it and adds measurements. This example follows articles about Ukraine to their topics. The plan starts with a lookup on `Geo.name`. The timeout stays on for every run. **Show first** controls how much of the result is displayed.

![Plan view breaks a profiled query into an index seek, two expansions, a filter and aggregation.](screenshots/query-plan.png)

Keep a query with its database or copy it into the shared Library. History is per database. By default it omits parameter values.

![Two saved queries and a Library copy of People most written about appear next to the top twenty topics.](screenshots/query-saved-library.png)

## Inspector

Start with six articles tagged with California and Global Warming. Return their other connections to see which topics they share. Set the String parameters `place` to `California` and `topic` to `Global Warming`.

```cypher
MATCH (g:Geo {name: $place})<-[r:ABOUT_GEO]-(a:Article)-[:HAS_TOPIC]->(:Topic {name: $topic})
WITH g, r, a ORDER BY a.published DESC LIMIT 6
MATCH (a)-[link:HAS_TOPIC|ABOUT_ORGANIZATION|ABOUT_GEO|ABOUT_PERSON]->(n)
RETURN g, r, a, link, n LIMIT 150
```

Select California. The graph shows 75 nodes and 94 relationships. The inspector reads the place from the database, so it can list all 818 incoming `ABOUT_GEO` relationships and expand neighbours beyond this result.

![The selected California node connects six articles. The inspector shows its coordinates, locator map and incoming articles.](screenshots/inspector-node.png)

Select an article with an indexed embedding and choose **Find similar**. This heat-pump article returns ten neighbours from the local `article_embedding` index. Select two hits to compare their vectors.

![Find similar lists article titles, vector strips and similarity scores beside the selected heat-pump article.](screenshots/inspector-find-similar.png)

### Search

Press ⌘K on macOS or Ctrl+K on Windows and Linux. The command palette also searches nodes. This database has a full-text index on article titles and abstracts, so the hits include snippets and scores.

![The command palette shows ranked Article hits for climate over the Overview tab.](screenshots/palette-node-search.png)

## Explore

Choose a label and add conditions. The filter stays with you as you switch lenses. **Show Cypher** reveals the statement and parameter bindings. The Graph lens samples up to 1,000 nodes here. This schema connects articles through other labels, so the Article-only sample has no edges.

![The Graph lens shows the Climate section filter, article dots and the statement with its three parameters.](screenshots/explore-graph-show-cypher.png)

For a different example, choose **Geo** and filter names containing “New”. The Table lens shows the point and name for each of the 69 matches. Select a row to inspect the place or export the table as CSV or JSON.

![The Table lens lists New York City, New Jersey and other places with point values and locator maps.](screenshots/explore-table-conditions.png)

## Time

Choose `Article.published` and 2024. The store has 10,471 articles from that year. The brightest day, 5 November, has 45. The thin-period warning considers the whole archive, including old articles that later appeared on popular lists.

![The 2024 heatmap has a cell for each publication day, weekday totals and a shaded date picker.](screenshots/time-heatmap.png)

Switch to **Month** to see September's dip to 587 articles between 936 in August and 922 in October.

![Monthly counts for 2024 show September as the shortest bar.](screenshots/time-months.png)

Choose **Range** and select 1–31 July. The shared filter starts on 1 July and excludes 1 August. The date picker counts 922 articles.

![July is highlighted in the year grid and the calendar. A date filter chip shows both boundaries.](screenshots/time-date-picker.png)

## Map

Use `Geo.location` and size the points by relationship count. Selecting the United States reveals 3,225 relationships. The built-in Natural Earth basemap works offline up to zoom 8.

![The Map lens plots 3,965 places. The United States is selected in the top places list and the inspector.](screenshots/map-points.png)

Draw a **Box**, **Circle** or **Polygon** to filter the other lenses. This box from 12° W to 32° E and 34° N to 60° N contains 568 places. The side panel shows which predicate ran.

![The box over Europe leaves 568 places highlighted and shows point.withinBBox in the statement.](screenshots/map-box-search.png)

With **Shade**, each country is coloured by the number of points assigned to it. The legend reports points matched to nearby outlines and those left unassigned. Click a region to filter by it.

![The country map uses five count ranges and reports 94 unassigned points.](screenshots/map-regions.png)

Switch to **States and provinces** for a more detailed breakdown where boundaries are available.

![State and province point counts in the light theme, with the match review control and top places.](screenshots/map-states.png)

Clear the area and choose **Lines**. The path `Geo ← ABOUT_GEO ← Article → ABOUT_GEO → Geo` links places mentioned by the same article. Thicker lines represent more paths. This view keeps the 500 most connected pairs.

![Curved lines on the world map connect places through shared articles. The path picker shows both ABOUT_GEO steps.](screenshots/map-lines.png)

## Vectors

Choose `Article.embedding` and colour by `section`. Each dot is one article. This principal component analysis (PCA) projection samples 20,000 of the 45,336 vectors and keeps 6.8% of their variance. Use the plot to explore, then select an article to compute nearest neighbours in all 384 dimensions.

![The Vectors lens shows a coloured scatter plot, the selected article about North Carolina, its embedding and ten neighbours.](screenshots/vectors-articles.png)

The archive uses MiniLM embeddings. Projection and **Find similar** ran locally. **Search by meaning** sends the search text to OpenAI and requires an index built with a compatible embedding model. That operation was not used for this archive.

## Reader

Reader works with ordered chunks of source text. For this example we grouped six headlines from the California extract into one document, with each headline as one chunk. The first headline contains the names of two linked entities. Use **Next** to move along the chain or choose a chunk in the left column.

![Reader highlights Senate and California in the first headline. The right panel identifies an organisation and a place.](screenshots/reader-headlines.png)

## Editing

Work on a copy. In the California extract, select three articles, enter **Edit** and choose **Bulk edit**. Stage the String property `collection` with value `Weekend reading`. Review shows each statement with its parameters and reports whether the changes passed checks.

![Three staged updates passed checks. The review shows the Weekend reading value, Undo, Remove group, Discard and Commit.](screenshots/edit-review.png)

You can remove a group, discard the pending work or commit it in one transaction. These updates were never committed.

## Fleet

Open the full archive and the California extract, then return to **Fleet**. The list reads checkpoint metadata without opening stores. A count can be unknown when the checkpoint lacks a catalog. The preview also shows label counts when a session is already open.

![Fleet lists the JSON extract and the Parquet archive. The selected extract has unknown checkpoint counts and five labels in its open session.](screenshots/fleet-home.png)

Select both stores and choose **Compare**. The extract keeps only a few properties. Comparing schemas shows the missing fields, different counts and properties that match. **Contents** goes further and checks the data.

![The reference extract has 12 Article nodes against 45,336 in the archive. The full store has additional fields including abstract and embedding.](screenshots/fleet-compare.png)

**Query across** runs a read on each selected database. Group the results by database to keep the sources separate. Only four sections occur in the extract, so the two results total nine rows.

```cypher
MATCH (a:Article)
RETURN a.section AS section, count(*) AS articles
ORDER BY articles DESC LIMIT 5
```

![Query across shows four sections from the California extract and the five most frequent sections from the full archive.](screenshots/fleet-across.png)

## Operate

**Serve** uses the installed `relate` CLI on loopback. This run served the snapshot read-only over HTTP and MCP. The credential was kept in memory and stayed masked. For read-write service, a directory store, matching CLI version and confirmation are required.

![Serve is running on 127.0.0.1 with HTTP on port 7690 and MCP on 7691. The panel shows its command, masked credential and log.](screenshots/operate-serve.png)

**Back up and convert** copies a database to a new path. Keep the original format or choose a different one. This backup finished with the same node and relationship counts as its source.

![The backup reports matching counts of 128,980 nodes and 509,601 relationships.](screenshots/operate-backup.png)

The next panels set up **Neo4j or Aura** connections, check CSV or Parquet files for import into a new store and list installed command extensions. This view shows the setup controls. No remote connection or data transfer was made.

![The Operate tab shows an empty connection form, local import controls and the button to list installed extensions.](screenshots/operate-transfer.png)

Use **Adjust session limits** to reopen just this session with new limits. The engine settings below are read-only.

![Limits and durability shows snapshot access, safe mode, traversal and memory limits, checkpoint settings and the ontology preview.](screenshots/operate-limits.png)

## Browser viewer

The [browser build](../web/README.md) opens JSON-snapshot `.rl` files up to 32 MiB. The full database is larger than that limit and uses Parquet. Dropping the small JSON extract into Chrome gives this overview. The file stays on the device. **Keep a copy in this browser** is optional.

![Browser Overview shows a graph of 120 nodes and 183 relationships, with counts for five labels in the inspector.](screenshots/browser-overview.png)

Choose **Query** and run a bounded read to see the places these articles mention. The viewer keeps safe mode on.

```cypher
MATCH (a:Article)-[r:ABOUT_GEO]->(g:Geo)
RETURN a, r, g LIMIT 50
```

![The read-only viewer displays 38 connections between twelve articles and eighteen places, with Graph and Table controls.](screenshots/browser-query.png)

## Settings

Open **Settings → About** to identify your build and find the log. Include the app version and build commit when reporting a problem. Review logs for private details before sharing them.

![About shows Relatitor 0.2.0, Relate 1.6.0, NVL 2.1.2, build 7b1e108, credits, a temporary log path and keyboard shortcuts.](screenshots/settings-about.png)

## How the captures were made

The screenshots show real app windows and the locally served browser viewer. The source database, extracts, temporary settings and credentials are excluded from the repository. The desktop build used the [v0.2.0 source](https://github.com/johnymontana/relatitor/tree/v0.2.0). The original database's SHA-256 checksum matched before and after capture.

### Data for the examples

- **Full archive.** Open a temporary copy of `nyt-popular.rl` read-only. For Draft from data, use a separate disposable copy without a stored ontology. The original and the main copy retain their ontology.
- **California extract.** Use the [Inspector query](#inspector) with the first limit raised to 12 and the final limit raised to 300. In a fresh store, create each distinct article once with its title, section and publication date. Merge neighbours by label and name. Copy only the `link` relationship from each row, preserving its type. The California relationship `r` repeats across rows and already appears in `link`. This gives 120 nodes and 183 relationships. Save a JSON snapshot as `nyt-california.rl` for Fleet, editing and the viewer.
- **Reader example.** Take headlines four through nine from the twelve distinct articles, newest first. The original store has no chunk chain. In a separate store, create one `Document` with a title and six `Chunk` nodes with the headlines as `text`. Link each chunk to the document with `(c:Chunk)-[:PART_OF]->(d:Document)` and each to the next chunk in list order with `NEXT`. For tagged entities whose names occur in a headline, keep their name and kind and create `(e:Entity)-[:IN_HEADLINE]->(c:Chunk)`.

### Desktop

Build the [graph page and debug app](../AGENTS.md#commands). Use temporary settings and the debug in-memory credential store. This macOS example assumes `NYT_COPY` points to a disposable copy.

```sh
RELATITOR_SECRETS=memory \
RELATITOR_SHELL_START="open:$NYT_COPY,lens:time,time-property:Article.published,time-year:2024,wait:2" \
target/debug/relatitor --theme dark --settings-dir "$(mktemp -d)"
```

Use **light** or **dark** and a 1,440 × 900 point window. Start words run in sequence. Wait for `relatitor: start: all done` and check that background work such as the drift check or backup has finished. Use the window number printed to standard error to capture only that window. Replace `WINDOW_ID` with its number.

```sh
screencapture -x -o -l "$WINDOW_ID" shot.png
sips --resampleWidth 1600 shot.png --out time-heatmap.png
```

These examples follow `open:<copy>` in [the debug start words](start-words.md). Real paths, statements and values passed this way appear on standard error. Keep secrets out of them.

| View | Start words or controls |
|---|---|
| Overview and Schema | `overview,wait:45,wait:8` or `schema-profile:Article:section,wait:2` |
| Plan, parameters and saved queries | Use `profile:<statement>;,view:plan`, or `run:<statement>;` with the `param:`, `save:` and `library-copy:` words in [Query tab](start-words.md#query-tab). |
| Inspector and search | Select a graph result with `select:node:0`. For an indexed article add `similar`. For palette results use `overview,search:climate,wait:2`. |
| Explore | `filter-label:Article,explore-add:equals:section:Climate,lens:graph,show-cypher,wait:3` or `filter-label:Geo,explore-add:text:name:New,lens:table,wait:2` |
| Time | To the example above add `time-grain:month` or `date-pick:range:2024-07-01:2024-07-31`. |
| Map | Start with `lens:map,map-property:Geo.location`. Add `map-select:0`, `map-tool:box,map-box:-12:34:32:60` or `map-lines:0`. For shading choose **Shade**. |
| Vectors and Reader | Choose `lens:vectors` on the archive and colour by section. Use `lens:reader` on the headline example. |
| Fleet and Editing | Open both copies for Fleet. For review, use the California extract and select three articles before staging a bulk update. |
| Operate | Use `operate,scroll:sync-panel` or `operate,scroll:limits-panel`. For a real backup use `operate,backup:<new path>,wait:55,wait:10,scroll:backup-panel`. For local service use `operate,serve:http:7690,serve:mcp:7691,serve-start,wait:3`, then stop the server. |
| Settings | `about` opens the version and log section. |

For controls without start words, the capture session used a temporary debug driver to invoke the same actions described above. The desktop app has no start word that submits a model request. To repeat the AI examples, set the provider in **Settings → AI provider**, open the relevant copy and follow [Ask](#ask) or [Ontology](#ontology). Use a fresh question for each example. Model output can vary and requests can incur charges.

The capture driver read only `OPENAI_API_KEY` from the ignored local `.env` into the in-memory secret store, following the [opt-in test approach](model-client.md#optional-live-openai-check). The desktop app normally reads keys from the system keychain. The captures used no sample values or previous result rows. Each screenshot was reviewed for personal paths and credentials.

### Browser

Build the [static site](../web/README.md#build-and-run), serve it on loopback, and drop the JSON extract into the viewer. The Chrome checks ran in both colour schemes at 1,440 × 900 pixels, verified the 120-node overview and 38-row query, and captured the page in a fresh profile.
