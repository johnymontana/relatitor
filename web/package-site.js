// A static artifact containing only the viewer and its own dependencies.
// Test pages, databases, tools and debug/type files stay out of the site.
import { copyFile, mkdir } from "node:fs/promises";

const site = new URL("./dist/site/", import.meta.url);
await mkdir(new URL("dist/", site), { recursive: true });
for (const name of [
  "index.html", "viewer.css", "viewer.js", "worker.js", "session.js",
  "dist/engine.js", "dist/engine_bg.wasm", "dist/viewer.js", "dist/viewer_bg.wasm",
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
