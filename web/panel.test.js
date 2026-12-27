import assert from "node:assert/strict";
import test from "node:test";
import { chromium } from "playwright-core";
import { storage } from "./storage-probe.test.js";
import { fixture,loopback,registerWorkers,syntheticPorts } from "./extension-fixture.test.js";

const statements = [
  ["Memory","CREATE (:Book {title:'Memory book'})-[:REFERS {claim:'First'}]->(:Place {name:'Earth'})"],
  ["Knowledge","CREATE (:Book {title:'Knowledge book'})-[:REFERS {claim:'Second'}]->(:Place {name:'Mars'})"],
];

function observe(page,base,errors) {
  page.on("pageerror",() => errors.push("page error"));
  page.on("request",request => {
    if (!request.url().startsWith(base+"/")) errors.push("unexpected request");
  });
  page.on("console",event => {
    if (event.type() === "error" || /Content Security Policy|Memory book|Knowledge book|MATCH \(b:Book\)/.test(event.text())) {
      errors.push("unexpected console output");
    }
  });
}

async function exercise(page,theme,errors,app) {
  await page.setViewportSize({width:theme==="dark" ? 460 : 1110,height:830});
  await page.getByText(/Review the application/).waitFor();
  const before = await storage(page);
  assert(await page.getByRole("button",{name:"Connect",exact:true}).evaluate(el=>el===document.activeElement));
  await page.keyboard.press("Enter");
  const panel = page.frameLocator("#inspector > iframe");
  const button = name => panel.getByRole("button",{name,exact:true});
  await panel.getByLabel("Attach Memory").press("Space");
  await panel.getByLabel("Attach Knowledge").press("Space");
  await button("Attach selected").press("Enter");
  const frame = page.frames().find(f => f.url().endsWith("index.html#inspect"));
  await frame.waitForFunction(() => document.querySelectorAll(".source").length===2 &&
    [...document.querySelectorAll(".source span")].every(s => !s.textContent));
  assert(!await panel.locator("#refresh").isVisible());
  assert(!await panel.locator("#keep").isVisible());
  await button("Select open").press("Enter");
  await button("Query across").press("Enter");
  const editor = panel.locator("#across-statement");
  await editor.fill("MATCH (b:Book)-[r:REFERS]->(p:Place) RETURN b,r,p LIMIT 5");
  await editor.press("Control+Enter");
  const answers = panel.locator("#answers");
  await answers.getByText(/Knowledge book/).waitFor();
  assert.match(await answers.innerText(),/Memory book[\s\S]*Knowledge book/);
  await panel.getByRole("button",{name:/Inspect Book #0 in B · Knowledge/}).press("Enter");
  await frame.waitForFunction(() => document.querySelector("#status").textContent.includes("Knowledge book"));
  await button("Fleet").press("Enter");
  await panel.getByRole("button",{name:/Inspect .*REFERS .* in A · Memory/}).press("Enter");
  await frame.waitForFunction(() =>
    document.querySelector(".source [aria-pressed=true]")?.textContent.startsWith("A · Memory") &&
    document.querySelector("#status").textContent.includes("Fleet inspection"));
  assert.equal(await page.locator("#inspector > iframe").count(),1);
  if (app) await app.evaluate(() => link.revoke());
  else await page.evaluate(() => { suspend(); suspend(); });
  await page.getByText(/Disconnected/).waitFor();
  assert.equal(await page.locator("#inspector > iframe").count(),0);
  if (app) {
    assert(await page.getByRole("button",{name:"Retry"}).evaluate(el=>el===document.activeElement));
    await page.keyboard.press("Enter");
  } else {
    await page.evaluate(() => { activate(); activate(); });
  }
  await page.getByText(/No enabled app/).waitFor();
  assert.equal(await page.locator("#inspector").innerText(),"");
  assert.deepEqual(await storage(page),before);
  assert.deepEqual(errors,[]);
}

test("Packaged panel uses the embed under the extension CSP with loopback ports",{timeout:120000},async t => {
  const origin = await loopback(t);
  const browser = await chromium.launch(process.env.CHROME_PATH ?
    {executablePath:process.env.CHROME_PATH} : {channel:"chromium"});
  t.after(() => browser.close());
  const page = await browser.newPage({colorScheme:"dark"});
  const errors = [];
  observe(page,origin,errors);
  await page.addInitScript(syntheticPorts);
  await page.goto(origin+"/extension/panel.html");
  await page.evaluate(async () => {
    const {install} = await import("./route.js");
    install(chrome.runtime,chrome.tabs);
    beginRoute();
  });
  await page.evaluate(registerWorkers,{extensionId:"a".repeat(32),statements});
  await page.evaluate(() => { offer(); return link.ready; });
  await exercise(page,"dark",errors,page);
  await page.evaluate(() => owners[0].call("execute","CREATE (:After)"));
});

test("Unpacked extension mounts the production workbench in both themes",{timeout:180000},async t => {
  const {host,panel,enable,instrument,extensionId} = await fixture(t);
  const {page:app,tab} = await host();
  await instrument(app,statements);
  for (const theme of ["light","dark"]) {
    const errors = [];
    const page = await panel(tab,theme,p => observe(p,"chrome-extension://"+extensionId,errors));
    await page.getByText(/No enabled app/).waitFor();
    await enable(app);
    await exercise(page,theme,errors,theme==="dark" ? app : null);
    await page.close();
    await app.evaluate(() => owners[0].call("execute","CREATE (:After)"));
  }
});
