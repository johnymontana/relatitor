# Live application sources in Fleet

The app [registers a source](sdk.md) and grants a single session over a
[dedicated port](protocol.md). It owns its workers and all transactions.
Use trusted development pages. Scripts already running in the same origin
can access other same-origin content.

## Connect and review

A developer controlling the viewer page can pass an authorized connection
directly using the local ES module API. Check the sender, origin and ticket
before transferring a port from another window.

```js
import { ready, acceptLive, detachLive } from "./viewer.js";

await ready;
await acceptLive({port, ticket});
// The user reviews the listings and chooses Attach selected.
// To shut down the viewer's live connection from this page,
detachLive();
```

On a dedicated inspector page, load `index.html#inspect` to skip OPFS
discovery and disable saving copies. The viewer can still open JSON
snapshots that you select. It never opens the host's OPFS registration
as another file or copies its storage.

1. Review the application name, origin, storage kinds and capabilities
   at the top of Fleet. Attaching requires checking each desired source
   and pressing **Attach selected**. Listing issues no database reads.
2. Choose **Refresh live source** for new totals, sample and schema data.
   **Explain query draft** requests a new read-only plan when available.
   The preview lists missing capabilities and per-field errors. A busy
   transaction can be retried after the app finishes it.
3. Select open databases and use **Query across**, **Schema** or
   **Contents** as for local files. Every read is a separate observation,
   including reads within a single catalog. Comparing independently
   sampled results does not guarantee a common transaction boundary.
4. **Close** releases a single tab. **Detach app** releases the entire
   grant. The host can continue writing. Opening another registration,
   even one with an identical name, requires a new review.

## Limits and retention

One application connection can list up to eight live sources. File
workers and borrowed reads share three scheduler slots, with one call at
a time per source. The app enforces its own finite engine deadline and
read-only policy. An inspector timeout aborts its own request. It never
terminates a host worker.

Close, expiry and disconnection remove borrowed results from Query across,
inspector, schema, comparison and snapshot views. Affected mixed runs stop
and retain completed file results. Unsaved standalone file tabs remain
available. Downloads or clipboard writes that the user already completed
outside the viewer cannot be recalled. Native browser storage permissions
and existing host files are unchanged.

After building the viewer and test fixtures as in [the build guide](README.md),
run `node --test live.test.js` from `web/`. For a locally installed Chromium,
set `CHROME_PATH` to its executable. The test uses the staged viewer and the
original writer binding in synthetic development workers on localhost.
