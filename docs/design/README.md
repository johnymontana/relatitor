# Design

The written form of the Relatitor design brief, Draft 6, approved on 11 Dec 2026.

| File | What |
|---|---|
| [screens.md](screens.md) | Every screen, in words: shell, fleet home, overview, query, editing, ask, ontology, compare, operate, map, time, vectors, reader, vector pictures |
| [tokens.md](tokens.md) | Brand colours, role tokens for both themes, label colours, scales, fonts |
| [basemap.md](basemap.md) | Natural Earth layers, features by zoom, tier sizes, what is not yet done |
| [user-stories.md](user-stories.md) | User stories by id, with the milestone each belongs to |
| [cli-map.md](cli-map.md) | Which Relate command or procedure each feature uses |

## Principles

1. **Read-only until you say otherwise.** Relate allows one writer per database. Relatitor opens a snapshot, can follow a live writer, and takes the writer lease only when you switch to editing.
2. **Schema and ontology steer everything.** Completion, Ask, validation of edits and drift reports all read the same two sources.
3. **Show the shape of data, not its bytes.** Vectors render as pictures, points as a map, dates as a calendar. Long text folds. Counts come before rows.
4. **Everything maps to something Relate already does.** Each action corresponds to a CLI command or procedure, so the app and the terminal never disagree.
5. **AI drafts, the engine verifies.** Generated Cypher is planned with `EXPLAIN` and repaired before it runs. Generated writes wait for approval.
6. **One codebase, four targets.** The same Rust and GPUI code builds for macOS, Windows, Linux and the browser.

## What was real in the brief

The mockups used sample databases wherever real numbers were available: an agent memory graph, several years of news most-popular lists with points, dates and embeddings, a book list with places, and six extractions of one transcript. Those databases are not in this repository. Numbers quoted in these files show scale and are not test expectations.

## The illustrated brief

The brief itself is one HTML page with mockups of every screen in both themes: [`design/relatitor-design-brief/index.html`](../../design/relatitor-design-brief/index.html). Download it and open it in a browser, and use the Theme switch in its top bar to see either theme.

The files in this folder carry the same decisions and layouts in words. Where they differ from the brief, these files and the ADRs win. In particular, the brief's list "What these decisions leave open" was settled on 11 Dec 2026: the palette (ADR-0017, ADR-0018), the light theme choices (ADR-0016, ADR-0018), the map range and basemap defaults (ADR-0022) and places that are areas (ADR-0025). The check of native popups over the graph on macOS is partly done: see ADR-0011's Consequences for what spike #15 confirmed and what still needs a person with a real pointer and keyboard.
