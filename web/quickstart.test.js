// Run the literal guide examples next to the staged ESM packages.
import test from "node:test";
import assert from "node:assert/strict";
import { readFile, writeFile, unlink } from "node:fs/promises";
import { chromium } from "playwright-core";
import { serveFixture } from "./fixture-server.js";

test("Quickstart registers a real worker, inspects committed data and stops",async t=>{
  const guide=await readFile("quickstart.md","utf8");
  for (const [,name,source] of guide.matchAll(/^### (demo-worker\.js|demo\.html)\n\n```\w+\n([\s\S]+?)\n```/gm)) {
    const path="dist/example/"+name;
    await writeFile(path,source,{flag:"wx"});
    t.after(()=>unlink(path));
  }
  const server=await serveFixture("dist");
  t.after(server.close);
  const browser=await chromium.launch(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{channel:"chrome"});
  t.after(()=>browser.close());
  const app=await browser.newPage();
  const errors=[];
  app.on("pageerror",error=>errors.push(error.message));
  await app.goto(server.url+"example/demo.html");
  await app.locator("#grant").click();
  const view=app.frameLocator("#inspector iframe");
  const press=name=>view.getByRole("button",{name,exact:true}).press("Enter");
  await view.getByLabel("Attach Books",{exact:true}).press("Space");
  await press("Attach selected");
  const frame=app.frames().find(f=>f.url().endsWith("#inspect"));
  await frame.waitForFunction(()=>document.querySelector(".source span")?.textContent==="");
  await press("Select open");
  await press("Query across");
  await view.locator("#across-statement").fill("MATCH (b:Book) RETURN b.title LIMIT 1");
  await press("Run read-only");
  await view.locator("#answers").getByText(/Red Mars/).first().waitFor();
  await app.locator("#stop").click();
  await app.getByText("Stopped",{exact:true}).waitFor();
  assert.equal(app.frames().length,1);
  assert.deepEqual(errors,[]);
});
