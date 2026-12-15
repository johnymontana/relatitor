# Agent context in Fleet

**Design in progress.** The first discussion settled the goal and the kinds of databases Fleet needs to support. The [user stories](user-stories.md) work through a release decision and propose what the developer should be able to do.

## Destination

I can find what my agents recorded about a topic, trace it to its sources and propose a change to another agent's database for my approval.

## Decisions from the first discussion

| Decision | Why it matters | Alternative set aside |
|---|---|---|
| Start with a topic and its evidence (AF2–AF5) | A developer can verify a specific claim even when the agent that recorded it finished weeks ago. | Starting with a live activity dashboard or a list of recently modified files |
| Support long-lived agents, project contexts and individual runs (AF1) | The same agent can leave several databases behind. The developer needs to distinguish the relevant project, task or run. | Treating an agent name as a unique database identifier |
| Support a mix of shared and custom schemas (AF2–AF4, AF11) | A known schema can explain source links. A custom graph may still contain the deciding evidence. | Requiring every agent to adopt a single memory schema before its records are useful |
| Let the developer propose a change to another agent's database (AF12–AF15) | The developer can act on verified evidence and decide exactly what crosses the database boundary. | Ending at inspection or clipboard export, or propagating records automatically |

## Scope

The leading stories cover choosing local contexts in desktop Fleet, searching them, inspecting available sources and reviewing a proposed change in a chosen destination. A search can end with a useful answer even if the developer decides to change nothing.

Activity monitoring, tracing what a run retrieved, clipboard handoffs, bulk corrections and archiving are separate candidates. Agent orchestration, continuous synchronisation and a merged graph fall outside this proposed workflow.

## The problem

The docs agent still recommends supporting an old API. The coding agent wants to remove it. Before I steer either one, I need to know which project and release each record belongs to and where it came from. A more recent record may quote an older discussion. Two agents may have copied the same source.

Fleet already answers “Which databases do I have?” The next question is “Which of these contexts can help me make this decision?” A record in a database tells me what was stored. Only a recorded retrieval or run can tell me what an agent actually used.

## What exists

- [Fleet home](../screens.md#a-fleet-home) finds recents and watched folders. It groups similar names, supports tags and reports checkpoint and writer information. Two copies called `memory.rl` can belong to different projects. A writer lease alone identifies neither the agent nor its task.
- [Compare and Query across](../screens.md#g-compare-and-query-across-the-fleet) compare contents using fields chosen per database or run the same read across selected databases. The [Fleet reader](../../../crates/relatitor-core/src/fleet/read.rs) uses up to three readers and skips active writers. Each store has its own snapshot.
- [Node search](../../../crates/relatitor-core/src/search.rs) searches one database using fulltext indexes or a limited set of name-like properties. This can miss the body of a message. The inspector can follow relationships within that database.
- The [design brief](../../../design/relatitor-design-brief/index.html#data) includes an agent memory graph where a statement links to a message through `EXTRACTED_FROM`. That is one example of evidence an agent might store. Other graphs may lack sources entirely.

## Constraints from existing decisions

- [Discovery](../../adr/ADR/0037-fleet-discovery.md) reads metadata only. Browsing the list leaves the agents' stores closed. A checkpoint is a database observation, never proof of a completed task.
- [Read-only access](../../adr/ADR/0006-read-only-by-default.md) and [busy databases](../../adr/ADR/0038-busy-databases.md) apply. A busy store must not prevent checking others. A directory can be followed live when opened individually. A writer-held `.rl` cannot be read directly.
- [Across databases](../../adr/ADR/0039-across-databases.md) keeps results attributed to each database. No cross-database joins. Equal node IDs in separate stores carry no shared identity.
- [Settings](../../adr/ADR/0051-settings-in-a-relate-store.md) currently uses canonical paths for these stores. Moving a database or reusing its path complicates identity. [AI sharing choices](../../adr/ADR/0033-ai-data-sharing.md) belong to individual databases.
- [Staged editing](../../adr/ADR/0036-staged-editing.md) keeps the target database in charge of validation and commit. The [Ask review flow](../../../crates/relatitor-core/src/edit/generated.rs) provides a precedent. The user enters edit mode, the app resolves targets under the writer lease and the user reviews the actual changes. Only Commit writes them, in one transaction.

## Worked example for discussion

A long-lived docs agent records “Support the export API through 2.4”. Its graph links the statement to a message citing release decision D-17. A coding agent's project database lists “Remove export API in 2.4” as a task. A test agent's one-off run stores results in a custom graph. The developer searches all three for “export API” and checks the sources. The test result establishes that a compatibility test passed. Only D-17 specifies the support commitment.

The developer chooses the coding agent's project database and proposes “Keep the export API through 2.4. Revisit removal after 2.4.” The review identifies D-17, the destination and the proposed record. The developer can reject the proposal. If they proceed, the destination's editing rules apply. The docs and test databases remain unchanged. Whether to add a clarification or revise the existing task is still open.

## Open questions for the next discussion

1. How should a developer recognise the right agent, project or run when several stores have similar paths?
2. Should a topic search find direct text matches, related graph records or results similar in meaning?
3. What should the developer be able to do when Fleet does not recognise a graph's schema?
4. How should a proposal handle an existing record that conflicts with the evidence?

## Questions to verify later

- What durable reference, if any, lets a developer reopen the same source after its database moves or a run's directory is reused?
- Which records can be searched and traced in representative agent databases, and what coverage can Fleet report accurately?
- Can a proposal be resolved against the current target under its writer lease without accidentally applying it to a different record? Check changes between the search and the review.
