import assert from "node:assert/strict";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { test } from "node:test";
import { chromium } from "playwright-core";

const content = new Map([
  ["/", ["worker-test.html", "text/html; charset=utf-8"]],
  ["/worker.js", ["worker.js", "text/javascript"]],
  ["/session.js", ["session.js", "text/javascript"]],
  ["/dist/engine.js", ["dist/engine.js", "text/javascript"]],
  ["/dist/engine_bg.wasm", ["dist/engine_bg.wasm", "application/wasm"]],
]);

// Only the five viewer resources are served. The fixture enters as a File.
async function start(t) {
  const server = createServer(async (request, response) => {
    const asset = content.get(request.url);
    if (!asset) return response.writeHead(404).end();
    const [path, mime] = asset;
    const bytes = await readFile(new URL(path, import.meta.url));
    response.writeHead(200, { "Content-Type": mime }).end(bytes);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  const browser = await chromium.launch({
    ...(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : { channel: "chrome" }),
    headless: true,
  });
  t.after(() => browser.close());
  return { browser, url: "http://127.0.0.1:" + server.address().port };
}

async function drop(page, data) {
  await page.evaluate(bytes => {
    const transfer = new DataTransfer();
    transfer.items.add(new File([bytes], "browser.rl"));
    const event = new DragEvent("drop", { dataTransfer: transfer, cancelable: true });
    document.getElementById("drop").dispatchEvent(event);
  }, data);
}

test("Relate 1.6.0 in a dedicated worker", async t => {
  const { browser, url } = await start(t);
  const file = new Uint8Array(await readFile(new URL("../fixtures/out/browser.rl", import.meta.url)));
  for (const colorScheme of ["light", "dark"]) {
    await t.test(colorScheme + " drop, read, keep, reopen and refuse writes", async () => {
      const page = await browser.newPage({ colorScheme });
      page.setDefaultTimeout(12000);
      page.on("pageerror", error => t.diagnostic(error.message));
      await page.goto(url);
      const status = async expected => {
        await page.waitForFunction(() => document.getElementById("status").textContent !== "Working…");
        assert.match(await page.textContent("#status"), expected);
      };
      const read = async (statement, action = "run") => {
        await page.fill("#statement", statement);
        await page.click("#" + action);
        await status(action === "run" ? /completed/ : /planned/);
        return JSON.parse(await page.textContent("#result"));
      };
      const count = "MATCH (p:Person) RETURN count(p) AS total";
      await drop(page, file);
      await status(/browser.rl · Read-only · Relate 1.6.0/);
      assert.deepEqual((await read(count)).rows, [[{ type: "INTEGER", value: 30 }]]);
      assert.ok((await read(count, "explain")).plan.root);
      await page.fill("#statement", "CREATE (:Person)");
      await page.click("#run");
      await status(/read access mode|read-only/);
      assert.equal((await read(count)).rows[0][0].value, 30);
      assert.deepEqual(await page.evaluate(async () => {
        const root = await navigator.storage.getDirectory();
        return Array.fromAsync(root.keys());
      }), []);
      await page.click("#keep");
      await status(/Saved browser.rl/);
      const kept = await page.evaluate(async () => {
        const root = await navigator.storage.getDirectory();
        const dir = await root.getDirectoryHandle("relatitor");
        const handle = await dir.getFileHandle("browser.rl");
        return new Uint8Array(await (await handle.getFile()).arrayBuffer());
      });
      assert.deepEqual(kept, file);
      await page.reload();
      await page.click("#reopen");
      await status(/browser.rl · Read-only/);
      assert.equal((await read(count)).rows[0][0].value, 30);
      await drop(page, file);
      await page.click("#keep");
      await status(/already exists/);
      await page.setInputFiles("#file", "../fixtures/out/basic.rl");
      await status(/JSON snapshot/);
      await drop(page, 0);
      await status(/incomplete or damaged/);
      await page.evaluate(() => {
        const transfer = new DataTransfer();
        const bytes = new Uint8Array((32 << 20) + 1);
        transfer.items.add(new File([bytes], "large.rl"));
        document.getElementById("drop").dispatchEvent(new DragEvent("drop", { dataTransfer: transfer }));
      });
      await status(/too large.*32 MiB/);
      assert.equal((await read(count)).rows[0][0].value, 30);
      await page.close();
    });
  }

  await t.test("typed parameters, graph results, queued reads and 64-bit values", async () => {
    const page = await browser.newPage();
    await page.goto(url);
    const result = await page.evaluate(async bytes => {
      const { Session } = await import("./session.js");
      const db = new Session();
      const opened = db.open(new File([bytes], "fixture.rl"));
      const values = db.run("RETURN $i AS i, $s AS s", {
        i: { type: "INTEGER", value: 9007199254740993n },
        s: { type: "STRING", value: "it's a parameter" },
      });
      const graph = db.run("MATCH (p:Person)-[r:WORKS_AT]->(c:Company) RETURN p,r,c LIMIT 1");
      const rows = db.run("UNWIND range(1,1001) AS i RETURN i");
      await opened;
      const data = {
        row: (await values).rows[0],
        graph: (await graph).rows[0].map(cell => cell.type),
        displayed: (await rows).keptRows,
        total: (await rows).totalRows,
      };
      db.close();
      return data;
    }, file);
    assert.equal(result.row[0].value, 9007199254740993n);
    assert.equal(result.row[1].value, "it's a parameter");
    assert.deepEqual(result.graph, ["NODE", "RELATIONSHIP", "NODE"]);
    assert.equal(result.displayed, 1000);
    assert.equal(result.total, 1001);
    await page.close();
  });
});
