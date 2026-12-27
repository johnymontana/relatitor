import assert from "node:assert/strict";
import { test } from "node:test";
import { AutoRefresh } from "./live.js";
import { createChanges } from "./sdk-changes.js";
import { startLive } from "./live-harness.js";

test("Throttle trailing reads, pause, and coalesce a second burst while busy", async t => {
  t.mock.timers.enable({apis:["Date","setTimeout"]});
  const calls = [];
  const auto = new AutoRefresh(signal => {
    const wait = Promise.withResolvers();
    calls.push({signal,wait});
    return wait.promise;
  });
  const tick = n => t.mock.timers.tick(n);
  auto.invalidate();
  tick(5000);
  assert.equal(calls.length,0);
  auto.enable(true);
  for (let i=0;i<100;i++) { tick(10); auto.invalidate(); }
  tick(499);
  assert.equal(calls.length,0);
  tick(1);
  for (let i=0;i<100;i++) auto.invalidate();
  tick(900);
  calls[0].wait.resolve();
  await Promise.resolve();
  tick(1099);
  assert.equal(calls.length,1);
  tick(1);
  assert.equal(calls.length,2);
  auto.hide(true);
  assert(calls[1].signal.aborted);
  calls[1].wait.resolve();
  await Promise.resolve();
  tick(5000);
  assert.equal(calls.length,2);
  auto.hide(false);
  tick(500);
  assert.equal(calls.length,3);
  auto.invalidate();
  auto.enable(false);
  assert(calls[2].signal.aborted);
  calls[2].wait.resolve();
  await Promise.resolve();
  tick(5000);
  assert.equal(calls.length,3);
});

test("Unknown stats invalidate without claiming a commit. Inspector reads never feed back", () => {
  const events = [];
  const owner = createChanges(event => events.push(event));
  const observation = {operation:"execute",transaction:"none",result:"{}"};
  owner.observe({...observation,origin:"inspector"});
  owner.observe({...observation,origin:"app",error:Error()});
  owner.observe({...observation,origin:"app"});
  assert.deepEqual(events,[{kind:"unknown",sequence:1}]);
});

test("Memory and OPFS commit events drive only reviewed bounded refreshes", async t => {
  const open = await startLive(t);
  for (const theme of ["light","dark"]) await t.test(theme,async t => {
    const page = await open(t,theme,true);
    page.setDefaultTimeout(30000);
    const button = name => page.getByRole("button",{name,exact:true});
    const wait = () => page.waitForFunction(() => document.querySelectorAll(".source").length === 2 &&
      [...document.querySelectorAll(".source span")].every(s => !s.textContent));
    const reads = () => page.evaluate(() => app.reads);
    const status = value => page.waitForFunction(value => document.querySelector("#status").textContent.includes(value),value);
    const event = n => page.waitForFunction(n => app.events.at(-1)?.sequence === n,n);
    await page.evaluate(() => {
      const {send,receive} = viewer;
      window.commands = [];
      window.ports = [];
      viewer.send = (source,json) => { commands.push(JSON.parse(json)); send(source,json); };
      viewer.receive = (entry,json) => {
        const msg = JSON.parse(json);
        if (msg.t === "viewport") ports.push(msg);
        receive(entry,json);
      };
    });
    await page.getByLabel("Attach Notes").press("Space");
    await page.getByLabel("Attach Writer").press("Space");
    await button("Attach selected").press("Enter");
    await wait();
    const initial = await reads();
    assert.equal(initial,22);
    assert.match(await page.innerText("#preview"),/External updates untracked/);
    await button("Select open").click();
    await button("Query across").press("Enter");
    await page.fill("#across-statement","MATCH (b:Book) RETURN b LIMIT 10");
    await button("Run read-only").press("Enter");
    await page.waitForFunction(() => !document.querySelector("#across-run").disabled);
    await page.evaluate(async () => {
      const owner = app.memory;
      await app.check(owner,"RETURN 1");
      await owner.call("execute","NOT VALID");
      await owner.call("begin");
      await app.check(owner,"CREATE (:RolledBack)");
      await owner.call("rollback");
      await owner.call("begin");
      await app.check(owner,"RETURN 1");
      await owner.call("commit");
      await owner.call("begin");
      await app.check(owner,"CREATE (:One)");
      await app.check(owner,"CREATE (:Two)");
    });
    assert.deepEqual(await page.evaluate(() => app.events),[]);
    await page.evaluate(() => app.memory.call("commit"));
    await event(1);
    await page.waitForFunction(() => document.querySelector("#answers").textContent.includes("Stale"));
    assert.match(await page.innerText("#answers"),/Notes · Stale/);
    assert.doesNotMatch(await page.innerText("#answers"),/Writer · Stale/);
    const events = await page.evaluate(() => app.events);
    assert.equal(events.length,1);
    assert.equal(events[0].kind,"commit");
    assert.match(events[0].bookmark,/^relate:/);
    assert.equal(await reads(),initial+2);
    await page.click("#browse-tab");
    assert.match(await page.innerText("#preview"),/Stale overview and inspector, catalog/);
    await page.getByLabel("Auto-refresh overview and catalog").press("Space");
    await button("Back to workspace").click();
    await status("3 nodes in view");
    await wait();
    await page.waitForFunction(() => ports.length);
    await page.evaluate(() => {
      const host = document.querySelector("#viz iframe").contentWindow;
      host.ipc.postMessage(JSON.stringify({t:"selectionChanged",source:"click",selection:{nodes:["0"],relationships:[]}}));
      host.nvlBridge.receive({cmd:"setViewport",reqId:null,zoom:1.25,panX:25,panY:0});
    });
    await status("1 selected");
    await page.waitForFunction(() => ports.some(p => p.panX === 25));
    const before = await reads();
    await page.evaluate(async () => {
      const result = await app.memory.call("executeScript","CREATE (:Extra);".repeat(100)+"NOT VALID");
      if (!JSON.parse(result.at(-1)).error) throw Error("Expected partial failure");
    });
    await event(101);
    await status("103 nodes in view");
    await wait();
    assert.equal(await reads(),before+11);
    await status("1 selected");
    assert(await page.evaluate(() => commands.some(c => c.cmd==="setViewport" && c.panX === 25)));
    await button("Fleet").click();
    assert.match(await page.innerText("#preview"),/103 nodes/);
    await page.evaluate(() => { app.delay = true; });
    await button("Refresh live source").click();
    await page.waitForFunction(() => app.held.length);
    await page.evaluate(() => app.check(app.memory,"MATCH (n) DETACH DELETE n"));
    await event(102);
    await page.evaluate(() => { app.delay = false; app.held.shift()(); });
    await page.waitForFunction(() => document.querySelector("#preview").textContent.includes("0 nodes"));
    await wait();
    await status("Selection no longer in refreshed sample");
    await page.evaluate(async () => {
      app.drop = true;
      await app.check(app.durable,"CREATE (:Extra)");
      await app.check(app.durable,"CREATE (:Extra)");
    });
    await event(2);
    await button("Preview B · Writer · Live · App-owned OPFS").click();
    await page.waitForFunction(() => document.querySelector("#preview").textContent.includes("Event gap"));
    const stable = await reads();
    await page.waitForTimeout(700);
    assert.equal(await reads(),stable);
    // A busy owner refuses at the first statement. Rollback never
    // triggers a polling loop or a change.
    await page.evaluate(async () => {
      await app.check(app.memory,"CREATE (:Busy)");
      await app.memory.call("begin");
    });
    await event(103);
    await status("App busy");
    await page.evaluate(() => app.memory.call("rollback"));
    assert.equal(await reads(),stable+1);
    await page.evaluate(() => app.memory.call("reset"));
    await page.getByText(/App reset/).waitFor();
    assert.equal(await page.locator(".source").count(),1);
    await page.evaluate(() => app.grant.revoke());
    await page.locator("#live-review").getByText(/App disconnected/).waitFor();
  });
});
