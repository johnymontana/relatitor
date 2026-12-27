# Inspect multiple Relate databases in Chrome

Use a fresh Chrome profile and synthetic data. Start with [Build and run](README.md#build-and-run)
from a fresh checkout through `npm test`. Install wasm-pack 0.15.1 first if needed
with `cargo install wasm-pack --version '=0.15.1' --locked`. Use Node 22 or newer.
The fixture builder recreates `fixtures/out/`. Keep your own files elsewhere.

From `web/`, run the following commands and leave the last one running.
This serves only generated local assets. Use the same scheme, address and
port for all steps. The server needs no account, API key or deployment.

```sh
node package-playground.js
node package-extension.js
python3 -m http.server 8060 --bind 127.0.0.1 --directory dist
```

| Open | Who owns the data | What remains after closing |
| --- | --- | --- |
| [Standalone viewer](http://127.0.0.1:8060/site/) | The user chooses files. A dedicated worker opens each JSON snapshot read-only. | The original file and any explicitly kept copy. Reopen to read it again. |
| **Fleet → Refresh storage** in that viewer | This origin can list its saved copies and existing named OPFS stores. A separate reader requires an intact, available store. | An imported copy is frozen. A named database may change between opens. |
| [Playground](http://127.0.0.1:8060/playground/) with embed or DevTools | The application owns the writable workers. The inspector borrows authorized reads. | Disconnecting leaves the workers running. Remove the demo data before closing the app. |

## Compare two catalogues

1. Drop `fixtures/out/browser-a.rl` and `browser-b.rl` in that order.
   Keep A with **Keep a copy in this browser**. Close A, choose its saved
   copy and use **Open copy**. Verify the filename and source letters before
   every comparison. Reopening creates a new identity. For the letters below,
   reload and open the two original files in order.
2. Choose **Fleet → Select open → Schema → Compare selection**. A contains
   three nodes and two SET_IN relationships. B contains four nodes and three
   SET_IN relationships. With A as reference B shows `4 · +1` for nodes.
   With B as reference A shows `3 · -1`. **Compare files…** can also read
   files sequentially. Include a plain text file named `bad.rl` to see
   **Unknown** for that column. A failed read supplies no zero counts.
3. In **Query across**, review both targets. Use `{"name":"Mars"}` as the
   JSON parameters. Expect one row per source.

```cypher
MATCH (b:Book)-[r:SET_IN]->(p:Place)
WHERE p.name = $name
RETURN b, r, p ORDER BY p.name LIMIT 25
```

4. Remove the WHERE line and set parameters to `{}`. Expect two rows
   from A and three from B. Use this result for all four views.

| View | What to check |
| --- | --- |
| Individual | Open a graph value in its source and inspect the original. Local node ID 2 identifies Earth in A and Mars (Planet) in B. |
| [Side by side](README.md#compare-result-graphs) | **Compare graphs** and map Book by isbn and Place by name on both sides. Link selections and select Red Mars. |
| [Overlay](README.md#overlay-the-pair) | **Overlay graphs** shows four projected nodes and three edges. Inspect Red Mars and open each original. |
| [Difference](README.md#snapshot-differences) | **Snapshot differences** freezes A and B. Reapply the mappings. Red Mars changes from 512 to 528 pages. B adds a place and an edge. |

Only the returned rows participate. Missing or duplicate keys can prevent a
match. Samples, truncation and stale captures limit conclusions about
absence. These comparisons create no persistent union or shared transaction.

## Inspect an application

Open the playground in a second tab. Note the random Knowledge directory in
the startup message. In the **standalone** viewer refresh storage, select
the named OPFS entry and choose **Open**. The playground's active writer
holds the lock. For an existing idle database, close its writer first and
use **Retry**. Reopen to observe newer commits. Never delete lock files
or initialize missing slots. For Knowledge, keep the writer and use its
registration instead.

1. In the playground choose **Enable inspector**. Review the app and
   origin, attach Memory, Knowledge and Conversation, then select open
   sources. Run the first example under **Example reads and expected
   answers**. Expect one, one and two rows respectively for C-17.
   While Friday is staged, Memory reports busy. Other sources still
   answer. Roll back and rerun before pinning a baseline.
2. Follow [Trace the launch decision](playground.md#trace-the-launch-decision).
   The Knowledge read cites the Friday memo E-17. The Conversation write
   records its use. An inspector Explain creates a new observation.
   A rollback leaves Thursday unchanged. A commit changes one day.
3. Revoke access and reset the demo. At `chrome://extensions` enable
   Developer mode and **Load unpacked** from `web/dist/extension/`.
   Open DevTools for the playground tab, select **Relatitor** and check the
   extension ID. Paste it into the playground, choose **Offer to DevTools**
   and review the connection in the panel. Repeat the same inspection.
4. **Revoke trace** clears trace entries. **Revoke access** releases the
   session and its live results. **Remove demo data** stops the three
   workers and deletes only the generated Knowledge directory. If you
   already closed the page, remove only the recorded directory under
   `relate/` using browser storage tools. Remove saved copies separately
   in the disposable profile. Clearing the origin also erases other apps'
   data on that origin. Keep original files and any needed backups.

## Minimal application

Try the [working Orders example](http://127.0.0.1:8060/example/) first.
For a smaller transaction example put the following two files beside
`dist/example/app.js` after packaging. Repackaging recreates this directory.
Use a separate dedicated worker per database. The SDK owns the handle
from creation. Never transfer the app's write channel to the viewer.

### demo-worker.js

```js
import init, { RelateDb } from "./writer/relate.js";
import { isWasmTrap } from "./writer/trap.js";
import engine, { binding_params, binding_result } from "../embed/viewer/dist/engine.js";
import { createOwner } from "./sdk.js";

await Promise.all([init(), engine()]);
const owner = await createOwner({
  kind:"memory", RelateDb, isWasmTrap, binding_params, binding_result
});
await owner.begin();
try {
  const result = JSON.parse(await owner.execute(
    "CREATE (:Book {title:$title})", JSON.stringify({title:"Red Mars"})));
  if (result.error) throw Error("Write failed");
  await owner.commit();
} catch (error) {
  await owner.rollback();
  throw error;
}
onmessage = async ({data}) => {
  if (data === "stop") {
    await owner.dispose();
    postMessage("stopped");
    close();
  }
};
const port = owner.connect();
postMessage({port}, [port]);
```

### demo.html

```html
<!doctype html>
<title>Inspect Books</title>
<button id="grant" disabled>Enable Books inspection</button>
<button id="stop" disabled>Revoke and stop</button>
<div id="inspector" style="height:80vh"></div>
<script type="module">
import { createRegistry } from "./sdk.js";
import { mount } from "../embed/embed.js";
const registry = createRegistry();
const worker = new Worker("./demo-worker.js", {type:"module"});
const grant = document.querySelector("#grant");
const stop = document.querySelector("#stop");
worker.onmessage = ({data}) => {
  if (data === "stopped") {
    worker.terminate();
    stop.textContent = "Stopped";
    return;
  }
  const books = registry.register({
    name:"Books", kind:"memory", port:data.port, changes:true
  });
  let inspector;
  grant.disabled = stop.disabled = false;
  grant.onclick = async () => {
    grant.disabled = true;
    inspector = mount({
      container:document.querySelector("#inspector"),
      assets:"../embed/viewer/",
      connection:registry.enable({app:"Books demo", origin:location.origin})
    });
    await inspector.ready;
    inspector.focus();
  };
  stop.onclick = () => {
    grant.disabled = stop.disabled = true;
    inspector?.dispose();
    books.revoke();
    registry.dispose();
    worker.postMessage("stop");
  };
};
</script>
```

Open [demo.html](http://127.0.0.1:8060/example/demo.html), enable inspection,
attach Books and run `MATCH (b:Book) RETURN b.title LIMIT 1` in Query across.
Expect Red Mars. Choose **Revoke and stop**. The [snippet test](quickstart.test.js)
runs these two blocks against the staged SDK. See the [SDK guide](sdk.md)
for OPFS, policy hooks and worker errors.

## Limits, privacy and recovery

- **Capacity or timeout** — Allow 32 MiB per JSON file and 64 MiB across
  resident snapshots. Close a local source to free one of four workers.
  At most three reads run concurrently. Keep indexed filters and a small
  LIMIT. A display cap cannot bound intermediate engine work. Check
  [measured budgets](budgets.md), [live limits](live.md#limits-and-retention) and the [verification matrix](verification.md).
- **No source or stale data** — Check the scheme, host, port and storage
  permission. A copied file never tracks the original. Reauthorize after
  a disconnect or reset. Refresh when [change events](changes.md) report
  a gap. Unsupported capabilities remain unavailable until the host
  grants them. Retrying an expired grant requires a fresh user action.
- **Missing panel or wrong tab** — Use the top-level HTTP loopback page
  in the inspected tab and its own ID offer. A managed browser may forbid
  extensions. The [extension guide](extension.md) covers permissions and
  navigation. Use the embed on an allowed development host.
- **Blocked frame, worker or offline asset** — Serve the full directory tree
  over HTTP loopback or HTTPS. Verify Wasm MIME types, frame and worker CSP,
  and Wasm compilation permission. See [mount requirements](embed.md).
  Check the [archive inventory](packages.md) before moving assets.
- **Sensitive data** — The [protocol](protocol.md) carries scoped queries,
  parameters and typed responses. The extension routes them through its
  service worker. Same-origin scripts are inside the trust boundary.
  Use trusted development pages only. [Trace](trace.md) is off by default.
  Statement and diagnostic consent can disclose literals. Revocation cannot
  recall exported data or clipboard contents.

## Release verification

- [ ] Rebuild fixtures and follow the [test matrix](verification.md), including
  both themes, recovery tests and the benchmark. Record browser and OS.
- [ ] [Rebuild and verify](packages.md#rebuild-and-verify) the archives.
  Review license and branding limits before any redistribution.
- [ ] Repeat the two catalogue checks and the launch review in the embed and
  actual docked DevTools. Record keyboard, assistive technology, tab switch,
  navigation, offline and cleanup results separately from automated runs.
- [ ] Check [the tracker](https://github.com/johnymontana/relatitor/issues/752)
  for remaining manual gates. Chrome results establish no other browser support.
