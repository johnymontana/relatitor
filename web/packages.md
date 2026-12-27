# Browser packages

Use a single build for the app owner, inspector and extension. The
[Web viewer workflow](../.github/workflows/web.yml) verifies all six
archives offline on loopback after building the pinned dependencies.
It retains four named artifacts. Download the artifact and extract its
contents to find the file listed here.

| CI artifact | File | Contents |
| --- | --- | --- |
| `relatitor-web-viewer` | `viewer.zip` | First-party Relatitor viewer, its local worker, read-only binding, GPUI, fonts and graph code |
| `relatitor-inspection-sdk` | `sdk.zip` | Owner and registry, trace and change helpers, protocol, app side of the DevTools bridge, typed wire conversion Wasm, declarations and guides |
| `relatitor-embed-loader` | `loader.zip` | Browser ESM mount function, protocol and declarations. The viewer must be supplied separately |
| `relatitor-web-inventory` | `inventory.json` | Version pins, archive SHA-256, byte count, member names and allowed use for every archive, including local builds |

Three additional archives are for private Relatitor development and
verification only. CI tests these on the runner and omits them from uploads.

| Local build | Contents | Reason |
| --- | --- | --- |
| `embed.zip` | Loader with a sibling `viewer/` directory | No independent permission recorded to distribute the NVL viewer as part of a third-party app |
| `extension.zip` | MV3 extension rooted at `manifest.json`, with its own `viewer/` | Embedded NVL and the original Relate icons have separate restrictions |
| `playground.zip` | Sibling `playground/` and `embed/` directories | Same NVL restriction, plus a synthetic writable test host |

## Rebuild and verify

Follow [Build and run](README.md#build-and-run) through `npm run build`.
Use Python 3.11 or newer. From `web/`, run the following commands.
The packaging step uses locked Cargo metadata to collect upstream
notices. Use `CARGO_NET_OFFLINE=true` once the registry sources are cached
if building offline.

```sh
node package-playground.js
node package-extension.js
python3 package-release.py
./node_modules/.bin/playwright-core install chromium
node --test release.test.js
```

The output is in `web/dist/release/`. The tests unpack into temporary
directories, compile a new TypeScript app, run the SDK and embed with a
real in-memory owner, serve the archive sites below a path prefix and
load the archived extension in a fresh profile. Set `CHROME_PATH` for
the site test. The extension test uses Playwright Chromium or a compatible
`EXTENSION_CHROME_PATH` where unpacked extensions are permitted.
Test results appear in the terminal and the workflow log. Temporary app
and browser data are discarded.

Each archive contains `VERSION.json`, `LICENSE.txt`, `NOTICES.txt` and
`SHA256SUMS`. Check the archive digest against the inventory from the
same build. From a new extraction directory, run `sha256sum -c SHA256SUMS`
to check every other member. Filenames, permissions, timestamps and
archive order are fixed. Identical inputs and compression tools produce
the same ZIP. Compiler paths in Wasm and different build tools may change
the digest between machines.

The current build uses the workspace version, inspection protocol v1,
Relate and its npm binding at 1.6.0, and NVL 2.1.2 wherever graphs are
bundled. Stage only allowlisted files. Review the dependency notices,
manifest, adapter path, permissions and version checks in
`package-release.py` before changing a pin.

## Use without a checkout

- Extract `viewer.zip` into an empty directory and serve it with
  `python3 -m http.server 8000 --bind 127.0.0.1`. Open
  [the local viewer](http://127.0.0.1:8000/). Preserve the whole directory
  tree. Serve JavaScript as a module-compatible MIME type, CSS as
  `text/css` and Wasm as `application/wasm`. Use HTTPS or a loopback host.
- Extract `sdk.zip` and `loader.zip` into `sdk/` and `loader/` in a trusted
  development app. Install `@relate/relate-wasm@1.6.0` locally as the SDK
  peer. Follow `sdk/sdk.md` for worker setup. Import `createRegistry` from
  `./sdk/sdk.js` and `mount` from `./loader/embed.js`. The mount API needs
  an explicit grant and a same-origin viewer URL. For local verification,
  extract `embed.zip` to `embed/` and use `assets: "./embed/viewer/"`.
  The [embed guide](embed.md) covers disposal and frame policies.
- Extract `extension.zip` and load that directory with **Load unpacked**
  in developer mode. Use the [DevTools guide](extension.md) to connect a
  localhost app. The extension declares no API or host permissions.
  Only top-level apps on HTTP localhost or 127.0.0.1 can connect.
- Extract `playground.zip` into a separate directory. Serve its root on
  loopback and open `/playground/` for the [walkthrough](playground.md).
  Keep the sibling directories together. Use a clean development origin.

## Rights and attribution

[ADR-0008](../docs/adr/ADR/0008-nvl-in-a-web-view.md) records Neo4j's
permission to use NVL in Relatitor. The package license itself limits use
to Neo4j offerings. Keep the first-party viewer in the Relatitor context.
Obtain explicit permission before redistributing an integration or treating
the graph code as a reusable library. The SDK and loader archives contain
no NVL or brand assets. [ADR-0044](../docs/adr/ADR/0044-commit-the-brand-files-the-app-needs.md)
and the [brand terms](../assets/brand/README.md) exclude Relate marks and
icons from Apache-2.0. The local extension includes two unmodified icons
and `BRAND.txt`.

Viewer packages retain NVL licenses and both SIL Open Font License 1.1
files for Public Sans and Fira Code. Made with Natural Earth, public
domain. The generated notices include a conservative inventory of
runtime dependencies, including code the build may optimize away.
One transitive graph package, `node-pid-controller` 1.0.1, declares
BSD without the variant or text. Its maintainer later
[changed the license to MIT](https://github.com/Philmod/node-pid-controller/commit/7bd2ab86ad3f93747cbcb1e0c0c08008ba0e57f2).
The MIT notice is included for the shared code. Confirm the older
package's exact terms before wider distribution. No release, store
submission or external package publication is performed by this workflow.
