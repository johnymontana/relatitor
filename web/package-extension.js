// The unpacked extension has no host permissions or web-accessible files.
import { copyFile, mkdir, rm } from "node:fs/promises";

const target = new URL("./dist/extension/",import.meta.url);
await rm(new URL("./dist/extension",import.meta.url),{recursive:true,force:true});
await mkdir(new URL("extension/",target),{recursive:true});
for (const name of ["devtools.js","protocol.js","extension/devtools.html","extension/devtools.js",
  "extension/panel.html","extension/panel.css","extension/panel.js","extension/route.js",
  "extension/worker.js","extension/bridge.js"]) {
  await copyFile(new URL(name,import.meta.url),new URL(name,target));
}
await copyFile(new URL("./extension/manifest.json",import.meta.url),new URL("manifest.json",target));
await copyFile(new URL("../LICENSE",import.meta.url),new URL("LICENSE.txt",target));
