import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cp, mkdtemp, mkdir, rm } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { chromium } from "playwright-core";
import { serveFixture } from "./fixture-server.js";

test("Clean packed consumer stays isolated through remount and revoke",async t=>{
  const root=await mkdtemp(join(tmpdir(),"relatitor-"));
  t.after(()=>rm(root,{recursive:true,force:true}));
  const [pkg]=JSON.parse(execFileSync("npm",["pack","./dist/embed","--ignore-scripts","--json","--pack-destination",root]));
  await mkdir(join(root,"embed"));
  execFileSync("tar",["-xzf",join(root,pkg.filename),"--strip-components=1","-C",join(root,"embed")]);
  await cp("dist/example",join(root,"example"),{recursive:true});
  const server=await serveFixture(root);
  t.after(server.close);
  const browser=await chromium.launch(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {channel:"chrome"});
  t.after(()=>browser.close());
  for (const colorScheme of ["light","dark"]) {
    await t.test(colorScheme,async t=>{
      const page=await browser.newPage({colorScheme,viewport:{width:1180,height:840}});
      t.after(()=>page.close());
      const errors=[];
      page.on("request",r=>{if (!r.url().startsWith(server.url)) errors.push(r.url());});
      page.on("pageerror",e=>errors.push(e.message));
      page.on("console",m=>{if (m.type()==="error") errors.push(m.text());});
      await page.goto(server.url+"example/");
      await page.locator("#notes").fill("Host draft");
      await page.waitForFunction(()=>!document.querySelector("#enable").disabled);
      assert.equal(page.frames().length,1);
      const frame=page.frameLocator("#inspector iframe");
      const click=name=>frame.getByRole("button",{name,exact:true}).click();
      for (let i=0;i<2;i++) {
        await page.locator("#enable").press("Enter");
        await frame.getByLabel("Attach Orders").press("Space");
        await click("Attach selected");
        await frame.locator("#preview").getByText(new RegExp((i+1)+" nodes")).first().waitFor();
        await page.setViewportSize({width:990,height:900});
        await click("Inspect");
        await frame.locator("#fleet-inspector").getByText(/Order 1/).first().waitFor();
        await click("Inspect in graph");
        await frame.locator("#viz").waitFor();
        const f=page.frames().find(f=>f.url().endsWith("#inspect"));
        await f.locator("#fleet").click();
        await click("Select open");
        await click("Query across");
        await frame.locator("#across-statement").fill("MATCH (o:Order) RETURN o LIMIT 10");
        await click("Run read-only");
        await frame.locator("#answers").getByText(/Order 1/).first().waitFor();
        await click("Databases");
        await click("Detach app");
        await frame.locator("#live-review").getByText(/App disconnected/).waitFor();
        await page.locator("#close").press("Enter");
        await page.waitForFunction(()=>!document.querySelector("iframe"));
        assert.equal(await page.inputValue("#notes"),"Host draft");
        assert.equal(await page.evaluate(()=>typeof window.viewer),"undefined");
        await page.locator("#add").click();
        await page.getByText((i+2)+" orders",{exact:true}).waitFor();
      }
      assert.deepEqual(errors,[]);
    });
  }
});
