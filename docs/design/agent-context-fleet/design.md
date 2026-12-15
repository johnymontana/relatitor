# Agent context in Fleet

**Draft for discussion.** The starting point is a developer running several agents locally. Each agent keeps its context in its own Relate database. The [user stories](user-stories.md) explore what the developer needs across those databases.

## Proposed destination

I can find what my agents recorded about a decision and check the evidence in each agent's own graph.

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

## Scope under discussion

Start with identifying contexts, finding records and checking sources in desktop Fleet. A review of recent changes, a handoff and a correction are separate stories with different stopping points. The design round covers user needs only. No implementation, engine changes or agent integration is assumed.

## Open questions

1. Which job should lead the first release — finding evidence, reviewing changes, preparing a handoff or correcting stale context?
2. Does one database last for an agent's lifetime, one project, or one task?
3. Which conventions, if any, do these agents share for records, timestamps and links to sources?
4. Where should an investigation end — at the original record, a handoff the user can copy or a proposed edit?
