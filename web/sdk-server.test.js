import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { chromium } from "playwright-core";

export async function sdkPage(t) {
  const assets = new Set(["/sdk-changes.js","/sdk.js","/protocol.js","/sdk-host.test.js","/sdk-worker.test.js",
    "/dist/engine.js","/dist/engine_bg.wasm","/writer/relate.js","/writer/relate_bg.wasm",
    "/sdk-trace.js","/writer/trap.js","/writer/snippets/relate-wasm-790feba5c64d2149/js/opfs.js"]);
  const server = createServer(async ({url},res) => {
    if (url === "/") return res.writeHead(200,{"Content-Type":"text/html"}).end("<!doctype html>");
    if (!assets.has(url)) return res.writeHead(404).end();
    const filename = url.replace(/^\/writer\//,"/node_modules/@relate/relate-wasm/");
    const mime = filename.endsWith(".wasm") ? "application/wasm" : "text/javascript";
    res.writeHead(200,{"Content-Type":mime}).end(await readFile(new URL("." + filename,import.meta.url)));
  });
  server.listen(0,"127.0.0.1");
  await once(server,"listening");
  t.after(() => server.close());
  const browser = await chromium.launch(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {channel:"chrome"});
  t.after(() => browser.close());
  const page = await browser.newPage();
  await page.goto("http://127.0.0.1:" + server.address().port);
  return page;
}
