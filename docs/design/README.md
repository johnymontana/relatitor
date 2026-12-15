# Design

The written form of the Relatitor design brief, Draft 6, approved on 11 Dec 2026.

| File | What |
|---|---|
| [screens.md](screens.md) | Every screen, in words: shell, fleet home, overview, query, editing, ask, ontology, compare, operate, map, time, vectors, reader, vector pictures |
| [Agent context in Fleet](agent-context-fleet/design.md) | Search, evidence mapping and linked clarifications in 0.3.0, with [user stories](agent-context-fleet/user-stories.md) |
| [tokens.md](tokens.md) | Brand colours, role tokens for both themes, label colours, scales, fonts |
| [basemap.md](basemap.md) | Natural Earth layers, features by zoom, tier sizes, what is not yet done |
| [user-stories.md](user-stories.md) | User stories by id, with the milestone each belongs to |
| [cli-map.md](cli-map.md) | Which Relate command or procedure each feature uses |

## Status

The [screenshot tour](../tour.md) shows the implemented desktop and browser views, including [Fleet discovery, comparison, queries and maintenance](../tour.md#fleet). The [feature inventory](../../AGENTS.md#what-the-app-does-today) links each area to its issues. [Architecture](../architecture.md#what-exists) covers implementation and [remaining checks](../architecture.md#not-yet-confirmed), including platform limits. The desktop release targets Apple silicon. The [Linux build](../linux.md) is experimental and the [browser viewer](../../web/README.md) is read-only.

The design follows the accepted decisions in [`docs/adr/`](../adr/README.md), and everything in these files that an ADR does not contradict.

Settled by the owner on 11 Dec 2026, after M0:

- Serve, import, Neo4j pull and push, extensions and version checks use the installed `relate` CLI (ADR-0046). Upgrade and skill status stay unknown on 1.6.0 because the commands lack machine output.
- One graph surface per open database (ADR-0047).
- The row limit is a display limit, default 1,000; a statement timeout is always on, default 30 s; safe mode is on by default (ADR-0048).
- The shell has a status bar, and the engine version pill moves there (ADR-0049, [screens.md](screens.md), "Shell").
- M1 is verified on macOS only; the action registry skeleton and the settings store come first; the hands-on input pass comes before popup and in-page editing work (ADR-0050).
- The app's settings, recents and per-database data move from `settings.json` to a single-file Relate store at the start of M1 (ADR-0051).
- Mode pill tones, and the global Ask panel in the inspector's place ([screens.md](screens.md), "Shell"; ADR-0006, ADR-0032).
- A click that closes a context menu over the graph only closes the menu (ADR-0011).
- On macOS, Control-letter keys count as plain keys while the graph page has focus (ADR-0010).
- Counts show as unknown for JSON and Markdown codec stores until opened (ADR-0037).
- In M1 a point value shows a locator on a tiny world outline ([basemap.md](basemap.md)).

Settings shows shortcuts from the action registry (#36). The map uses binary tiers (ADR-0055), a provisional 5 km near-miss rule for shading (#96) and bundled names for matching places to areas (#97).

## Remaining decisions and checks
- The checks with real input on macOS that still need a person: Escape on popups, a trackpad pinch, input methods beyond a dead key, and Cmd-Q (ADR-0010, ADR-0011, issue #119). Repeat the automated clipboard and undo checks with external keys in both the page and GPUI fields (#120).
- Decide whether the basemap should extend beyond metropolitan scale and which data to use (ADR-0022, #100).

## Principles

1. **Read-only until you say otherwise.** Relate allows one writer per database. Relatitor opens a snapshot and can follow a live writer. Editing takes the writer lease. Confirmed operations such as replacing an ontology can also take a short write lease.
2. **Schema and ontology steer everything.** Completion, Ask, validation of edits and drift reports all read the same two sources.
3. **Show the shape of data, not its bytes.** Vectors render as pictures, points as a map, dates as a calendar. Long text folds. Counts come before rows.
4. **Everything maps to something Relate already does.** Each action corresponds to a CLI command or procedure, so the app and the terminal never disagree.
5. **AI drafts, the engine verifies.** Generated Cypher is planned with `EXPLAIN` and repaired before it runs. Generated writes wait for approval.
6. **One codebase, four targets.** The same Rust and GPUI code builds for macOS, Windows, Linux and the browser.

## What was real in the brief

The mockups used sample databases wherever real numbers were available: an agent memory graph, several years of news most-popular lists with points, dates and embeddings, a book list with places, and six extractions of one transcript. Those databases are not in this repository. Numbers quoted in these files show scale and are not test expectations.

## The illustrated brief

The brief itself is one HTML page with mockups of every screen in both themes: [`design/relatitor-design-brief/index.html`](../../design/relatitor-design-brief/index.html). Download it and open it in a browser, and use the Theme switch in its top bar to see either theme.

The brief is frozen at Draft 6. It embeds the Relate mascot as inline SVG, by the owner's approval of publishing it (ADR-0043, ADR-0044); the app never uses the mascot. Changes since Draft 6 are made in the files in this folder, which are the source of truth.

The files in this folder carry the same decisions and layouts in words. Where they differ from the brief, these files and the ADRs win. In particular, the brief's list "What these decisions leave open" was settled on 11 Dec 2026: the palette (ADR-0017, ADR-0018), the light theme choices (ADR-0016, ADR-0018), the map range and basemap defaults (ADR-0022) and places that are areas (ADR-0025). The "five earlier defaults" it lists are decided too: the selection ring (ADR-0018), week start (ADR-0026), Vectors lens sampling (ADR-0027), corrections in the source reader (ADR-0030) and the ontology preview (ADR-0035). The check of native popups over the graph on macOS is partly done: see ADR-0011's Consequences for what spike #15 confirmed and what still needs a person with a real pointer and keyboard (issue #119). The brief's architecture section says results across databases are "merged"; ADR-0039 stacks them and does no joins.
