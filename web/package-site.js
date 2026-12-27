// A static artifact containing only the viewer and its own dependencies.
// Test pages, databases, tools and debug/type files stay out of the site.
import { copyFile, lstat, mkdir, rm } from "node:fs/promises";

const output = new URL("./dist", import.meta.url);
if (!(await lstat(output)).isDirectory()) throw new Error("Expected a local dist directory");
// Never carry local files from an earlier build into a published artifact.
// Omit the trailing slash so rm unlinks a site symlink without following it.
await rm(new URL("./dist/site", import.meta.url), { recursive: true, force: true });
const site = new URL("./dist/site/", import.meta.url);
await mkdir(new URL("dist/", site), { recursive: true });
for (const name of [
  "timeline.js", "sdk-trace.js",
  "schema.js", "live.js", "protocol.js",
  "storage.js",
  "response.js", "relate-reader.js",
  "index.html", "viewer.css", "viewer.js", "worker.js", "session.js", "pool.js",
  "catalog.js", "fleet.js",
  "contents.js", "contents.css",
  "dist/engine.js", "dist/engine_bg.wasm", "dist/viewer.js", "dist/viewer_bg.wasm",
  "across.js", "query-across.js",
  "linked.js", "compare-surface.js", "linked.css",
  "overlay.js",
  "diff.js",
]) {
  await copyFile(new URL(name, import.meta.url), new URL(name, site));
}
await copyFile(
  new URL("../crates/relatitor/web/dist/nvl-bundle.js", import.meta.url),
  new URL("dist/nvl-bundle.js", site),
);
for (const [source, name] of [
  ["LICENSE", "LICENSE.txt"],
  ["assets/fonts/FiraCode-OFL.txt", "FiraCode-OFL.txt"],
  ["assets/fonts/PublicSans-OFL.txt", "PublicSans-OFL.txt"],
  ["crates/relatitor/web/node_modules/@neo4j-nvl/base/LICENSE.txt", "NVL-base-LICENSE.txt"],
  ["crates/relatitor/web/node_modules/@neo4j-nvl/interaction-handlers/LICENSE.txt", "NVL-interaction-handlers-LICENSE.txt"],
]) {
  await copyFile(new URL("../" + source, import.meta.url), new URL(name, site));
}

// Keep the published binding local and off the snapshot path.
const binding = new URL("dist/relate/", site);
const snippet = "snippets/relate-wasm-790feba5c64d2149/js/";
await mkdir(new URL(snippet, binding), { recursive: true });
for (const name of ["relate.js", "relate_bg.wasm", "trap.js"]) {
  await copyFile(new URL("./node_modules/@relate/relate-wasm/" + name, import.meta.url), new URL(name, binding));
}
// Upstream prepareOpfs always passes create:true. Ship our non-creating imports.
await copyFile(new URL("./readonly-opfs.js", import.meta.url), new URL(snippet + "opfs.js", binding));
