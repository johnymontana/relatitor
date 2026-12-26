import { test } from "node:test";
import assert from "node:assert/strict";
import { chromium } from "playwright-core";
import { serveFixture } from "./fixture-server.js";

test("Launch review keeps writers isolated across inspection, transactions and reset",async t=>{
  const server=await serveFixture("dist");
  t.after(server.close);
  const browser=await chromium.launch(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{channel:"chrome"});
  t.after(()=>browser.close());
  for (const colorScheme of ["light","dark"]) {
    await t.test(colorScheme,async t=>{
      const page=await browser.newPage({colorScheme,viewport:{width:1220,height:960}});
      t.after(()=>page.close());
      const errors=[];
      page.on("pageerror",e=>errors.push(e.message));
      page.on("request",r=>{if (!r.url().startsWith(server.url)) errors.push(r.url());});
      await page.goto(server.url+"playground/");
      await page.waitForFunction(()=>!document.querySelector("#reset").disabled);
      assert.match(await page.innerText("#state"),/workers ready/);
      assert.equal(page.frames().length,1);
      await page.evaluate(async()=>{
        const root=await navigator.storage.getDirectory();
        const dir=await root.getDirectoryHandle("relate");
        await dir.getDirectoryHandle("unrelated",{create:true});
      });
      const act=async id=>{
        await page.locator("#"+id).click();
        await page.waitForFunction(()=>!document.querySelector("#reset").disabled);
        return page.innerText("#state");
      };
      const viewer=page.frameLocator("#inspector iframe");
      const button=name=>viewer.getByRole("button",{name,exact:true});
      const run=async (query,params="{}")=>{
        await viewer.locator("#across-statement").fill(query);
        await viewer.locator("#across-params").fill(params);
        await button("Run read-only").press("Enter");
        await viewer.locator("#across-run:enabled").waitFor();
        return (await viewer.locator("#answers").innerText()) || await viewer.locator("#progress").innerText();
      };
      const query=await page.textContent("#query"),params=await page.textContent("#params");
      const attach=async names=>{
        assert.match(await act("enable"),/Fleet/);
        for (const name of names) await viewer.getByLabel("Attach "+name,{exact:true}).press("Space");
        await button("Attach selected").click();
        const child=page.frames().find(f=>f.url().endsWith("#inspect"));
        await child.waitForFunction(n=>document.querySelectorAll(".source").length===n &&
          [...document.querySelectorAll(".source span")].every(s=>!s.textContent),names.length);
        await button("Select open").click();
        await button("Query across").click();
      };
      const all=["Memory","Knowledge","Conversation"];
      await attach(all);
      const initial=await run(query,params);
      assert.match(initial,/Launch[\s\S]*Launch[\s\S]*Echo/);
      const counts=()=>viewer.locator("#answers details").evaluateAll(groups=>groups.map(g=>g.querySelectorAll("tbody tr").length));
      assert.deepEqual(await counts(),[1,1,2]);
      const day="MATCH (c:Claim {key:$key}) RETURN c.day LIMIT 10";
      await act("stage");
      assert.match(await run(day,params),/busy/);
      await act("rollback");
      assert.match(await run(day,params),/Thursday[\s\S]*Friday/);
      await act("stage");
      await act("commit");
      assert.match(await run(day,params),/Friday[\s\S]*Friday/);
      assert.match(await act("retrieve"),/Retrieval 2 used E-17 · Friday/);
      assert.match(await run("MATCH (r:Retrieval)-[:USED]->(e:Evidence) RETURN r.name,e.key ORDER BY r.name LIMIT 10"),/Retrieval 2[\s\S]*E-17/);
      await act("disconnect");
      await attach(all.slice(0,2));
      await run(query,params);
      assert.deepEqual(await counts(),[1,1]);
      for (let i=0;i<2;i++) assert.match(await act("reset"),/Restored/);
      await attach(all);
      await run(query,params);
      assert.deepEqual(await counts(),[1,1,2]);
      await page.locator("#cleanup").click();
      await page.getByText(/demo store removed/).waitFor();
      assert.deepEqual(await page.evaluate(async()=>{
        const dir=await (await navigator.storage.getDirectory()).getDirectoryHandle("relate");
        return Array.fromAsync(dir.keys());
      }),["unrelated"]);
      assert.deepEqual(errors,[]);
    });
  }
});
