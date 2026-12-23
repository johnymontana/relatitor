# Agent context in Fleet

**Approved on 14 December 2026.** The [user stories](user-stories.md) follow a release decision across three agents, from choosing databases to reviewing a clarification. The [roadmap](../../../ROADMAP.md) tracks delivery.

## Destination

I can search my agents' databases individually or by shared ontology name, follow a claim to its source and approve a linked clarification in another agent's graph.

## Decisions

| Decision | Why it matters | Alternative set aside |
|---|---|---|
| Start with a topic and its evidence (AF2–AF5) | A developer can verify a specific claim even when the agent that recorded it finished weeks ago. | Starting with a live activity dashboard or a list of recently modified files |
| Support long-lived agents, project contexts and individual runs (AF1) | The same agent can leave several databases behind. The developer needs to distinguish the relevant project, task or run. | Treating an agent name as a unique database identifier |
| Support a mix of shared and custom schemas (AF2–AF4, AF11) | A known schema can explain source links. A custom graph may still contain the deciding evidence. | Requiring every agent to adopt a single memory schema before its records are useful |
| Let the developer propose a change to another agent's database (AF12–AF15) | The developer can act on verified evidence and decide exactly what crosses the database boundary. | Ending at inspection or clipboard export, or propagating records automatically |
| Suggest an agent, project or run name from the path and available metadata, with a user correction (AF1) | Many stores have the same filename. A hint saves setup, and the developer can distinguish a working copy from a backup. | Requiring agents to register, making the user label everything or treating an inferred name as definitive |
| Include text, graph connections and semantic similarity in the first version (AF2–AF4, AF16) | A task may use “export API” while the decision calls it a “legacy download endpoint”. A source can be linked without matching either phrase. | A first version limited to exact wording or links from literal matches |
| Use each database's stored ontology alongside its schema, suggested and manual mappings, and generic graph browsing (AF11, AF17, AF18) | The ontology can explain what a relationship means. The developer can correct a suggestion or keep exploring without a mapping. | Guessing from label names alone, requiring an ontology, or supporting only known schemas |
| Add a clarification linked to the destination record and cite the source (AF12–AF15) | The agent's original task remains available for inspection. The developer can see why the clarification was added. | Overwriting the task or copying the entire source conversation |
| Group by the stored ontology name, matching case across versions (AF22) | Developers can compare versions together while keeping names that differ only in capitalisation distinct. | Ignoring case or splitting groups by version |
| Check ontology names only at the user's request and cache the results (AF22) | The name requires a database read. Browsing Fleet can reuse the results while leaving agents' stores closed. | Opening databases automatically when listing or regrouping them |
| Offer guided setup when semantic search is unavailable (AF19) | The developer can keep investigating while learning what that database needs for search by meaning. | A silent fallback or automatic indexing of every database |
| Keep the source reference and a short reviewed excerpt with the clarification (AF20) | The evidence remains readable after a temporary run disappears. The developer chooses what leaves the source context. | A fragile link alone or a full copy of the source |
| Offer an existing mapping first, then a separately approved new node type and relationship (AF21) | The developer can adapt a destination with no suitable place for notes while retaining control of its ontology. | Requiring an existing mapping in every case or silently changing the ontology when saving a note |

## Scope

The original 17 stories (AF1–AF5 and AF11–AF22) cover choosing contexts by agent or ontology name, searching by text and meaning, following evidence and reviewing a cited clarification. That workflow shipped in v0.3.0. [v0.3.1](https://github.com/johnymontana/relatitor/releases/tag/v0.3.1) also includes the [2.4 example](../screens.md#a-fleet-home), coverage for omitted text fields and a choice of citation routes.

Of the five deferred stories, AF6–AF8 are implemented on `main`. AF9 has a read-only review and AF10 remains a proposal.

| Story | What I can check | Limit |
|---|---|---|
| AF6 · [Since review](../screens.md#since-review) | Has the checkpoint advanced since I marked this store reviewed? | Only a complete baseline of up to 1,024 node IDs supports a check for additions. |
| AF7 · [Recorded retrievals](../screens.md#recorded-retrievals) | Which runs logged a retrieval of this record? | Requires a unique stored ID on the record and a mapped event link in the same store. |
| AF8 · [Cited handoff](../screens.md#copy-a-cited-handoff) | Which passages and fields will I copy? | Copy verifies the sources. Sending the text to an agent is up to the user. |
| AF9 · [Find references](../screens.md#find-references-to-a-decision) | Which tasks cite an earlier decision in the replacement release? | Read-only. Starting a clarification directly from a task in this list remains open in [#707](https://github.com/johnymontana/relatitor/issues/707). |
| AF10 · [Activity and backup review](https://github.com/johnymontana/relatitor/issues/708) | Which contexts could I archive safely? | Proposed. An idle writer tells us too little about recent use or backup coverage. |

[Compose](../graph-composition/design.md) is a separate workflow for stores with a shared ontology name. Agent orchestration, continuous synchronisation and bulk corrections remain outside this design.

## The problem

The docs agent still recommends supporting an old API. The coding agent wants to remove it. Before I steer either one, I need to know which project and release each record belongs to and where it came from. A more recent record may quote an older discussion. Two agents may have copied the same source.

A record tells me what a graph stores. A citation tells me which source a task references. A retrieval event tells me which run recorded access to a record. None of these establishes whether an agent followed the guidance.

## What exists

- [Fleet home](../screens.md#a-fleet-home) finds recents and watched folders. It groups similar names, supports tags and reports checkpoint and writer information. Two copies called `memory.rl` can belong to different projects. A writer lease alone identifies neither the agent nor its task.
- [Compare and Query across](../screens.md#g-compare-and-query-across-the-fleet) compare contents using fields chosen per database or run the same read across selected databases. The [Fleet reader](../../../crates/relatitor-core/src/fleet/read.rs) uses up to three readers and skips active writers. Each store has its own snapshot.
- The [Fleet table](../../../crates/relatitor-core/src/fleet/table.rs) groups by filename or cached ontology name and keeps selection by path. [Listing metadata](../../../crates/relatitor-core/src/engine.rs) lacks the ontology name. The [ontology service](../../../crates/relatitor-core/src/ontology.rs) reads the stored document through a database session. The [fixture](../../../fixtures/src/ontology.yaml) illustrates separate top-level `name`, `id` and `version` fields.
- [Node search](../../../crates/relatitor-core/src/search.rs) searches one database using fulltext indexes or a limited set of name-like properties. This can miss the body of a message. The inspector can follow relationships within that database.
- [Search by meaning](../../../crates/relatitor-core/src/explore/meaning.rs) already resolves the embedding model and index dimensions per database. The ontology can declare the model for a property, node or whole graph. A matching dimension alone cannot identify the model.
- [Ontology](../../adr/ADR/0035-ontology-studio.md) reads the stored document and checks for drift. [Reader](../../adr/ADR/0030-source-reader.md) lets the user correct a detected mapping. [Search contexts](../screens.md#search-contexts) offers per-database mappings for claims and evidence links.
- The [design brief](../../../design/relatitor-design-brief/index.html#data) includes an agent memory graph where a statement links to a message through `EXTRACTED_FROM`. That is one example of evidence an agent might store. Other graphs may lack sources entirely.

## Constraints from existing decisions

- [Discovery](../../adr/ADR/0037-fleet-discovery.md) reads metadata only. Browsing the list leaves the agents' stores closed. A checkpoint is a database observation, never proof of a completed task.
- [Read-only access](../../adr/ADR/0006-read-only-by-default.md) and [busy databases](../../adr/ADR/0038-busy-databases.md) apply. A busy store must not prevent checking others. A directory can be followed live when opened individually. A writer-held `.rl` cannot be read directly.
- [Across databases](../../adr/ADR/0039-across-databases.md) keeps search results attributed to each database. A local node ID cannot establish identity across stores.
- [Settings](../../adr/ADR/0051-settings-in-a-relate-store.md) currently uses canonical paths for these stores. Moving a database or reusing its path complicates identity. [AI sharing choices](../../adr/ADR/0033-ai-data-sharing.md) belong to individual databases.
- [Semantic search](../../adr/ADR/0028-search-by-meaning.md) currently uses OpenAI for the typed query. Explain what leaves the device before submission. The [existing flow](../../architecture.md#search-by-meaning-issue-93) keeps database vectors and matches local. A user can still search locally by text and follow relationships.
- [Staged editing](../../adr/ADR/0036-staged-editing.md) keeps the target database in charge of validation and commit. The [Ask review flow](../../../crates/relatitor-core/src/edit/generated.rs) provides a precedent. The user enters edit mode, the app resolves targets under the writer lease and the user reviews the actual changes. Only Commit writes them, in one transaction.

## How the stories fit together

### Recognise the context

A watched folder contains three stores named `memory.rl`. Fleet suggests “Docs”, “Exporter project” and “Compatibility run 81” from the paths and metadata. Correcting “Exporter project” to “Coding agent · Exporter” changes the display name. The original path stays visible. Opening Fleet alone never reads the ontology or asks a model to identify the agent.

### Group by ontology name

Choose **Group by → Ontology name** in Fleet to see databases that share the same stored ontology name. In this example the developer can select the two databases in *Agent Memory* to search together, then add a test run by hand.

| Ontology name | Databases | What the developer can check |
|---|---|---|
| Agent Memory (2) | `docs.rl` and `exporter.rl` | The first uses version 1.2 and the second uses 1.3. |
| Test Results (1) | `run-81.rl` | The test agent uses different terms for observations and sources. |

**Grouping and refresh rules**

- Keep filename grouping available. Trim surrounding whitespace from the stored top-level `name` and use a case-sensitive match. `Agent Memory` and `Agent memory` form separate groups. Versions of `Agent Memory` belong together. Show version and identifier per database when available. An unsaved ontology draft leaves membership unchanged.
- Opening Fleet or switching grouping uses cached results and shows when each name was last checked. Neither action opens a database. The user chooses the databases and runs **Check ontology names**. Show the scope before the read-only check, cache the results and refresh the groups. After saving an ontology or detecting an external change, Fleet needs a fresh check. An earlier name remains a dated hint.
- Distinguish a checked database with **No ontology** or an **Unnamed ontology** from **Not checked** or an unavailable read with a reason. Show an earlier name only as a hint if a refresh fails. Other databases can still be grouped.
- Group selection respects filters and includes only the displayed members. Show the actual targets before search, Compare or Query across. A shared name alone says nothing about matching definitions or embedding models. Mapping and validation stay per database. A proposed clarification always has one chosen destination.

### Search and follow the source

The developer selects the three contexts and searches for “export API”. These illustrative results show why each record belongs in the investigation.

| Context | What the developer sees | Why it appeared |
|---|---|---|
| Coding agent · Exporter | Task T-42 says “Remove export API in 2.4”. | Text match in the title |
| Docs | A statement says “Keep the legacy download endpoint available through 2.4”. | Similar meaning in a database with a compatible index |
| Docs | The statement links to a message citing decision D-17. | The stored relationship leads from the statement to its source |
| Compatibility run 81 | “Export API compatibility test passed.” | Text match in a test result |

A similar phrase gives the developer a lead. Inspecting the message and D-17 lets them check that both names refer to the same endpoint and that the release commitment applies. A passing test alone cannot establish that commitment. Keep each result's agent and database visible. Show which forms of search ran per database.

If Compatibility run 81 lacks a usable vector index, search its available text and follow connections. Show “Search by meaning unavailable · No vector index” beside the result and offer **Set up search by meaning** for that database. Explain the missing step, whether it involves choosing the original model, identifying an embedding property or preparing a compatible index. State which text would leave the device and any changes required before the developer proceeds. They can dismiss setup without losing results, or recheck readiness and rerun search after setup. A Fleet search never creates an index or embeds stored records on its own.

### Interpret each graph

Once the developer requests a read, use the stored ontology's descriptions, types, properties and relationship endpoints with the actual schema. For example, the docs ontology may describe `Statement.text` as an extracted claim and `EXTRACTED_FROM` as the link to its original `Message`. Show why Fleet suggested that interpretation and let the developer confirm, correct or replace it. A manual mapping can be saved and reused where it fits. Changing the mapping leaves the database's ontology intact.

If the document is missing, invalid or disagrees with the data, explain the gap and keep generic search and graph browsing available. A relationship called `MENTIONS` may lead to useful context without establishing a source. Show the actual path and avoid assigning a meaning the user cannot verify.

### Add the clarification

The developer selects D-17 and proposes “Keep the export API through 2.4. Revisit removal after 2.4.” In a destination that supports notes on tasks, the review could look like this.

| Record | Proposed result | Where it lives |
|---|---|---|
| Task T-42 | Keep the original task text and status. | Coding agent |
| New note | Store the clarification, a reference to D-17 and a short excerpt the developer reviewed. | Coding agent |
| New relationship | Link the new note to T-42 using the destination's existing vocabulary. | Coding agent |
| Decision and message | Leave both untouched. | Docs |

The relationship connects two records in the destination. The citation identifies evidence in the source database. The distinction matters because Relate IDs are local to a database. `Note` and `Task` illustrate one possible mapping. The developer sees the actual target types, properties, link direction and citation before committing. No ontology change is implicit.

### Keep the evidence readable

Review the proposed wording separately from the quotation. For example, the developer chooses a reference to the Docs agent's release decision D-17 and the excerpt “Keep the legacy download endpoint available through 2.4”. They can shorten the selection before sharing. Show exactly which reference and words will be copied. If the source moves, changes or disappears, the approved excerpt remains as it was when shared. Identify an unavailable source and avoid linking to a different record that reused the path.

### When the destination needs new types

First offer to map the clarification and citation to an existing type and relationship. If neither fits, let the developer keep the draft or propose a type such as `Clarification` and a relationship such as `CLARIFIES` to `Task`. These names are examples.

1. Review the proposed type, properties and relationship direction separately. With a stored ontology, show the [Ontology studio diff](../screens.md#f-ontology-studio) before a confirmed save. With no stored ontology, make any proposed first document explicit. Saving a document leaves graph constraints unchanged.
2. Once the mapping is valid, review the actual note, excerpt, citation and link in the destination. Only the later Commit writes these records. If the developer declines the type proposal, keep the draft available for remapping. If they save an ontology and then discard the note, the earlier ontology save remains in effect.

Recheck the chosen task when entering edit mode. A busy database or a changed task calls for a fresh look. [Validation](../../../crates/relatitor-core/src/edit/validation.rs) blocks constraint violations and requires acknowledgement of ontology warnings for the reviewed revision. Committing the note and link together leaves the task intact. It does not establish whether an agent has read the note.

## Research questions for planning

These questions guided the original design. [Architecture](../../architecture.md#agent-contexts-in-fleet) documents the implemented checks, including file identity, search coverage and rechecking a task under its writer lease.

- Which changes can invalidate an earlier ontology name without a detectable change to the checkpoint metadata? Verify behaviour when a database is replaced, renamed or locked.
- Which setup steps can Relatitor guide directly for existing vectors, missing vectors and unsupported models? Verify the path to a usable index without implicit writes or sharing stored text.
- Can a citation reliably reopen its source after a move or detect a different database at the same path? Check stable record keys where available.
- Which real agent ontologies explicitly describe claims and evidence? Check what can be mapped confidently, including missing or outdated declarations.
- How should searches across different embedding models present relevant results without treating raw similarity scores as interchangeable? Check search coverage and cost on representative stores.
- Can a proposal be resolved against the current target under its writer lease without applying it to a different record? Check changes between search and review.
