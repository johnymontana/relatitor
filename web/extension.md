# Local DevTools bridge

This development-only MV3 extension accepts **top-level HTTP** apps on
`localhost` or `127.0.0.1`, including explicit local ports. It needs Chrome
120 or newer with unpacked extensions allowed by the profile. Use a trusted
development page and the extension you built. No web store installation is
required.

## Build and connect

Complete the [viewer build](README.md#build-and-run) with Node 22+ and
run `node package-extension.js` from `web/` after `npm run build`. At `chrome://extensions`, enable Developer mode,
select **Load unpacked**, and choose `web/dist/extension/`. Open the app in
Chrome and open DevTools for that tab. Select **Relatitor** in the panel
strip, under the overflow menu on narrow displays. Copy its extension ID
into your own application's development controls.

Use the [SDK](sdk.md) to register the workers first. Serve `devtools.js`
alongside `protocol.js` and `sdk.js`. The host must explicitly initiate the
connection. Show both the ID and the scope before enabling it.

```js
import { connectDevTools } from "./devtools.js";

let connection;
enableButton.onclick = async () => {
  connection?.revoke();
  connection = connectDevTools({
    registry, extensionId: idField.value.trim(), app: "Agent", ttl: 300_000
  });
  try {
    await connection.ready;
    status.textContent = "Review this app in the Relatitor panel";
    await connection.closed;
  } catch {
    status.textContent = "Check the ID and localhost origin";
    return;
  }
  status.textContent = "Disconnected";
};
disconnectButton.onclick = () => connection?.revoke();
```

`ready` means that Chrome accepted the offer. The panel can now see the
display name and origin. Check both and choose **Connect** in the panel to
request the registered source list. The panel loads the local workbench
in an isolated frame. In Fleet, use Space to check the **Attach** boxes
and Enter on **Attach selected**. The first database reads happen at
attachment. Finish a host transaction and refresh when the owner is busy.
The inspector does not discover or save extension-origin OPFS databases.
The application continues to own any registered OPFS writers.

Choose **Select open**, then **Query across**. Use a bounded read, such
as `MATCH (n)-[r]->(m) RETURN n,r,m LIMIT 10`, and Ctrl+Enter or
Command+Enter. Activate a node or edge in its source's result table to
inspect the original. Use **Fleet** to return to results. Select
**Compare graphs** for a linked pair, overlay or the separate snapshot
difference controls in Query across.

An uninstrumented tab displays setup
guidance. Closing or hiding the panel terminates an active connection.
After navigation, expiry, worker restart, host revocation or **Disconnect**,
enable the app again and use **Retry** and **Connect**. The application keeps
its worker and database handles.

## Authority and lifetime

The panel uses the same [mount lifecycle](embed.md) and locally staged
viewer as an embedded host. The MV3 policy permits local scripts, Wasm
compilation, dynamic styles and local workers. It grants no JavaScript
evaluation permission. The DevTools icon and extension icons are unchanged
local brand files. The package includes BRAND.txt and the viewer licences.
Keep the unpacked build local until redistribution rights have been reviewed.

The manifest requests no permissions, host access or content scripts.
`externally_connectable` lets only the two loopback hostnames above contact
the extension. Chrome supplies tab and document IDs, origin and frame 0 on
the incoming application port. A fresh challenge binds these to a new
[protocol grant](protocol.md). A port request must match all four fields.
The only receiving panel is the packaged extension page. It takes its tab ID
from DevTools. No page-supplied tab selectors, page scans, injected scripts,
global query listeners, JavaScript evaluation or network relay are used.
Chrome's tab lifecycle events provide navigation and removal notifications
without the tabs permission. A tab switch cannot retarget an existing port.

Treat app labels and replies as untrusted. The service worker validates
every JSON frame against its direction, version, connection and bounds.
The owner independently verifies grant, source incarnation and request
sequence and enforces read-only access. Typed results stay in wire strings.
The broker holds up to 32 apps and 32 panels, up to 32 opening handshakes,
and up to 256 used connection IDs until expiry. It never persists graph
data, tickets or logs. Service worker termination loses all routes. Port
loss clears the panel. No automatic reconnect occurs.

An app must trust its own same-origin scripts, workers, the supplied
extension ID and the inspected development build. Chrome isolates other
tabs, frames and origins. Origin checks cannot protect against compromised
same-origin code. The intended app and inspector already have access to
whatever graph data the registration discloses.

## Verification

After the [viewer build](README.md#build-and-run) and extension build, run
`./node_modules/.bin/playwright-core install chromium` and
`node --test extension.test.js panel.test.js` from `web/`. The persistent-context test
uses a new profile with the unpacked extension and real application workers.
The test opens packaged panel pages directly, supplying only DevTools'
inspected tab ID. A separate loopback test exercises both sides of the
protocol over simulated JSON ports in a real browser. Use
`EXTENSION_CHROME_PATH` for a compatible alternative test executable that
supports unpacked extensions. A managed browser can forbid loading them.

For the hands-on Chrome pass, check the actual panel registration and
keyboard focus in a new profile. Check light and dark themes, undock and dock to a side
and the bottom, and shrink the panel. Use Tab, Space and Enter to inspect
the same record from the keyboard. Check that switching away hides the
workbench and closes the connection. Show the panel again, grant a new
session and verify that there is exactly one inspector frame. Try two tabs
with identical labels and different data. Revoke the first, reload the second and verify that old
records disappear. Stop the service worker in Chrome's extension tools.
Verify the panel disconnects and only a fresh authorization restores the
route. Close DevTools and confirm a host write succeeds. Record the browser
version, OS, theme and result of each check before claiming manual coverage.
