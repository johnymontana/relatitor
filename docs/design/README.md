# Design

Draft 6 was approved on 11 Dec 2026. These notes preserve that brief and document later designs. The [roadmap](../../ROADMAP.md) tracks what shipped, what is on `main` and what remains open.

| File | What |
|---|---|
| [screens.md](screens.md) | Screen layouts, controls and keyboard navigation in the desktop app |
| [Agent context in Fleet](agent-context-fleet/design.md) | Search, evidence, retrievals, references and clarifications, with [user stories](agent-context-fleet/user-stories.md) |
| [Graph composition](graph-composition/design.md) | Matching, agreement, conflicts and evidence by field, with [user stories](graph-composition/user-stories.md) |
| [Browser Fleet](browser-fleet.md) | Proposed read-only browser sources, comparisons and live inspection |
| [Open from Finder](finder-open-rl/design.md) | How the macOS bundle handles local `.rl` files |
| [tokens.md](tokens.md) | Brand colours, role tokens for both themes, label colours, scales, fonts |
| [basemap.md](basemap.md) | Natural Earth layers, features by zoom, tier sizes, what is not yet done |
| [user-stories.md](user-stories.md) | User stories by id, with the milestone each belongs to |
| [cli-map.md](cli-map.md) | Which Relate command or procedure each feature uses |

## Status

- **[v0.3.1](https://github.com/johnymontana/relatitor/releases/tag/v0.3.1)** is the Apple silicon macOS alpha. Fleet includes ontology groups, context search, record comparison and linked clarifications. The [tour](../tour.md#fleet) shows the released workflow.
- **On `main` since v0.3.1**, Fleet can [compare checkpoints](screens.md#since-review), [check recorded retrievals](screens.md#recorded-retrievals), [copy a cited handoff](screens.md#copy-a-cited-handoff) and [trace decision references](screens.md#find-references-to-a-decision). [Compose](screens.md#compose-stores) builds a temporary graph with a conflict list and evidence for individual fields. The macOS bundle also opens files from Finder.

The [feature inventory](../../AGENTS.md#what-the-app-does-today) links each area to its issues. [Architecture](../architecture.md#what-exists) covers implementation and [remaining checks](../architecture.md#not-yet-confirmed). The [Linux build](../linux.md) is experimental and the [browser viewer](../../web/README.md) is read-only.

Accepted [architecture decisions](../adr/README.md) take precedence over the design notes.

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

- [#707](https://github.com/johnymontana/relatitor/issues/707) tracks the remaining step of starting a clarification for one eligible task directly from the reference list. [#708](https://github.com/johnymontana/relatitor/issues/708) proposes activity and backup checks before archiving a context.
- [#735](https://github.com/johnymontana/relatitor/issues/735) also suggests asking one question across an ontology group and comparing query fingerprints across stores. Compose covers the combined graph part of that proposal.
- The [macOS input pass](https://github.com/johnymontana/relatitor/issues/119) still needs real keys, a trackpad and input methods. Include the clipboard and undo checks in both the graph page and GPUI fields. The [locked-screen check](https://github.com/johnymontana/relatitor/issues/154) is separate.
- The [map](basemap.md#defaults) stays offline through zoom 8. [#100](https://github.com/johnymontana/relatitor/issues/100) closed with [proposed ADR-0056](../adr/ADR/0056-map-detail.md). The [pointer check with 5,000 points](https://github.com/johnymontana/relatitor/issues/418) remains open.

See the [roadmap](../../ROADMAP.md) for the wider backlog.

## Principles

1. **Read-only until you say otherwise.** Relate allows one writer per database. Relatitor opens a snapshot and can follow a live writer. Editing takes the writer lease. Confirmed operations such as replacing an ontology can also take a short write lease.
2. **Schema and ontology steer everything.** Completion, Ask, validation of edits and drift reports all read the same two sources.
3. **Show the shape of data, not its bytes.** Vectors render as pictures, points as a map, dates as a calendar. Long text folds. Counts come before rows.
4. **Explain what runs.** The [CLI map](cli-map.md) lists the Relate command or procedure behind each database action and records app-only controls separately.
5. **AI drafts, the engine verifies.** Generated Cypher is planned with `EXPLAIN` and repaired before it runs. Generated writes wait for approval.
6. **One codebase, four targets.** The same Rust and GPUI code builds for macOS, Windows, Linux and the browser.

## What was real in the brief

The mockups used sample databases wherever real numbers were available: an agent memory graph, several years of news most-popular lists with points, dates and embeddings, a book list with places, and six extractions of one transcript. Those databases are not in this repository. Numbers quoted in these files show scale and are not test expectations.

## The illustrated brief

The brief itself is one HTML page with mockups of every screen in both themes: [`design/relatitor-design-brief/index.html`](../../design/relatitor-design-brief/index.html). Download it and open it in a browser, and use the Theme switch in its top bar to see either theme.

The brief is frozen at Draft 6. It embeds the Relate mascot as inline SVG, by the owner's approval of publishing it (ADR-0043, ADR-0044); the app never uses the mascot. Changes since Draft 6 are made in the files in this folder, which are the source of truth.

The owner settled the brief’s open design choices on 11 Dec 2026. They include palette and theme (ADR-0016 to ADR-0018), map range and defaults (ADR-0022), area matching (ADR-0025), selection rings (ADR-0018), week start (ADR-0026), vector sampling (ADR-0027), Reader corrections (ADR-0030) and ontology preview (ADR-0035). ADR-0011 records the macOS popup checks from spike #15 and the remaining work in #119.

Where the brief describes merged results, [ADR-0039](../adr/ADR/0039-across-databases.md) stacks Query across results by database. [Proposed ADR-0057](../adr/ADR/0057-composing-stores-explicit-provenance-tagged-identity.md) describes Compose as a separate action.
