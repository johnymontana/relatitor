# Owner trace

Tracing is optional and per registration. A plain grant gives no trace
history. Add `trace:true` when registering, then activate tracing explicitly
in trusted app code for the current connection. Renew consent after each
reconnect.

```js
const books = registry.register({name:"Books",kind:"memory",port,trace:true});
const grant = registry.enable({app:"Demo",origin:location.origin});
books.trace.start(); // metadata only
// Transfer grant.port and grant.ticket to the reviewed client.
books.trace.pause();
books.trace.resume();
books.trace.clear();
books.trace.revoke(); // stop capture without ending read access
```

Every start replaces the consent and clears prior history. Use
`books.trace.start({text:true})` **only after consent to original Cypher**.
This includes literals and comments. Independently,
`books.trace.start({diagnostics:true})` allows timing detail and a plan if
present in the returned envelope. Plans may contain literals. To opt into
both, set both flags. Each field is limited to its first 4,096 characters.
A later Explain is a separate inspector operation and may have a different
plan. No raw parameter map, returned data, exception or notification is
copied into trace events. Never store trace events or forward them off device.

## Inspecting the stream

Use a separate `TraceBuffer` from `sdk-trace.js` for each source and
generation. Subscribe before performing any reads. Pass `message.event`
to `buffer.push` only for that source's validated `trace` messages.
The buffer updates its `consent`, `paused` and `dropped` state from control
events and stores query metadata in `events`. Clear and release every
buffer on detach. Use `await client.control(source, action)` with `pause`,
`resume` or `clear` after host authorization. Observe confirmation on
the event stream. A host suspension requires host resume. Inspector controls
cannot authorize or increase access.

Each event carries a source-local sequence number, wall-clock timestamp,
operation, app or inspector origin, transaction state **before** the operation,
duration in whole milliseconds, status and returned row count. App statement
statistics include created and deleted nodes and relationships and properties
set where available. Scripts aggregate observed envelopes through the first
failure. Reads do not infer external commits. The stream covers mediated
calls only. A trapped worker retires its registration and clears history.

The worker never waits for a subscriber. It skips diagnostic parsing for
operations exceeding 1 MiB of raw envelopes. A maximum of 32 query events or
64 KiB may await acknowledgement on the worker hop. Delivery also follows
the [protocol limits](protocol.md). The client retains up to 128 events
and 128 KiB of encoded events per source. Sequence gaps and evictions appear
in `dropped`. The next event reports losses, so silence does not prove
complete coverage. Pauses omit new operations and consent transitions can
discard in-flight events.

## Reproduce

From `web/` after the pinned build, run `node --test trace.test.js` and
`node trace-bench.js`. Set `CHROME_PATH` for local Chromium. On Linux with
an AMD EPYC 9V74, headless Chromium 156.0.8078.79 and Node 24.22.3, one
local run measured 0.175 ms per read with tracing off and 0.421 ms with
metadata enabled. The benchmark warms up each mode then alternates order
across 11 pairs of 24 sequential in-memory `RETURN 1 AS n` calls. The
reported median per-read times include application JSON decoding in the
worker and exclude setup, round trips and client rendering. Variance depends
on hardware, engine workload and contention. These figures are informational.

## Timeline in the workbench

Open **Fleet → Timeline** after connecting. The combined list shows recent
operations by wall clock. Two workers can report the same millisecond and
their clocks may differ. Only sequence within one registration orders its
events. Gaps, pauses, an unsupported source or tracing off mean incomplete
coverage. Select one source for pause, resume and clear. Clear removes that
source's trace entries. Revoking trace in the host removes trace details
even when the inspector stays attached. Revoke the connection to discard
live results and pinned captures too.

Select an event with Enter to inspect permitted fields. An ordinary app
`execute` does not certify a read, even when no rows changed. To make a
retrieval eligible, call `await owner.read(statement, paramsJSON)`. This
uses Relate's read-only execution option. The owner only marks successful
reads, including inspector reads. With statement consent, attach that
source, review the full statement, supply the missing parameters and choose
**Explain read**. The owner classifies without executing. This is a new
plan against current state. Hidden or possibly truncated text, errors, writes,
unattached sources and missing Explain capability disable this action.
Plans from the original operation appear only when recorded in diagnostics.
