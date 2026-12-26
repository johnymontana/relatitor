import assert from "node:assert/strict";
import { test } from "node:test";
import { startLive } from "./live-harness.js";

test("Review memory and writer-held OPFS alongside a file and revoke during a mixed run", async t => {
  const open = await startLive(t);
  for (const theme of ["light","dark"]) {
    await t.test(theme,async t => {
      const page = await open(t,theme);
      const button = name => page.getByRole("button",{name,exact:true});
      const wait = count => page.waitForFunction(count => document.querySelectorAll(".source").length === count &&
        [...document.querySelectorAll(".source span")].every(s => !s.textContent),count);
      const run = async () => {
        await page.fill("#across-statement","MATCH (b:Book) RETURN b LIMIT 10");
        await button("Run read-only").press("Enter");
        await page.waitForFunction(() => !document.querySelector("#across-run").disabled);
      };
      const answers = () => page.innerText("#answers");
      const listing = await page.innerText("#live-review");
      assert.match(listing,/Synthetic app/);
      assert.match(listing,/App-owned OPFS/);
      assert.equal(await page.evaluate(() => app.reads),0);
      assert.equal(await page.locator("#refresh").isVisible(),false);
      await page.getByLabel("Attach Notes").press("Space");
      await page.getByLabel("Attach Writer").press("Space");
      await button("Attach selected").press("Enter");
      await wait(2);
      assert.equal(await page.locator("#keep").isVisible(),false);
      await button("Preview B · Writer · Live · App-owned OPFS").click();
      assert.match(await page.innerText("#preview"),/Explain unavailable/);
      await button("Preview A · Notes · Live · App-owned memory").click();
      await button("Inspect").click();
      await page.getByText("title · \"Memory evidence\"").waitFor();
      await page.evaluate(() => app.check(app.memory,"CREATE (:Place {name:'Changed'})"));
      await button("Refresh live source").click();
      await page.waitForFunction(() => document.querySelector("#preview").innerText.includes("2 nodes"));
      await button("Back to workspace").click();
      await page.mouse.click(130,120); // Query
      await page.fill("#statement","MATCH (b:Book) RETURN b LIMIT 5");
      await page.locator("#statement").press("Control+Enter");
      await page.waitForFunction(() => document.querySelector("#status").textContent.includes("1 of 1 rows"));
      await button("Fleet").click();
      await button("Explain query draft").click();
      await page.waitForFunction(() => document.querySelector("#preview pre")?.textContent.includes("New plan"));
      await button("Back to workspace").click();
      await page.setInputFiles("#file","../fixtures/out/browser-a.rl");
      await wait(3);
      await button("Fleet").click();
      await button("Select open").click();
      await button("Query across").press("Enter");
      await page.evaluate(() => app.memory.call("begin"));
      await run();
      assert.match(await answers(),/App busy/);
      assert.match(await answers(),/Writer evidence/);
      await page.evaluate(() => app.memory.call("rollback"));
      await run();
      assert.match(await answers(),/Memory evidence[\s\S]*Writer evidence[\s\S]*Red Mars/);
      await button("Compare graphs").click();
      await page.locator(".linked-graphs summary").click();
      for (const side of ["Left","Right"]) {
        await page.getByLabel(side+" label",{exact:true}).fill("Book");
        await page.getByLabel(side+" property",{exact:true}).fill("isbn");
      }
      await button("Link selections").click();
      await page.getByText("Memory evidence #0",{exact:true}).press("Enter");
      assert.equal(await page.locator(".graph-pane").last().locator("[aria-pressed=true]").textContent(),"Writer evidence #0");
      await button("Return to results").click();
      await button("Snapshot differences").click();
      await button("Freeze baseline").click();
      await button("Return to results").click();
      await page.evaluate(() => { app.delay = true; });
      await button("Run read-only").click();
      await page.waitForFunction(() => app.held.length >= 2);
      await page.evaluate(() => app.grant.revoke());
      await wait(1);
      await page.evaluate(() => {
        app.held.forEach(f => f());
        app.delay = false;
      });
      await page.waitForFunction(() => !document.querySelector("#across-run").disabled);
      assert.doesNotMatch(await page.textContent("body"),/Writer evidence|Memory evidence|Notes/);
      await page.selectOption("#observation",{index:1});
      assert.match(await answers(),/Red Mars/);
      await button("Snapshot differences").click();
      assert.equal(await page.getByText("No capture",{exact:true}).count(),2);
      await button("Return to results").click();
      const keys = await page.evaluate(async () => {
        await app.check(app.durable,"CREATE (:Place {name:'Still writable'})");
        app.registration.revoke();
        app.register(await app.memory.call("reconnect"));
        await app.enable();
        return Array.fromAsync((await navigator.storage.getDirectory()).keys());
      });
      assert.deepEqual(keys,["relate"]);
      assert.equal(await page.getByLabel("Attach Notes").isChecked(),false);
      await page.getByLabel("Attach Notes").check();
      await button("Attach selected").click();
      await wait(2);
      assert.equal(await page.getByLabel("Select D · Notes").isChecked(),false);
      await button("Detach app").click();
      await wait(1);
      await page.evaluate(async () => {
        app.registry.dispose();
        await Promise.all([app.memory.close(),app.durable.close()]);
      });
    });
  }
});
