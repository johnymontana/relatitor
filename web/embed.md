# Embed the inspector in a development app

Build the [static viewer](README.md#build-and-run) first. From `web/`, run
`node package-embed.js` and `python3 -m http.server 8060 --bind 127.0.0.1 --directory dist`.
Open [the example](http://127.0.0.1:8060/example/). Inspection starts off.
Type into the host input, enable inspection, check Orders and attach. Inspect
a node, close the inspector and add an order. Reopen to see both records.

For plain hosting copy `dist/embed/` intact under a same-origin directory.
The entry point has no eager viewer imports. Register a dedicated application
worker using the [owner SDK](sdk.md). Run this in a developer's button handler.

```js
import { mount } from "./embed/embed.js";
const inspector = mount({
  container: document.querySelector("#inspector"),
  assets: new URL("./embed/viewer/", document.baseURI),
  connection: registry.enable({app:"Orders",origin:location.origin}),
  theme: "auto",
  onError: error => { statusElement.textContent = error.message; }
});
closeButton.onclick = () => inspector.dispose();
await inspector.ready;
inspector.focus();
```

For a bundler, use `npm pack ./dist/embed`, install the local tarball, import
`mount` from `@relatitor/inspector` and copy the package's entire `viewer/`
folder to the static asset directory. Supply its deployed path as `assets`.
Keep the [protocol](protocol.md) version aligned. Use a height on the
container. Its child iframe follows the available width and height.
Use auto, light or dark for the preferred iframe colour scheme.

Each connected container allows one mount. Separate mounts require independent
grants from separate registries. A new grant from the same registry revokes
the previous one. The ready promise resolves after handshake, before any
database attachment. A blocked frame, missing assets or an expired grant
rejects it. Dispose on unmount, including on navigation. Disposal is idempotent,
removes the frame and listeners and releases inspection without terminating
the host's worker. A revoked connection shows a disconnected state in Fleet.
Remount with a new grant.

Use a trusted HTTPS development origin or loopback. Allow same-origin frames,
modules, workers and fetches. Serve Wasm as application/wasm with
`script-src 'self' 'wasm-unsafe-eval'`. The viewer uses local styles, inline
style properties, blob images and a local NVL bundle. No remote code or
database server is required. Same-origin scripts share authority. The iframe
separates rendering, input and styling, and offers no protection from a
hostile script in the app. Use only assets licensed for your intended use.
