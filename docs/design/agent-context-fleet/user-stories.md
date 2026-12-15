# User stories for agent context in Fleet

These are candidates for the [design discussion](design.md). Each reads “As a developer working with several local agents, I want to … so that …”. The IDs extend the [existing Fleet stories](../user-stories.md) for this discussion. No milestone has been assigned.

## A release decision

I asked my coding agent to remove the old export API. My docs agent still lists it as supported. Both have a database called `memory.rl`. A third agent ran the compatibility tests. I want to settle the question before I ship release 2.4.

| Id | I want to | So that |
|---|---|---|
| AF1 | recognise each context by agent, project and task, even when the filenames match | I can select the three agents working on this release and leave out an old copy |
| AF2 | look for “export API” once across those contexts and see matching passages with their agent and database | I can find the discussion without knowing what each agent calls a decision |
| AF3 | see which contexts I searched, what each search covered and which ones I could not read | I can tell a search with no matches from an agent whose records I still need to check |
| AF4 | follow a stored claim to the message, test result or document it cites and return to my place in Fleet | I can check the original wording and see when the source is missing |
| AF5 | put the two claims beside each other with their sources, dates and release names where available | I can tell a disagreement about 2.4 from a plan for 2.5 |

### Example outcome

The coding agent cites “remove after 2.4” and the docs agent cites “supported through 2.4”. Both statements can be true. I keep the API in 2.4 and check the compatibility tests before shipping. If the test agent holds its `.rl` file open, Fleet accounts for it as unavailable. The two readable agents' records stay useful.

## Other moments worth designing for

| Id | I want to | So that |
|---|---|---|
| AF6 | return after an overnight run and see which contexts changed since my last review, with new records where the graph supports that comparison | I know where to resume without rereading every conversation |
| AF7 | check whether a particular run retrieved the decision, when the agent records that link | I can distinguish a missing decision from one the agent never consulted |
| AF8 | choose a few records and sources, review exactly what I will share and copy a handoff for the next agent | I can pass on the decision without exposing an unrelated conversation |
| AF9 | find other contexts that still quote a superseded decision and review a correction for each one | I can fix the affected projects while preserving historical records and exceptions |
| AF10 | recognise which project contexts are still in use and which are old experiments before backing them up | I can clean up after a release without mistaking an idle agent for an abandoned one |

## Cases to try against the stories

- Two matches quote the same source. I can recognise that both depend on one piece of evidence.
- A graph stores a summary with no link to the original message. I can read the summary and tell that its source is unknown.
- A search checks only titles. It tells me that the bodies were outside its scope.
- A user has selected three contexts. A fourth database appears in the watched folder during the search. Its contents stay outside that search.
