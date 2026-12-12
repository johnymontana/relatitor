# Design

The written form of the Relatitor design brief, Draft 6, approved on 11 Dec 2026.

| File | What |
|---|---|
| [screens.md](screens.md) | Every screen, in words: shell, fleet home, overview, query, editing, ask, ontology, compare, operate, map, time, vectors, reader, vector pictures |
| [tokens.md](tokens.md) | Brand colours, role tokens for both themes, label colours, scales, fonts |
| [basemap.md](basemap.md) | Natural Earth layers, features by zoom, tier sizes, what is not yet done |
| [user-stories.md](user-stories.md) | User stories by id, with the milestone each belongs to |
| [cli-map.md](cli-map.md) | Which Relate command or procedure each feature uses |

## Status

Draft 6 is the approved design. M0 Foundations (issues #1 to #16) was built against it and is complete: the workspace and CI, engine sessions and typed results, settings and secrets, test fixtures, the theme, fonts and icons, base components, the app shell, and the graph surface on macOS with its typed bridge and keyboard scoping. No screen beyond the shell exists yet. Each tab and panel shows what it will hold and the milestone that builds it. M1 is next.

Settled: the 45 accepted decisions in [`docs/adr/`](../adr/README.md), and everything in these files that an ADR does not contradict.

Open, for the owner:

- How the app reaches serve, import, Neo4j pull and push, and extensions, which Relate 1.6.0 offers only in its CLI (ADR-0045). Due before the M2 serve work.
- Two shell choices the M0 build made and this design does not settle: the `Editing` mode pill is in the warning tone while both read-only modes are neutral, and Ask in the rail opens its panel in the inspector's place. See [screens.md](screens.md), "Shell".
- The shortcut map. The M0 shell binds shortcuts for tabs, panels and settings; the full map is issue #36.
- Where the engine version shows. [screens.md](screens.md) puts it in a title bar pill, which M0 built. ADR-0005, [cli-map.md](cli-map.md) and issue #88 speak of a status bar, which no screen describes.
- The default row limit. The design sets a 30 s timeout and safe mode on, but no row limit number. M0 chose 1,000 (issue #7).
- Checks with real input on macOS: keys, pointer and popups over the graph (ADR-0010, ADR-0011, issue #119), and copy, paste and undo in text fields inside the graph page (issue #120).
- Map work the ADRs leave for later: the binary tier format (issue #46), the near-miss rule for shading (ADR-0024), name matching for places that are areas (ADR-0025) and street-level detail (ADR-0022, issue #100).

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

The files in this folder carry the same decisions and layouts in words. Where they differ from the brief, these files and the ADRs win. In particular, the brief's list "What these decisions leave open" was settled on 11 Dec 2026: the palette (ADR-0017, ADR-0018), the light theme choices (ADR-0016, ADR-0018), the map range and basemap defaults (ADR-0022) and places that are areas (ADR-0025). The "five earlier defaults" it lists are decided too: the selection ring (ADR-0018), week start (ADR-0026), Vectors lens sampling (ADR-0027), corrections in the source reader (ADR-0030) and the ontology preview (ADR-0035). The check of native popups over the graph on macOS is partly done: see ADR-0011's Consequences for what spike #15 confirmed and what still needs a person with a real pointer and keyboard (issue #119). The brief's architecture section says results across databases are "merged"; ADR-0039 stacks them and does no joins.
