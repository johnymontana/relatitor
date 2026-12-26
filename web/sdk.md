# Opt-in owner SDK

Use only on a trusted development page. Importing `sdk.js` on the app page
loads the [inspection protocol](protocol.md) and [trace helpers](trace.md). There is no discovery
listener, engine open or registration until the app explicitly opts in.
Use one dedicated worker for each owner. Keep app RPC separate from the
inspector's port.

## In the app worker

Install `@relate/relate-wasm@1.6.0` and use the matching locally built
`dist/engine.js` and `engine_bg.wasm` for Rust's typed wire conversion.
Serve Wasm as `application/wasm`. Resolve the npm package as a module
with its Wasm and original storage snippet alongside it. The viewer's
read-only storage shim cannot be used to open a writer.

```js
import init, { RelateDb } from "@relate/relate-wasm";
import { isWasmTrap } from "@relate/relate-wasm/trap.js";
import engine, { binding_params, binding_result } from "./dist/engine.js";
import { createOwner } from "./sdk.js";

await Promise.all([init(), engine()]);
const owner = await createOwner({
  kind:"opfs", name:"demo", RelateDb, isWasmTrap, binding_params, binding_result,
  timeoutMs:30000, inspectMs:5000, allow:request => request.op === "read",
});
const port = owner.connect();
postMessage({port}, [port]); // to the trusted app page only
```

Use `kind:"memory"` with no store name for an ephemeral database. The
owner creates the original writable handle with safe mode, 16 MiB expression
and 128 MiB logical graph limits. An existing unmediated connection cannot
be registered. All host operations must go through this owner. They use
the published API's plain parameter JSON and return its envelopes unchanged.

```js
await owner.begin();
try {
  const result = JSON.parse(await owner.execute(
    "CREATE (:Book {title:$title})", JSON.stringify({title:"Red Mars"})));
  if (result.error) throw Error("Write refused");
  await owner.commit();
} catch (error) {
  await owner.rollback();
  throw error;
}
```

An inspector request during a transaction gets `busy`, even when a failed
statement requires rollback. Host-only `executeScript` returns each envelope
through the first error. Host-only `reset` erases this store, discards any
open transaction and reinstalls its deadline. Use `await owner.dispose()`
before terminating the app worker. If the binding traps, discard the worker
and create a new owner.

## On the app page

Only the trusted app receives the private worker port. Use the matching
storage kind and an app-chosen display name. Keep registration and access
separate. Call `enable` only after the user approves the intended peer.

```js
import { createRegistry } from "./sdk.js";
import { connect } from "./protocol.js";

const registry = createRegistry();
const books = registry.register({name:"Books",kind:"opfs",port,explain:false});
const available = registry.list(); // metadata only
const grant = registry.enable({app:"Demo",origin:location.origin,ttl:120000});
// A local inspector can instead receive grant.port and grant.ticket.
const client = connect(grant.port,grant.ticket);
await client.ready;
const wire = await client.read(books.source,"MATCH (n) RETURN count(n) AS total");
grant.revoke();
books.revoke(); // equivalent to registry.unregister(books.source)
registry.dispose();
```

Each grant covers the current roster, up to eight sources. The registry
permits one active client. Revocation, loss of a registration or another
enable closes the previous connection, settles outstanding requests and
ignores late replies. Duplicate names are allowed. A new registration
requires a fresh port from `owner.connect()` and gets a new identity.
Connect again after reviewing it. Detaching leaves the original writer
usable. The app must revoke a worker registration on worker failure or
before terminating it. Browser port closure notifications vary.

The synchronous `allow` predicate defaults to allowing read and classify
attempts. Set `explain:false` on registration when explanations are
unavailable. The inspector uses a typed JSON parameter map. Only a
single-statement call with owner-enforced read access or non-executing
classification is allowed. There is no client control over engine options.
Every inspection uses a positive deadline up to the host deadline (maximum
30 s), then restores the host setting. Cancellation drops queued work and
late results. Synchronous Wasm execution stops only at an engine deadline
check. The 8 MiB envelope, result and encoded frame checks are transfer
limits, not bounds on total engine memory.

## Verify

From `web/`, after the normal viewer build, run

```sh
node --test sdk.test.js
../crates/relatitor/web/node_modules/.bin/tsc --strict --noEmit --target es2023 --module nodenext --lib es2023,dom,esnext.disposable sdk-consumer.test.ts
```

The synthetic worker fixtures test two memory stores and an OPFS writer
in a fresh Chromium profile. They also simulate a trap at the conversion
boundary. Do not bundle the host test RPC in production.
