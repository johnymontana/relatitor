import assert from "node:assert/strict";
import { once } from "node:events";
import { readFile, readdir } from "node:fs/promises";
import { createServer } from "node:http";
import { test } from "node:test";
import { acrossTests } from "./across.test.js";
import { chromium } from "playwright-core";
import { installWorkerHarness, startSessions } from "./worker-harness.js";

const content = new Map([
  ["/", ["worker-test.html", "text/html; charset=utf-8"]],
  ["/pool.js", ["pool.js", "text/javascript"]],
  ["/storage.js", ["storage.js", "text/javascript"]],
  ["/response.js", ["response.js", "text/javascript"]],
  ["/worker.js", ["worker.js", "text/javascript"]],
  ["/session.js", ["session.js", "text/javascript"]],
  ["/dist/engine.js", ["dist/engine.js", "text/javascript"]],
  ["/dist/engine_bg.wasm", ["dist/engine_bg.wasm", "application/wasm"]],
  ["/across.js", ["across.js", "text/javascript"]],
]);

// Test the exact staged viewer artifact. Only its public files can be
// requested. A database always reaches the page through the File API.
const site = new Map([
  ...content,
  ["/query-across.js", ["query-across.js", "text/javascript"]],
  ["/live.js", ["live.js", "text/javascript"]],
  ["/sdk-trace.js", ["sdk-trace.js", "text/javascript"]],
  ["/timeline.js", ["timeline.js", "text/javascript"]],
  ["/protocol.js", ["protocol.js", "text/javascript"]],
  ["/schema.js", ["schema.js", "text/javascript"]],
  ["/fleet.js", ["fleet.js", "text/javascript"]],
  ...["relate-reader.js", "dist/relate/relate.js", "dist/relate/trap.js",
    "dist/relate/snippets/relate-wasm-790feba5c64d2149/js/opfs.js"].map(path => ["/" + path, [path, "text/javascript"]]),
  ["/dist/relate/relate_bg.wasm", ["dist/relate/relate_bg.wasm", "application/wasm"]],
  ["/", ["index.html", "text/html; charset=utf-8"]],
  ["/viewer.js", ["viewer.js", "text/javascript"]],
  ["/viewer.css", ["viewer.css", "text/css"]],
  ["/contents.css", ["contents.css", "text/css"]],
  ["/contents.js", ["contents.js", "text/javascript"]],
  ["/catalog.js", ["catalog.js", "text/javascript"]],
  ["/dist/viewer.js", ["dist/viewer.js", "text/javascript"]],
  ["/dist/viewer_bg.wasm", ["dist/viewer_bg.wasm", "application/wasm"]],
  ["/linked.js", ["linked.js", "text/javascript"]],
  ["/overlay.js", ["overlay.js", "text/javascript"]],
  ["/diff.js", ["diff.js", "text/javascript"]],
  ["/compare-surface.js", ["compare-surface.js", "text/javascript"]],
  ["/linked.css", ["linked.css", "text/css"]],
  ["/dist/nvl-bundle.js", ["dist/nvl-bundle.js", "text/javascript"]],
]);

import { contentsTests } from "./contents.test.js";
contentsTests(start, viewerPage);

async function start(t, viewer = false) {
  const base = viewer ? new URL("./dist/site/", import.meta.url) : import.meta.url;
  const server = createServer(async (request, response) => {
    // Only this test server exposes the unmodified writer under /writer/.
    const writer = request.url.replace(/^[/]writer[/]/, "/dist/relate/");
    if (request.url.startsWith("/writer/") && site.has(writer)) {
      const [path, mime] = site.get(writer);
      const bytes = await readFile("node_modules/@relate/relate-wasm/" + path.slice("dist/relate/".length));
      return response.writeHead(200, { "Content-Type": mime }).end(bytes);
    }
    const asset = (viewer ? site : content).get(request.url);
    if (!asset) return response.writeHead(404).end();
    const [path, mime] = asset;
    const bytes = await readFile(new URL(path, base));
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

acrossTests(start);
import { overlayTests } from "./overlay.test.js";
overlayTests(start,viewerPage);
import { differenceTests } from "./diff.test.js";
differenceTests(start,viewerPage);

async function drop(page, data) {
  await page.evaluate(bytes => {
    const transfer = new DataTransfer();
    transfer.items.add(new File([bytes], "browser.rl"));
    const event = new DragEvent("drop", { dataTransfer: transfer, cancelable: true });
    document.getElementById("drop").dispatchEvent(event);
  }, data);
}

test("Graph matching preserves typed keys and source versions through Wasm", async t => {
  const { browser, url } = await start(t, true);
  await t.test("exact integers and partial observations", async context => {
    const page = await viewerPage(browser, url, "light", context);
    const { shared, unknown, error } = await page.evaluate(async () => {
      const { compare_graphs } = await import("./dist/viewer.js");
      const { stringifyWire } = await import("./across.js");
      const side = (id, version) => ({
        source: { id: 3, generation: 2 }, label: "A", version, complete: true,
        rules: [{ label: "Book", property: "isbn", mode: "exact" }],
        rows: [[{ type: "NODE", value: {
          id, labels: ["Book"], properties: { isbn: { type: "INTEGER", value: 9007199254740993n } },
        } }]],
      });
      const input = { baseline: side(9007199254740993n, "before"), candidate: side(7, "after") };
      const run = () => JSON.parse(compare_graphs(stringifyWire(input)));
      const shared = run();
      input.candidate.rows[0][0].value.properties.isbn.value -= 1n;
      input.candidate.complete = false;
      const unknown = run();
      input.candidate.rules[0].mode = "normalized";
      try { run(); } catch (error) { return { shared, unknown, error: String(error) }; }
      throw new Error("Mismatched modes accepted");
    });
    assert.deepEqual([shared.baseline.version, shared.candidate.version], ["before", "after"]);
    assert.deepEqual(shared.nodes.map(group => group.status), ["unchanged"]);
    assert.deepEqual(shared.nodes[0].baseline[0].element, {
      source: { id: 3, generation: 2 }, kind: "node", id: "9007199254740993",
    });
    assert.equal(shared.nodes[0].candidate[0].element.id, "7");
    assert.deepEqual(unknown.nodes.map(group => group.status), ["unknown", "unknown"]);
    assert.match(error, /same key mode/);
  });
});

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

test("browser catalogues have independent read-only workers", { timeout: 60000 }, async t => {
  const { browser, url } = await start(t);
  const page = await browser.newPage();
  t.after(() => page.close());
  const expected = JSON.parse(await readFile("../fixtures/src/browser-catalogues.json", "utf8"));
  const sources = ["A", "B", "C"];
  const files = await Promise.all(sources.map(async source =>
    new Uint8Array(await readFile("../fixtures/out/" + expected[source].file))));
  await startSessions(page, url, 3);
  const result = await page.evaluate(async files => {
    const [a, b, c] = sessions;
    const sameName = bytes => new File([bytes], "catalogue.rl");
    const names = await Promise.all([a.open(sameName(files[0])), b.open(sameName(files[1]))]);
    const graph = "MATCH (b:Book)-[r:SET_IN]->(p:Place) RETURN b,r,p ORDER BY p.name LIMIT 25";
    const [first, second, invalid] = await Promise.all([
      a.run(graph), b.run(graph), c.open(sameName("broken")).catch(error => error.message),
    ]);
    const oversized = await c.open(sameName(new Uint8Array((32 << 20) + 1)))
      .catch(error => error.message);
    await c.open(sameName(files[2]));
    const third = await c.run(graph);
    const reverse = await c.run("MATCH (b:Book)<-[:SET_IN]-(p:Place) RETURN p LIMIT 25");
    const books = await c.run("MATCH (b:Book) RETURN b ORDER BY id(b) LIMIT 25");
    const probes = await Promise.all(sessions.map(async db => {
      const exact = await db.run(
        "MATCH (b:Book)-[:SET_IN]->(p:Place) WHERE p.name = $name RETURN p LIMIT 25",
        { name: { type: "STRING", value: "Mars" } });
      const count = async () => (await db.run("MATCH (n) RETURN count(n) AS total")).rows[0][0].value;
      const before = await count();
      const write = await db.run("CREATE (:Place)").catch(error => error.message);
      return { exact: exact.rows.length, before, write, after: await count() };
    }));
    return { names: names.map(n => n.name), invalid, oversized, probes,
      graphs: [first.rows, second.rows, third.rows], reverse: reverse.rows, books: books.rows };
  }, files);
  assert.deepEqual(result.names, ["catalogue.rl", "catalogue.rl"]);
  assert.match(result.invalid, /incomplete or damaged/);
  assert.match(result.oversized, /too large.*32 MiB/);
  const place = p => ({ id: p.value.id, name: p.value.properties.name.value });
  for (const [i, source] of sources.entries()) {
    const { exact, before, write, after } = result.probes[i];
    assert.equal(exact, 1);
    assert.match(write, /read access mode|read-only/);
    assert.equal(before, expected[source].nodes);
    assert.equal(after, before);
    const rows = result.graphs[i];
    assert.deepEqual(rows.map(([, , p]) => place(p)), expected[source].places);
    for (const [book, edge, p] of rows) {
      const { title, isbn, pages } = book.value.properties;
      assert.equal(title.value, "Red Mars");
      assert.equal(isbn.value, "9780553560732");
      assert.deepEqual(pages, { type: "INTEGER", value: expected[source].pages });
      assert.equal(edge.value.start, book.value.id);
      assert.equal(edge.value.end, p.value.id);
    }
  }
  const nodeTwo = rows => rows.map(([, , p]) => place(p)).find(p => p.id === 2)?.name;
  assert.equal(nodeTwo(result.graphs[0]), "Earth");
  assert.equal(nodeTwo(result.graphs[1]), "Mars (Planet)");
  assert.deepEqual(result.reverse.map(([p]) => place(p)), expected.C.reversed);
  assert.deepEqual(result.books.map(([book]) => {
    const { title, isbn, embedding } = book.value.properties;
    assert.equal(embedding.type, "VECTOR");
    return { title: title.value, isbn: isbn?.value ?? null, embedding: embedding.value.coordinates };
  }), expected.C.books);
  const typed = result.books[0][0].value.properties;
  assert.deepEqual(typed.catalogued, { type: "DATE", value: { year: 2024, month: 3, day: 1 } });
  assert.deepEqual(typed.available, { type: "BOOLEAN", value: true });

  await exerciseWorkerLifecycle(page);
});

async function exerciseWorkerLifecycle(page) {
  // Deliver two real replies in reverse order and disconnect B during a read.
  await page.evaluate(() => {
    workerHarness.hold(0);
    workerHarness.hold(1);
    window.delivery = [];
    window.replies = Promise.all(["RETURN 1", "RETURN 2"].map(async statement => {
      const result = await sessions[0].run(statement);
      delivery.push(statement);
      return result.rows[0][0].value;
    }));
    window.interrupted = sessions[1].run("RETURN 3").catch(error => error.message);
  });
  await page.waitForFunction(() => workerHarness.pending(0) === 2 && workerHarness.pending(1) === 1);
  const lifecycle = await page.evaluate(async () => {
    workerHarness.release(0, 1);
    workerHarness.resume(0);
    workerHarness.disconnect(1);
    const answers = await replies;
    const error = await interrupted;
    workerHarness.resume(1);
    const stillOpen = (await sessions[0].run("RETURN 4")).rows[0][0].value;
    sessions.forEach(db => db.close());
    const { created, active, terminated, peak } = workerHarness;
    return { answers, delivery, error, stillOpen, created, active, terminated, peak };
  });
  assert.match(lifecycle.error, /could not start|closed/);
  assert.deepEqual(lifecycle.answers, [1, 2]);
  assert.deepEqual(lifecycle.delivery, ["RETURN 2", "RETURN 1"]);
  assert.equal(lifecycle.stillOpen, 4);
  assert.equal(lifecycle.created, 3);
  assert.equal(lifecycle.peak, 3);
  assert.equal(lifecycle.terminated, 3);
  assert.equal(lifecycle.active, 0);
}

test("catalog totals, schema, source identity and bounded one-hop navigation", async t => {
  const { browser, url } = await start(t, true);
  await t.test("worker reads in the packaged viewer", async context => {
    await checkCatalog(browser, url, context);
  });
});

async function checkCatalog(browser, url, t) {
  const page = await viewerPage(browser, url, "light", t);
  const files = await Promise.all(["browser-a", "browser-b", "browser", "browser-lens"]
    .map(async name => new Uint8Array(await readFile("../fixtures/out/" + name + ".rl"))));
  const results = await page.evaluate(async files => {
    const { SnapshotPool } = await import("./pool.js");
    const { Catalog } = await import("./catalog.js");
    const pool = new SnapshotPool();
    const summaries = [];
    for (const bytes of files) {
      const db = pool.open(new File([bytes], "catalogue.rl"));
      await db.ready;
      const reader = new Catalog(db);
      summaries.push(await reader.refresh());
      reader.close();
      db.close();
    }

    const db = pool.open(new File([files[3]], "large.rl"));
    await db.ready;
    const source = db.source;
    const reader = new Catalog(db);
    const sample = await reader.sample();
    const sampleRows = JSON.parse(sample.rows).rows;
    const sampled = new Set(sampleRows.flatMap(([n, , m]) => [n.value.id, m.value?.id]));
    const hub = { source, kind: "node", id: "2036" };
    const hop = await reader.neighbors(hub);
    const edges = JSON.parse(hop.rows).rows;
    const outside = edges.find(([, , m]) => !sampled.has(m.value.id));
    const inspect = async (kind, id) => {
      const answer = await reader.inspect({ source, kind, id: String(id) });
      return JSON.parse(answer.rows).rows[0][0].value.id;
    };
    const inspected = await inspect("node", outside[2].value.id);
    const rel = await inspect("relationship", outside[1].value.id);
    const wrong = await reader.inspect({ ...hub, source: summaries[0].source })
      .catch(error => error.message);
    const mutable = { source, runWire: db.runWire };
    const partial = new Catalog(mutable);
    const previous = await partial.refresh();
    mutable.runWire = statement => {
      if (statement === "SHOW INDEXES") throw new Error("Unavailable");
      return db.runWire(statement);
    };
    const next = await partial.refresh();
    const retained = next.indexes.coverage === "stale" && next.indexes.error === "Unavailable" &&
      next.indexes.observedAt === previous.indexes.observedAt && next.nodes.coverage === "exact";
    partial.close();
    mutable.runWire = db.runWire;
    const replaced = new Catalog(mutable);
    const pending = replaced.refresh().catch(error => error.message);
    mutable.source = { ...source, generation: source.generation + 1 };
    const dropped = await pending;
    replaced.close();
    reader.close();
    pool.close();
    return { summaries, retained, sampleSize: sampleRows.length, coverage: sample.coverage,
      center: edges[0][0].value.id, size: edges.length, wrong, dropped,
      found: inspected === outside[2].value.id && rel === outside[1].value.id };
  }, files);
  const [a, b, basic, large] = results.summaries;
  for (const [source, count] of [[a, 2], [b, 3]]) {
    assert.equal(source.nodes.value, count + 1, source.nodes.error);
    assert.equal(source.relationships.value, count, source.relationships.error);
    assert.deepEqual(source.types.value, [{ name: "SET_IN", count }], source.types.error);
    assert.deepEqual(source.labels.value, [{ name: "Book", count: 1 }, { name: "Place", count }],
      source.labels.error);
    assert.equal(source.labels.coverage, "exact");
    assert.ok(source.labels.observedAt > 0);
    assert.ok(source.nodeProperties.value?.some(p => p.key === "isbn" && p.owner === "Book" &&
      p.types.some(type => type.includes("STRING"))), source.nodeProperties.error);
  }
  assert.equal(basic.indexes.value?.length, 2, basic.indexes.error);
  assert.equal(basic.constraints.value?.length, 1, basic.constraints.error);
  assert.ok(basic.relationshipProperties.value?.some(p => p.key === "since"), basic.relationshipProperties.error);
  assert.equal(large.nodes.value, 2037);
  assert.equal(large.relationships.value, 4163);
  assert.equal(results.retained, true);
  assert.equal(results.sampleSize, 200);
  assert.equal(results.coverage, "sampled");
  assert.equal(results.center, 2036);
  assert.equal(results.size, 50);
  assert.equal(results.found, true);
  assert.match(results.wrong, /another source/);
  assert.match(results.dropped, /no longer open/);
}

test("the staged viewer excludes fixtures and worker test helpers", async () => {
  const files = await readdir("dist/site", { recursive: true });
  const privateFiles = /\.(rl|cypher)$|fixtures|browser-catalogues|worker-harness/;
  assert.deepEqual(files.filter(path => privateFiles.test(path)), []);
});

async function viewerPage(browser, url, colorScheme, t) {
  const page = await browser.newPage({ colorScheme, viewport: { width: 1130, height: 640 } });
  const errors = [];
  page.setDefaultTimeout(16000);
  page.on("pageerror", error => errors.push(error.message));
  page.on("request", request => {
    if (new URL(request.url()).origin !== url) errors.push("Unexpected request " + request.url());
  });
  await installWorkerHarness(page);
  await page.goto(url);
  await page.waitForFunction(() => !document.querySelector("#files").hidden);
  await page.evaluate(() => {
    // Observe normal messages without replacing any part of the graph.
    const post = window.viewer.receive;
    window.renders = [];
    window.viewports = [];
    const send = window.viewer.send;
    window.viewer.send = (source, json) => {
      const command = JSON.parse(json);
      if (command.cmd === "setGraph") window.lastGraph = command.reqId;
      send(source, json);
    };
    window.popups = [];
    window.viewer.receive = (entry, text) => {
      const message = JSON.parse(text);
      if (message.t === "rendered" || message.t === "error") window.renders.push(message);
      if (message.t === "viewport") window.viewports.push({ label: entry.label, ...message });
      if (message.t === "popupResult") window.popups.push(message);
      post(entry, text);
    };
  });
  t.after(async () => {
    const failure = await page.evaluate(() => window.renders?.filter(item => item.t === "error") ?? []);
    await page.close();
    assert.deepEqual([...errors, ...failure], []);
  });
  return page;
}

import { linkedTests } from "./linked.test.js";
linkedTests(start, viewerPage);

async function status(page, expected) {
  try {
    await page.waitForFunction(text => document.querySelector("#status").textContent.includes(text), expected);
  } catch (error) {
    assert.fail("Expected " + expected + ", saw " + await page.textContent("#status") + ". " + error.message);
  }
}

test("GPUI viewer with the desktop NVL page in a DOM slot", async t => {
  const { browser, url } = await start(t, true);
  const file = new Uint8Array(await readFile(new URL("../fixtures/out/browser.rl", import.meta.url)));
  for (const theme of ["dark", "light"]) {
    await t.test(theme + " drop, graph, query, inspector, refusal and reopen", async t => {
      const page = await viewerPage(browser, url, theme, t);
      await drop(page, file);
      await status(page, "50 nodes in view");
      await page.waitForFunction(() => window.renders.some(
        event => event.nodeCount === 50 && event.relationshipCount === 120 && event.nonBlank
      ));
      const graph = page.locator("#viz");
      const initial = await graph.boundingBox();
      assert.ok(initial.y > 100 && initial.width < 1130 && initial.height > 200);
      await page.setViewportSize({ width: 1230, height: 680 });
      await page.waitForFunction(width => document.querySelector("#viz").clientWidth > width, initial.width);
      assert.equal(await page.evaluate(async () => {
        const root = await navigator.storage.getDirectory();
        return (await Array.fromAsync(root.keys())).length;
      }), 0);
      await page.mouse.click(130, 120); // Query in GPUI
      await page.fill("#statement", "MATCH (p:Person) RETURN p LIMIT 1");
      await page.click("#run");
      await status(page, "1 of 1 rows");
      await page.waitForFunction(() => window.renders.some(event => event.nodeCount === 1 && event.nonBlank));
      const rect = await graph.boundingBox();
      await page.mouse.click(rect.x + rect.width / 2, rect.y + rect.height / 2);
      await status(page, "1 selected");
      await graphMenus(page, rect);
      await isolatedField(page);
      // The relationship is inspectable in Table even though one end
      // is missing from the graph. An empty canvas click clears it.
      await page.fill("#statement", "MATCH (a)-[r]->(b) RETURN r, a LIMIT 2");
      await page.click("#run");
      await status(page, "2 of 2 rows");
      await page.mouse.click(360, 120);
      await status(page, "Table ·");
      await page.mouse.click(95, 290);
      await status(page, "1 selected");
      await page.mouse.click(296, 120);
      await status(page, "Graph ·");
      await page.mouse.click(rect.x + 15, rect.y + 15);
      await status(page, "0 selected");
      await page.fill("#statement", "CREATE (:Person)");
      await page.click("#run");
      await page.waitForFunction(() => /read access mode|read-only/.test(document.querySelector("#status").textContent));
      await page.fill("#statement", "MATCH (p:Person) RETURN p.name LIMIT 100");
      await page.click("#run");
      await status(page, "Table · 30 of 30 rows");
      assert.equal(await graph.isVisible(), false);
      await page.click("#keep");
      await status(page, "Saved browser.rl");
      await page.reload();
      await page.click("#reopen");
      await status(page, "50 nodes in view");
    });

    await t.test(theme + " result lenses", async t => {
      const page = await viewerPage(browser, url, theme, t);
      for (const [file, count, choices] of [
        ["typed", 28, [["Map", 420], ["Time", 480]]],
        ["document", 17, [["Reader", 422]]],
        ["vectors", 20, [["Vectors", 422]]],
      ]) {
        await page.setInputFiles("#file", "../fixtures/out/browser-" + file + ".rl");
        await status(page, count + " nodes in view");
        // Explore removes the Overview counts strip and adds lens buttons.
        // GPUI commits both changes on the next paint. A click in the
        // previous frame hits the empty part of the Overview toolbar.
        const overviewTop = (await page.locator("#viz").boundingBox()).y;
        await page.mouse.click(203, 120); // Explore
        await page.waitForFunction(y => document.querySelector("#viz").getBoundingClientRect().top < y, overviewTop);
        await page.mouse.click(360, 120); // Table
        await status(page, "Table ·");
        for (const [lens, x] of choices) {
          await page.mouse.click(x, 120);
          await status(page, lens + " ·");
          assert.equal(await page.isVisible("#viz"), false);
        }
        await page.mouse.click(296, 120); // Graph
        await status(page, "Graph ·");
      }
    });
  }
});

async function graphMenus(page, rect) {
  const frame = page.frameLocator("#viz iframe:not([hidden])");
  const panel = frame.locator("#graph-popup");
  const x = rect.x + rect.width / 2;
  const y = rect.y + rect.height / 2;
  const background = () => page.mouse.click(rect.x + 26, rect.y + 25, { button: "right" });
  await page.mouse.click(rect.x + 22, rect.y + 22);
  await status(page, "0 selected");
  await page.mouse.click(x, y, { button: "right" });
  await panel.waitFor();
  assert.equal(await frame.getByRole("menuitem").textContent(), "Show in Inspector");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await status(page, "1 selected");
  await background();
  await panel.waitFor();
  assert.equal(await frame.getByRole("menuitem").textContent(), "Fit graph");
  // The outside press only closes the menu and does not clear the selection.
  await page.mouse.click(rect.x + 32, rect.y + rect.height - 36);
  await panel.waitFor({ state: "hidden" });
  await status(page, "1 selected");
  await background();
  await panel.waitFor();
  await page.keyboard.press("Escape");
  await panel.waitFor({ state: "hidden" });
  await background();
  await panel.waitFor();
  await page.mouse.move(x, y);
  await page.mouse.wheel(0, 60);
  await panel.waitFor({ state: "hidden" });
  assert.deepEqual(await page.evaluate(() => window.popups.map(p => p.action)),
    ["graph.inspect", null, null, null]);
}

// Exercise the shared bridge's editor only in the isolated test page. The
// viewer itself never offers an edit. A synthetic clipboard is local to
// this document. No clipboard permission, platform read or write is used.
async function isolatedField(page) {
  const frame = page.frameLocator("#viz iframe:not([hidden])");
  await frame.locator("body").evaluate(() => {
    window.nvlBridge.receive({
      cmd: "setPopup", reqId: null,
      popup: {
        id: 80001, at: { x: 30, y: 20 }, kind: "editor", title: "Field probe",
        items: [{ action: "apply", label: "Apply", enabled: true }],
        fields: [{ label: "Text", value: "Sample" }],
      },
    });
  });
  const input = frame.getByRole("dialog").locator("input");
  await input.waitFor();
  const value = await input.evaluate(field => {
    const memory = new DataTransfer();
    field.select();
    memory.setData("text/plain", field.value.slice(field.selectionStart, field.selectionEnd));
    const simulate = type => field.dispatchEvent(new ClipboardEvent(type,
      { clipboardData: memory, bubbles: true, cancelable: true }));
    simulate("copy");
    field.setSelectionRange(field.value.length, field.value.length);
    if (simulate("paste")) {
      // Untrusted clipboard events do not edit a native field themselves.
      document.execCommand("insertText", false, memory.getData("text/plain"));
    }
    return field.value;
  });
  assert.equal(value, "SampleSample");
  await page.keyboard.press("ControlOrMeta+z");
  assert.equal(await input.inputValue(), "Sample");
  await input.evaluate(field => {
    field.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
    field.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true }));
    field.dispatchEvent(new CompositionEvent("compositionend", { data: "界", bubbles: true }));
  });
  await page.keyboard.insertText("界");
  await page.keyboard.press("Enter");
  await input.waitFor({ state: "hidden" });
  assert.deepEqual(await page.evaluate(() => window.popups.at(-1).values), ["Sample界"]);
}

// Exercise trusted pointer events on the desktop bundle without enabling
// any editing UI or engine writes in the browser viewer.
test("NVL canvas gestures report proposals in page and layout coordinates", async t => {
  const { browser } = await start(t, true);
  for (const deviceScaleFactor of [1, 2]) {
    await t.test("scale factor " + deviceScaleFactor, async t => {
      const page = await browser.newPage({ deviceScaleFactor });
      t.after(() => page.close());
      page.setDefaultTimeout(4000);
      await page.setContent('<div id="viz" style="position:absolute;left:42px;top:60px;width:800px;height:500px"></div>');
      await page.evaluate(hostFieldEdits => {
        window.__RELATITOR = { hostFieldEdits };
        window.messages = [];
        // Observe actual canvas labels without adding a testing API to the bundle.
        window.captions = new Set();
        const draw = CanvasRenderingContext2D.prototype.fillText;
        CanvasRenderingContext2D.prototype.fillText = function (text, ...args) {
          captions.add(text);
          return draw.call(this, text, ...args);
        };
        window.ipc = { postMessage: message => messages.push(JSON.parse(message)) };
      }, deviceScaleFactor === 1);
      await page.addScriptTag({ path: "dist/site/dist/nvl-bundle.js" });
      let serial = 0;
      const send = async message => {
        const reply = await page.evaluate(command => {
          nvlBridge.receive(command);
          return messages.find(m => m.t === "ack" && m.reqId === command.reqId);
        }, { ...message, reqId: ++serial });
        assert.equal(reply?.ok, true, JSON.stringify(reply));
        return reply.detail;
      };
      const latest = async type => page.evaluate(kind => messages.filter(m => m.t === kind).at(-1), type);
      const node = (id, pinned = null) => ({
        id, labels: ["A"], caption: id, size: 25, slot: 0, pinned, amount: null,
      });
      const cx = 442;
      const cy = 310;
      const zoom = deviceScaleFactor === 1 ? 1 : 0.8;
      const layout = deviceScaleFactor === 1 ? "forceDirected" : "hierarchical";
      const dx = 120 * zoom / deviceScaleFactor;
      const x = cx - dx;
      const positions = [{ id: "1", x: -100, y: 10 }, { id: "2", x: 140, y: 10 }];
      await page.addStyleTag({ content: "body { background: var(--canvas) }" });
      // Convert CSS system colours to concrete values as on the desktop.
      const theme = await page.evaluate(() => {
        const colour = name => {
          document.body.style.color = name;
          return getComputedStyle(document.body).color;
        };
        return { appearance: "light", canvas: colour("Canvas"), text: colour("CanvasText"),
          muted: colour("GrayText"), select: colour("Highlight"), selectHalo: colour("HighlightText"),
          labelFills: [colour("LinkText")], amountFills: [] };
      });
      await send({ cmd: "setTheme", theme });
      await send({
        cmd: "setGraph", layout, nodes: [node("1"), node("2")],
        relationships: [], selection: { nodes: [], relationships: [] }, positions,
      });
      await send({ cmd: "setViewport", zoom, panX: 20, panY: 10 });
      await page.waitForFunction(() => messages.some(m => m.t === "viewport" && m.panX === 20));
      await page.mouse.dblclick(x, cy);
      const clicked = await latest("nodeDoubleClick");
      assert.equal(clicked?.id, "1");
      assert.deepEqual(clicked.at, { x: x - 42, y: 250 });
      await page.mouse.dblclick(cx, cy - 100);
      const empty = await latest("canvasDoubleClick");
      assert.deepEqual(empty.at, { x: 400, y: 150 });
      assert.deepEqual(empty.position, { x: 20, y: 10 - 100 * deviceScaleFactor / zoom });
      await page.mouse.click(cx, cy - 100, { button: "right" });
      assert.deepEqual((await latest("contextMenu")).position, empty.position);
      await page.keyboard.press("ContextMenu");
      assert.equal((await latest("contextMenu")).position, null);

      await send({ cmd: "setMode", mode: "draw" });
      const drag = async (toX, toY) => {
        // Draw begins on NVL's ring outside the visible node.
        await page.mouse.move(x + 25 * zoom + 3, cy);
        await page.mouse.down();
        await page.mouse.move(toX, toY, { steps: 8 });
        await page.mouse.up();
        return latest("drawEnded");
      };
      assert.deepEqual(await drag(cx + dx, cy), { t: "drawEnded", from: "1", to: "2", at: null });
      const toEmpty = await drag(cx, cy - 100);
      assert.equal(toEmpty.to, null);
      assert.deepEqual(toEmpty.at, empty.position);
      await send({ cmd: "setMode", mode: "pan" });
      await send({
        cmd: "setPopup", popup: {
          id: 701, at: empty.at, kind: "editor", title: "Connect nodes",
          items: [{ action: "graph.stage", label: "Stage", enabled: true }],
          fields: [{ label: "Relationship type", value: "" }],
        },
      });
      const field = page.getByRole("dialog").locator("input");
      await field.fill("KNOWS");
      if (deviceScaleFactor === 1) {
        const focus = (await latest("fieldFocus")).field;
        const act = (edit, text = null) => send({ cmd: "editField", field: focus, edit, text });
        await act("selectAll");
        assert.equal(await act("copy"), "KNOWS");
        assert.equal(await act("cut"), "KNOWS");
        assert.equal(await field.inputValue(), "");
        await act("paste", "KNOWS");
        await act("undo");
        assert.equal(await field.inputValue(), "");
        await act("redo");
      } else {
        assert.equal(await latest("fieldFocus"), undefined);
      }
      await field.press("Enter");
      if (deviceScaleFactor === 1) assert.equal((await latest("fieldFocus")).field, null);
      const answer = await latest("popupResult");
      assert.equal(answer.action, "graph.stage");
      assert.deepEqual(answer.values, ["KNOWS"]);
      await send({ cmd: "setStyle", style: { nodeCaptions: false, relationshipCaptions: false, relationshipWidth: 1 } });
      const created = { ...node("pending:3", empty.position), caption: "Pending · Three" };
      const edge = { id: "pending:4", from: "1", to: created.id, type: "A", caption: "Pending · A", width: 1 };
      assert.deepEqual(await send({ cmd: "add", nodes: [created], relationships: [edge] }), { nodes: 3, relationships: 1 });
      await send({ cmd: "update", nodes: [{ ...node("2"), caption: "Delete · Two" }], relationships: [] });
      // NVL may wrap a node caption over multiple lines.
      await page.waitForFunction(() =>
        captions.has("Pending · A") && [...captions].some(line => line.startsWith("Delete")) &&
        [...captions].some(line => line.includes("Three")));
      await page.mouse.dblclick(cx, cy - 100);
      assert.equal((await latest("nodeDoubleClick")).id, created.id);
      assert.deepEqual(await send({ cmd: "remove", nodes: [created.id], relationships: [edge.id] }), { nodes: 2, relationships: 0 });
      // Neither pending operation should start the chosen force layout.
      await page.mouse.dblclick(x, cy);
      assert.equal((await latest("nodeDoubleClick")).id, "1");
      await page.mouse.dblclick(cx + dx, cy);
      assert.equal((await latest("nodeDoubleClick")).id, "2");
      assert.deepEqual(await send({ cmd: "relayout" }), { nodes: 2, layout });
      assert.equal(await latest("error"), undefined);
    });
  }
});

test("browser reads retain their issuing source and exact typed wire payload", async () => {
  const { SnapshotReads } = await import("./session.js");
  const events = [];
  const emit = (kind, json) => events.push([kind, JSON.parse(json)]);
  const source = { id: 1, generation: 1 };
  const first = new SnapshotReads(source, emit);
  const { promise, resolve } = Promise.withResolvers();
  const outstanding = first.beginRun()("query", () => promise);
  source.generation++;
  const next = new SnapshotReads(source, emit).beginRun();
  const wire = '{"rows":[[{"type":"INTEGER","value":9007199254740993}]]}';
  await next("sample", async () => wire);
  await next("nodes", async () => wire);
  resolve(Promise.reject(new Error("late")));
  await outstanding;
  assert.deepEqual(events.map(([kind]) => kind), ["begin", "begin", "reply", "begin", "reply", "reply"]);
  assert.deepEqual(events[2][1].ticket, events[1][1]);
  assert.equal(events[2][1].outcome.rows, wire);
  assert.equal(events[4][1].ticket.request, 2);
  assert.deepEqual(events[5][1].ticket, events[0][1]);
  assert.equal(events[5][1].ticket.source.generation, 1);
  assert.equal(events[5][1].outcome.error, "late");
});

test("snapshot pool isolates failures, caps resources and releases its workers", { timeout: 60000 }, async t => {
  const { browser, url } = await start(t);
  const page = await browser.newPage();
  t.after(() => page.close());
  await startSessions(page, url, 0);
  const data = await Promise.all(["a", "b"].map(async name =>
    new Uint8Array(await readFile("../fixtures/out/browser-" + name + ".rl"))));
  const facts = await page.evaluate(async bytes => {
    const { SnapshotPool } = await import("./pool.js");
    const file = data => new File([data], "same.rl");
    const files = bytes.map(file);
    const pool = new SnapshotPool({ residents: 3, concurrent: 2 });
    const a = pool.open(files[0]);
    const b = pool.open(files[1]);
    const bad = pool.open(file("corrupt"));
    const ceiling = pool.usage;
    const opened = await Promise.allSettled([a.ready, b.ready, bad.ready]);
    const count = async db => (await db.run("MATCH (n) RETURN count(n)")).rows[0][0].value;
    const totals = await Promise.all([count(a), count(b)]);
    const live = pool.usage;
    workerHarness.disconnect(1);
    const afterCrash = await count(a);
    const dead = await count(b).catch(error => error.message);
    pool.close();
    const limited = new SnapshotPool({ residents: 2, bytes: files[0].size + files[1].size });
    const left = limited.open(files[0]);
    const right = limited.open(files[1]);
    let capacity;
    try { limited.open(files[1]); } catch (error) { capacity = error.message; }
    await Promise.all([left.ready, right.ready]);
    left.close();
    for (let i = 0; i < 3; i++) {
      const retry = limited.open(files[0]);
      await retry.ready;
      retry.close();
    }
    const stillOpen = await count(right);
    limited.close();
    return {
      ceiling, opened: opened.map(r => r.status), totals, live, afterCrash, dead, capacity, stillOpen,
      final: limited.usage, peak: workerHarness.peak, active: workerHarness.active,
    };
  }, data);
  assert.equal(facts.ceiling.busy, 2);
  assert.deepEqual(facts.opened, ["fulfilled", "fulfilled", "rejected"]);
  assert.deepEqual(facts.totals, [3, 4]);
  assert.deepEqual(facts.live, { residents: 2, busy: 0, bytes: data[0].length + data[1].length });
  assert.match(facts.dead, /closed/);
  assert.equal(facts.afterCrash, 3);
  assert.match(facts.capacity, /Close a database/);
  assert.equal(facts.stillOpen, 4);
  assert.deepEqual(facts.final, { residents: 0, bytes: 0, busy: 0 });
  assert.ok(facts.peak <= 3);
  assert.equal(facts.active, 0);
});

test("independent database tabs restore editor, lens and graph ownership", { timeout: 120000 }, async t => {
  const { browser, url } = await start(t, true);
  const bytes = await Promise.all(["a", "b"].map(async id =>
    new Uint8Array(await readFile("../fixtures/out/browser-" + id + ".rl"))));
  for (const theme of ["light", "dark"]) {
    await t.test(theme, async t => {
      const page = await viewerPage(browser, url, theme, t);
      const tab = name => page.getByRole("button", { name, exact: true });
      const a = tab("A · books.rl");
      const b = tab("B · books.rl");
      const files = [...bytes, new Uint8Array([0])];
      if (theme === "light") {
        await page.setInputFiles("#file", files.map(buffer => ({
          name: "books.rl", mimeType: "application/octet-stream", buffer: Buffer.from(buffer),
        })));
      } else {
        await page.evaluate(files => {
          const transfer = new DataTransfer();
          for (const bytes of files) transfer.items.add(new File([bytes], "books.rl"));
          document.body.dispatchEvent(new DragEvent("drop", { dataTransfer: transfer }));
        }, files);
      }
      await status(page, "3 nodes in view");
      await page.locator("#sources").getByText(/incomplete or damaged/).waitFor();
      await tab("Close C · books.rl").click();
      await page.waitForFunction(() => [...document.querySelectorAll(".source span")].every(s => !s.textContent));
      assert.equal(await a.getAttribute("aria-pressed"), "true");
      await page.mouse.click(130, 120);
      const statement = "MATCH (p:Place) WHERE id(p) = $id RETURN p LIMIT 1";
      const parameters = '{"id":{"type":"INTEGER","value":2}}';
      await page.fill("#statement", statement);
      await page.fill("#parameters", parameters);
      await page.click("#run");
      await status(page, "1 of 1 rows");
      await page.waitForFunction(() => renders.some(e => e.nodeCount === 1 && e.nonBlank));
      const graph = page.locator("#viz");
      const rect = await graph.boundingBox();
      await page.mouse.click(rect.x + rect.width / 2, rect.y + rect.height / 2);
      await status(page, "1 selected");
      await status(page, "Earth");
      // Wait for the initial fit animation to settle before changing its camera.
      await page.waitForFunction(() => viewports.some(v => v.setGraph === lastGraph));
      await page.evaluate(() => {
        const host = document.querySelector("#viz iframe:not([hidden])").contentWindow;
        window.late = host.ipc.postMessage;
        host.nvlBridge.receive({ cmd: "setViewport", reqId: null, zoom: 1.25, panX: 25, panY: 0 });
      });
      await page.waitForFunction(() => viewports.some(v => v.label === "A · books.rl" && v.panX === 25));
      await b.click();
      await status(page, "4 nodes in view");
      await page.mouse.click(130, 120);
      await page.fill("#statement", "MATCH (p:Place) WHERE id(p) = 2 RETURN p LIMIT 1");
      await page.click("#run");
      await status(page, "1 of 1 rows");
      await page.evaluate(() => late(JSON.stringify({
        t: "selectionChanged", source: "click", selection: { nodes: ["2"], relationships: [] },
      })));
      await status(page, "0 selected");
      await page.mouse.click(360, 120);
      await status(page, "Table ·");
      await page.mouse.click(95, 290);
      await status(page, "Mars (Planet)");
      await b.press("ArrowLeft");
      await status(page, "Earth");
      assert.equal(await page.inputValue("#statement"), statement);
      assert.equal(await page.inputValue("#parameters"), parameters);
      // Ask the original canvas to report its current camera without changing scale.
      await page.evaluate(() => {
        window.viewports = [];
        const host = document.querySelector("#viz iframe:not([hidden])").contentWindow;
        host.nvlBridge.receive({ cmd: "zoomBy", reqId: null, factor: 1 });
      });
      await page.waitForFunction(() => viewports.some(v => v.label === "A · books.rl" && v.panX === 25 && v.zoom === 1.25));
      await a.press("ArrowRight");
      await status(page, "Table ·");
      assert.equal(await page.inputValue("#parameters"), "");
      await page.fill("#statement", "CREATE (:Person)");
      await page.click("#run");
      await page.waitForFunction(() => /read access mode|read-only/.test(document.querySelector("#status").textContent));
      await a.click();
      await status(page, "1 selected");
      await page.setViewportSize({ width: 1000, height: 650 });
      await exerciseBackgroundClose(page, a, b);
      await tab("Close B · books.rl").click();
      await page.waitForFunction(() => !document.querySelector("#viz iframe") && !workerHarness.active);
      await status(page, "Local browser session");
      await page.setInputFiles("#file", "../fixtures/out/browser-a.rl");
      await status(page, "3 nodes in view");
      await page.setInputFiles("#file", "../fixtures/out/browser-a.rl");
      await tab("E · browser-a.rl").click();
      assert.equal(await page.locator("#sources button[aria-pressed]").count(), 2);
    });
  }
});

async function exerciseBackgroundClose(page, a, b) {
  // Initial metadata listing uses worker 0, then A and B use workers 1 and 2.
  await page.evaluate(() => workerHarness.hold(1));
  await page.fill("#statement", "RETURN 42");
  await page.click("#run");
  await page.waitForFunction(() => workerHarness.pending(1) === 1);
  await b.click();
  await page.evaluate(() => workerHarness.resume(1));
  await page.waitForFunction(() => !document.querySelector(".source span").textContent);
  assert.equal(await b.getAttribute("aria-pressed"), "true");
  assert.equal(await page.inputValue("#statement"), "CREATE (:Person)");
  await a.click();
  await status(page, "Table · 1 of 1 rows");
  await page.evaluate(() => workerHarness.hold(1));
  await page.click("#run");
  await page.waitForFunction(() => workerHarness.pending(1) === 1);
  await a.press("Delete");
  await page.evaluate(() => workerHarness.resume(1));
  await page.waitForFunction(() => document.querySelectorAll("#viz iframe").length === 1);
  assert.equal(await b.getAttribute("aria-pressed"), "true");
  assert.equal(await page.inputValue("#statement"), "CREATE (:Person)");
}

test("published Relate binding conforms to the worker result contract", async t => {
  const { browser, url } = await start(t, true);
  const page = await browser.newPage();
  const loaded = [];
  page.on("request", request => loaded.push(request.url()));
  await page.goto(url);
  const file = new Uint8Array(await readFile("../fixtures/out/browser-a.rl"));
  const seed = await readFile("../fixtures/src/browser-a.cypher", "utf8");
  const query = "MATCH path=(b:Book)-[r:SET_IN]->(p:Place) RETURN path,b,r,p,$i AS i, null AS n, " +
    "[1.0, {x: true}] AS xs, date('2024-01-02') AS d, point({x:1,y:2}) AS pt ORDER BY p.name LIMIT 10";
  const parameters = '{"i":{"type":"INTEGER","value":9007199254740993}}';
  const snapshot = await page.evaluate(async ({ file, query, parameters }) => {
    const { Session } = await import("./session.js");
    const session = new Session();
    try {
      await session.open(new File([file], "books.rl"));
      return await session.runWire(query, parameters);
    } finally { session.close(); }
  }, { file, query, parameters });
  assert.equal(loaded.some(path => path.includes("/dist/relate/")), false);
  const result = await page.evaluate(async input => {
    async function probe({ origin, seed, query, parameters }) {
      const core = await import(origin + "/dist/engine.js");
      const binding = await import(origin + "/dist/relate/relate.js");
      const { reader } = await import(origin + "/relate-reader.js");
      await core.default();
      await binding.default();
      const db = new binding.RelateDb();
      const created = JSON.parse(db.execute(seed));
      if (created.error) throw new Error(created.error);
      const owner = reader(db);
      const check = action => {
        try { action(); return "unexpected success"; } catch (e) { return String(e); }
      };
      const run = statement => owner.run(statement, "{}");
      const count = () => JSON.parse(run("MATCH (n) RETURN count(n) AS total")).rows[0][0].value;
      const before = count();
      const failures = [
        check(() => run("CREATE (:Book)")),
        check(() => run("RETURN 1; CREATE (:Book)")),
        check(() => run("RETURN +")),
        check(() => reader(new binding.RelateDb(true, undefined, {safeMode: true})).run("MATCH (n) RETURN n", "{}")),
        check(() => owner.run("RETURN $x", '{"x":{"type":"BYTES","value":"ff"}}')),
        check(() => core.binding_result('{"columns":["a","a"],"columnTypes":["ANY","ANY"],"error":null}', false)),
        check(() => core.binding_result('{"columns":[],"columnTypes":[],"error":null,"rows":[1]}', false)),
      ];
      const wire = owner.run(query, parameters);
      const plan = JSON.parse(owner.explain(query, parameters)).plan.root.name;
      const after = count();
      const timer = reader({
        setStatementTimeout(ms) { if (ms !== 30000) throw new Error("Bad timeout"); },
        execute() { return '{"error":"TimedOut"}'; },
      });
      const trap = reader({
        setStatementTimeout() {},
        execute() { throw new WebAssembly.RuntimeError("unreachable"); },
      });
      failures.push(check(() => timer.run("RETURN 1", "{}")),
        check(() => trap.run("RETURN 1", "{}")), check(() => trap.run("RETURN 1", "{}")));
      owner.free();
      return { before, after, wire, failures, plan };
    }
    const script = "onmessage = e => (" + probe.toString() +
      ")(e.data).then(value => postMessage(value), err => postMessage({error:String(err)}))";
    const url = URL.createObjectURL(new Blob([script], {type:"text/javascript"}));
    const worker = new Worker(url);
    try {
      return await new Promise((resolve, reject) => {
        worker.onmessage = e => e.data.error ? reject(Error(e.data.error)) : resolve(e.data);
        worker.onerror = e => reject(Error(e.message));
        worker.postMessage({origin: location.origin, ...input});
      });
    } finally { worker.terminate(); URL.revokeObjectURL(url); }
  }, { seed, query, parameters });
  assert.equal(result.before, 3);
  assert.equal(result.after, 3);
  assert.ok(result.plan);
  assert.match(result.wire, /9007199254740993/);
  for (const part of ["columns", "rows"]) {
    assert.deepEqual(JSON.parse(result.wire)[part], JSON.parse(snapshot)[part]);
  }
  const errors = [/read access|read.only/i, /parse|syntax/i, /parse|syntax/i,
    /safe mode/i, /Unsupported BYTES/, /Ambiguous/, /Malformed/, /timed out/, /trapped/, /stopped/];
  errors.forEach((expected, i) => assert.match(result.failures[i], expected));
});

async function writer(page, name, hold = false) {
  return page.evaluate(async ({name, hold}) => {
    const script = `
      let db;
      onmessage = async ({data}) => {
        try {
          if (data === "close") { db.free(); return postMessage("closed"); }
          const binding = await import(data.origin + "/writer/relate.js");
          await binding.default();
          db = await binding.RelateDb.open("opfs://" + data.name);
          const {error} = JSON.parse(db.execute("CREATE (:Book {title:'Seed'})"));
          if (error) throw Error(error);
          if (!data.hold) db.free();
          postMessage("ready");
        } catch (err) { postMessage(String(err)); }
      };`;
    const url = URL.createObjectURL(new Blob([script], {type:"text/javascript"}));
    const worker = new Worker(url);
    const send = message => new Promise((resolve, reject) => {
      worker.onmessage = e => resolve(e.data);
      worker.onerror = e => reject(Error(e.message));
      worker.postMessage(message);
    });
    const result = await send({name, hold, origin: location.origin});
    if (hold) window.releaseWriter = async () => { await send("close"); worker.terminate(); };
    else worker.terminate();
    URL.revokeObjectURL(url);
    return result;
  }, {name, hold});
}

async function inventory(page) {
  return page.evaluate(async () => {
    const result = {};
    async function walk(folder, prefix) {
      for await (const [key, handle] of folder) {
        const name = prefix + "/" + key;
        if (handle.kind === "directory") {
          result[name] = "directory";
          await walk(handle, name);
        } else {
          const bytes = await (await handle.getFile()).arrayBuffer();
          result[name] = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)));
        }
      }
    }
    await walk(await navigator.storage.getDirectory(), "");
    return result;
  });
}

test("OPFS discovery, partial stores, writer lock and read-only recovery", async t => {
  const { browser, url } = await start(t, true);
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(url);
  const list = () => page.evaluate(async () => {
    const { SnapshotPool } = await import("./pool.js");
    window.dbPool ??= new SnapshotPool();
    window.items = await dbPool.discover();
    return items.map(({name,kind,error}) => [name,kind,error ?? ""]);
  });
  const open = name => page.evaluate(async name => {
    const item = items.find(i => i.name === name);
    try {
      const handle = dbPool.open(item);
      await handle.ready;
      window.handle = handle;
      return (await handle.run("MATCH (n) RETURN count(n) AS total")).rows[0][0].value;
    } catch (error) { return error.message; }
  },name);
  assert.deepEqual(await list(), []);
  assert.deepEqual(await inventory(page), {});
  await page.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const base = await root.getDirectoryHandle("relate", {create:true});
    const dir = await base.getDirectoryHandle("incomplete", {create:true});
    await dir.getFileHandle("catalog", {create:true});
  });
  const original = await inventory(page);
  assert.match((await list())[0][2], /Missing slot/);
  assert.match(await open("incomplete"), /Missing slot/);
  assert.deepEqual(await inventory(page), original);

  const tab = await page.context().newPage();
  await tab.goto(url);
  assert.equal(await writer(tab, "books"), "ready");
  assert.equal(await writer(tab, "busy", true), "ready");
  await list();
  assert.match(await open("busy"), /busy/i);
  assert.equal(await open("books"), 1);
  await tab.evaluate(() => releaseWriter());
  await page.evaluate(() => handle.close());
  const before = await inventory(page);
  await list();
  assert.equal(await open("busy"), 1);
  await assert.rejects(page.evaluate(() => handle.run("CREATE (:Book)")), /read access|read.only/i);
  await page.evaluate(() => handle.close());
  assert.deepEqual(await inventory(page), before);
  const file = new Uint8Array(await readFile("../fixtures/out/browser-a.rl"));
  const keep = p => p.evaluate(async file => {
    const { Session } = await import("./session.js");
    const db = new Session();
    try {
      await db.open(new File([file], "books.rl"));
      return await db.keep();
    } catch (err) { return err.message; }
    finally { db.close(); }
  }, file);
  const results = await Promise.all([keep(page), keep(tab)]);
  assert.equal(results.filter(name => name === "books.rl").length, 1);
  assert.match(results.find(name => name !== "books.rl"), /already exists/);
  await page.reload();
  const names = await list();
  assert.ok(names.some(([name, kind]) => name === "books" && kind === "opfs"));
  assert.ok(names.some(([name, kind]) => name === "books.rl" && kind === "copy"));
  assert.equal(await open("books.rl"), 3);
  await page.evaluate(async () => {
    handle.close();
    const root = await navigator.storage.getDirectory();
    const base = await root.getDirectoryHandle("relate");
    await base.removeEntry("books", {recursive:true});
  });
  assert.match(await open("books"), /missing/i);
  const second = await start(t, true);
  await page.goto(second.url);
  assert.deepEqual(await list(), []);
});

test("files work with storage disabled and failed Keep cleans up on quota errors", async t => {
  const {browser, url} = await start(t, true);
  const bytes = new Uint8Array(await readFile("../fixtures/out/browser-a.rl"));
  for (const disabled of [true, false]) {
    const page = await browser.newPage();
    await page.route("**/worker.js", async route => {
      const response = await route.fetch();
      const preamble = disabled ? 'Object.defineProperty(navigator, "storage", {value: null});'
        : 'FileSystemFileHandle.prototype.createSyncAccessHandle = async () => { throw new DOMException("Full", "QuotaExceededError"); };';
      await route.fulfill({ response, body: preamble + "\n" + await response.text() });
    });
    await page.goto(url);
    const result = await page.evaluate(async bytes => {
      const { Session } = await import("./session.js");
      const session = new Session();
      try {
        await session.open(new File([bytes], "quota.rl"));
        const message = await session.keep().catch(err => err.message);
        const result = await session.run("MATCH (n) RETURN count(n) AS total");
        return [message, result.rows[0][0].value];
      } finally { session.close(); }
    }, bytes);
    assert.match(result[0], disabled ? /unavailable/ : /Not enough space/);
    assert.equal(result[1], 3);
    assert.equal((await inventory(page))["/relatitor/quota.rl"], undefined);
    await page.close();
  }
});

test("Fleet separates preview, reviewed targets and scoped navigation", async t => {
  const {browser,url} = await start(t, true);
  const data = await Promise.all(["a","b"].map(id => readFile("../fixtures/out/browser-" + id + ".rl")));
  for (const theme of ["light","dark"]) {
    await t.test(theme, async t => {
      const page = await viewerPage(browser, url, theme, t);
      const counts = () => page.evaluate(() => [workerHarness.opens,workerHarness.reads]);
      const button = name => page.getByRole("button", {name, exact:true});
      assert.equal(await writer(page,"example"),"ready");
      await button("Fleet").click();
      await button("Refresh storage").click();
      const db = page.getByRole("button", {name:/Preview .*example/});
      await db.waitFor();
      assert.equal(await page.evaluate(() => document.activeElement.id),"refresh");
      await db.hover();
      await db.press("Enter");
      assert.deepEqual(await counts(), [0,0]);
      await button("Open").click();
      await page.locator("#preview").getByText(/1 nodes · 0 relationships/).waitFor();
      assert.equal((await counts())[0],1);
      await button("Back to workspace").click();
      await page.setInputFiles("#file", data.map(buffer => ({ name:"books.rl", mimeType:"application/octet-stream", buffer })));
      await page.waitForFunction(() => document.querySelectorAll("#sources .source").length === 3 &&
        [...document.querySelectorAll("#sources .source span")].every(span => !span.textContent));
      await button("Fleet").click();
      const before = await counts();
      await page.getByLabel("Select B · books.rl").press("Space");
      await page.getByLabel("Select C · books.rl").check();
      await page.getByRole("button", {name:/Preview C · books/}).click();
      assert.match(await page.textContent("#review"), /B · books.rl, C · books.rl/);
      await page.fill("#filter", "B ·");
      assert.equal(await page.textContent("#review"), "Selected (1) · B · books.rl");
      assert.deepEqual(await counts(), before);
      await page.locator("#preview select").selectOption("2");
      await button("Inspect").click();
      await page.locator("#fleet-inspector").getByText(/Earth/).waitFor();
      await page.locator("#fleet-inspector button").filter({hasText:"SET_IN"}).first().click();
      await page.locator("#fleet-inspector").getByText(/Red Mars/).waitFor();
      await button("Inspect in graph").click();
      await status(page, "Fleet inspection · choose Overview to restore the sample · Red Mars");
      assert.equal(await button("B · books.rl").getAttribute("aria-pressed"), "true");
      await button("Fleet").click();
      await button("Close").click();
      assert.doesNotMatch(await page.textContent("#review"), /books.rl/);
      await page.keyboard.press("Escape");
    });
  }
});

test("Query across preserves each source, observation and visible export", async t => {
  const {browser,url} = await start(t,true);
  const fixtures = await Promise.all(["a","b"].map(id => readFile("../fixtures/out/browser-" + id + ".rl")));
  const query = "MATCH (b:Book)-[r:SET_IN]->(p:Place) RETURN b, r, p ORDER BY p.name LIMIT 25";
  for (const theme of ["light","dark"]) {
    await t.test(theme, async context => {
      const page = await viewerPage(browser,url,theme,context);
      const button = name => page.getByRole("button", {name,exact:true});
      const reads = () => page.evaluate(() => workerHarness.reads);
      const wait = async () => page.waitForFunction(() => !document.getElementById("across-run").disabled);
      const run = async (statement, params = "{}") => {
        await page.fill("#across-statement",statement);
        await page.fill("#across-params",params);
        await page.locator("#across-statement").press("Control+Enter");
        await wait();
      };
      await page.setInputFiles("#file", fixtures.map(buffer => ({name:"books.rl",buffer,mimeType:"application/octet-stream"})));
      await page.waitForFunction(() => document.querySelectorAll(".source").length === 2 &&
        [...document.querySelectorAll(".source span")].every(item => !item.textContent));
      await button("Fleet").click();
      await button("Select open").click();
      await button("Query across").press("Enter");
      assert.match(await page.textContent("#targets"),/A · books.rl · Ready.*B · books.rl · Ready/);
      await run(query);
      const groups = page.locator("#answers details");
      const counts = () => groups.evaluateAll(list => list.map(group => group.querySelectorAll("tbody tr").length));
      assert.deepEqual(await counts(),[2,3]);
      await button("Inspect Place #2 in B · books.rl").click();
      await status(page,"Mars (Planet)");
      await button("Fleet").click();
      assert.deepEqual(await counts(),[2,3]);
      await button("Inspect Place #2 in A · books.rl").click();
      await status(page,"Earth");
      await button("Fleet").click();
      await button("Inspect row 1 in A · books.rl").click();
      assert.match(await page.textContent("#row-detail"),/SET_IN/);
      await button("Close row").click();
      const before = await reads();
      await run("RETURN $missing", "[1,2]");
      assert.match(await page.textContent("#progress"),/JSON object/);
      assert.equal(await reads(),before);
      assert.deepEqual(await counts(),[2,3]);
      assert.match(await page.textContent("#provenance"),/SET_IN/);
      await run(query.replace("RETURN", "WHERE p.name = $name RETURN"), '{"name":"Mars"}');
      assert.deepEqual(await counts(),[1,1]);
      await run("MATCH (p:Place) WHERE p.name = $name RETURN count(p) AS total", '{"name":"Mars"}');
      assert.deepEqual(await page.locator("#answers td:last-child").allTextContents(),["1","1"]);
      await run("CREATE (:Book)");
      assert.match(await page.textContent("#answers"),/read.access|read-only/i);
      const errors = await reads();
      await page.getByLabel("Retry A · books.rl").check();
      await button("Retry checked failures").click();
      await wait();
      assert.equal(await reads(),errors+1);
      assert.equal(await groups.count(),1);
      await run("MATCH (p:Book) RETURN count(p) AS n");
      assert.deepEqual(await page.locator("#answers td:last-child").allTextContents(),["1","1"]);

      if (theme === "dark") return;
      await page.evaluate(() => workerHarness.hold(1));
      await button("Run read-only").click();
      await page.waitForFunction(() => workerHarness.pending(1) === 1);
      await button("Stop").click();
      await wait();
      await page.evaluate(() => workerHarness.resume(1));
      assert.match(await page.textContent("#answers"),/Stopped/);
      await run("RETURN $big AS database", '{"big":9007199254740993,"unused":"sensitive"}');
      await groups.last().locator("summary").click();
      await page.context().grantPermissions(["clipboard-read","clipboard-write"], {origin:url});
      await button("Copy shown").click();
      await page.waitForFunction(() => document.querySelector("#progress").textContent.includes("Copied"));
      const json = await page.evaluate(() => navigator.clipboard.readText());
      assert.match(json,/9007199254740993/);
      assert.doesNotMatch(json,/sensitive/);
      assert.equal(JSON.parse(json).partial,true);
      assert.deepEqual(JSON.parse(json).targets.map(t => t.rows.length),[1,0]);
      for (const format of ["CSV","JSON"]) {
        const [file] = await Promise.all([page.waitForEvent("download"), button(format).click()]);
        const body = await readFile(await file.path(),"utf8");
        assert.doesNotMatch(body,/sensitive/);
        assert.equal(body.match(/9007199254740993/g).length,1);
      }
      await page.selectOption("#view-mode","Stacked");
      assert.equal(await page.locator("#answers tbody tr").count(),2);
      await run("UNWIND range(1,1005) AS i RETURN i LIMIT 1005");
      assert.match(await page.textContent("#answers"), /1000 of 1005 rows · truncated/);
      await run("MATCH (n:Absent) RETURN n LIMIT 1");
      assert.match(await page.textContent("#answers"), /0 of 0 rows/);
      await page.evaluate(() => workerHarness.disconnect(2));
      await run("RETURN 3");
      assert.match(await page.textContent("#answers"),/closed|disconnect/i);
      assert.ok((await page.textContent("#answers")).includes("A · books.rl"));
    });
  }
});

test("Schema compares reviewed databases and eight sequential files", async t => {
  const {browser,url} = await start(t,true);
  const inputs = await Promise.all(["a","b"].map(id => readFile("../fixtures/out/browser-" + id + ".rl")));
  for (const theme of ["light","dark"]) {
    await t.test(theme, async context => {
      const page = await viewerPage(browser,url,theme,context);
      const button = name => page.getByRole("button",{name,exact:true});
      const reads = () => page.evaluate(() => workerHarness.reads);
      const wait = () => page.waitForFunction(() => !document.querySelector("#schema-refresh").disabled);
      await page.setInputFiles("#file", ["../fixtures/out/browser-a.rl","../fixtures/out/browser-b.rl"]);
      await page.waitForFunction(() => document.querySelectorAll(".source").length === 2 &&
        [...document.querySelectorAll(".source span")].every(s => !s.textContent));
      await button("Fleet").click();
      await button("Select open").click();
      await button("Schema").press("Enter");
      await button("Compare selection").press("Enter");
      const cell = page.locator("#schema-grid tbody button");
      assert.equal(await cell.nth(1).textContent(),"4 · +1");
      await cell.first().press("ArrowRight");
      assert.equal(await page.locator("#schema-grid :focus").textContent(),"4 · +1");
      assert.match(await page.innerText("#schema-detail"), /exact.*\n.*MATCH/i);
      const before = await reads();
      await page.selectOption("#schema-reference","1");
      assert.equal(await cell.first().textContent(),"3 · -1");
      assert.equal(await reads(),before);
      await page.evaluate(() => workerHarness.hold(1));
      await button("Retry A · browser-a.rl").press("Enter");
      await page.waitForFunction(() => workerHarness.pending(1));
      assert.match(await page.textContent("#schema-message"), /Refreshing/);
      assert.equal(await cell.first().textContent(),"3 · -1");
      await page.evaluate(() => workerHarness.resume(1));
      await wait();
      assert.equal(await reads(),before+8);
      await page.setInputFiles("#schema-files",Array.from({length:8},(_,i) => ({
        name:i ? i+".rl" : "bad.rl", mimeType:"application/octet-stream",
        buffer:i ? inputs[i%2] : Buffer.from("not a snapshot")
      })));
      await wait();
      assert.equal(await page.locator("#schema-grid thead button").count(),8);
      assert.equal(await page.inputValue("#schema-reference"),"1");
      assert.equal(await cell.first().textContent(),"Unknown");
      assert.equal(await cell.nth(7).textContent(),"4");
      assert.equal(await page.evaluate(() => workerHarness.active),2);
      await button("Discard matrix").click();
      assert.equal(await cell.count(),0);
    });
  }
});
