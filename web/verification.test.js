// Real keyboard traversal and negative privacy checks, using synthetic data.
// Keep fixture values and request bodies out of test output.
import assert from "node:assert/strict";
import test from "node:test";
import { platform, release } from "node:os";
import { resolve } from "node:path";
import { chromium } from "playwright-core";
import { storage } from "./storage-probe.test.js";
import { serveFixture } from "./fixture-server.js";

const launch = () => chromium.launch(process.env.CHROME_PATH ?
  {executablePath:process.env.CHROME_PATH} : {channel:"chrome"});
const button = (root,name) => root.getByRole("button",{name,exact:true});
const focused = locator => locator.evaluate(el => el === el.ownerDocument.activeElement);
const canary = "synthetic-private-74";

// Locator.press would focus an otherwise unreachable control. Move through
// the actual tab order and ensure the focused control is inside the viewport.
async function reach(page,control,reverse=false) {
  await control.waitFor();
  for (let i=0;i<45;i++) {
    if (await focused(control)) {
      const visible = await control.evaluate(el => {
        const rect = el.getBoundingClientRect();
        const x = (rect.left+rect.right)/2;
        const y = (rect.top+rect.bottom)/2;
        return el.contains(el.ownerDocument.elementFromPoint(x,y));
      });
      assert.equal(visible,true,"Focused control is obscured: "+control);
      return;
    }
    await page.keyboard.press(reverse ? "Shift+Tab" : "Tab");
  }
  assert.fail("Unreachable control: "+control);
}

async function activate(page,control,reverse=false) {
  await reach(page,control,reverse);
  await page.keyboard.press("Enter");
}

async function privacy(t,browser,url,colorScheme) {
  const page = await browser.newPage({colorScheme,viewport:{width:620,height:860}});
  t.after(() => page.close());
  let external = 0, sensitive = 0, exceptions = 0;
  page.on("console",msg => { if (msg.text().includes(canary)) sensitive++; });
  page.on("pageerror",() => exceptions++);
  await page.context().route("**/*",route => {
    const request = route.request();
    if (request.url().includes(canary) || request.postData()?.includes(canary)) sensitive++;
    if (!request.url().startsWith(url)) {
      external++;
      return route.abort();
    }
    return route.continue();
  });
  t.after(() => assert.deepEqual({external,sensitive,exceptions},{external:0,sensitive:0,exceptions:0}));
  return page;
}

test("Keyboard matrix in clean profiles at 125% CSS zoom",{timeout:240000},async t => {
  const server = await serveFixture(resolve("dist"));
  t.after(server.close);
  const browser = await launch();
  t.after(() => browser.close());
  t.diagnostic([platform(),release(),browser.version(),process.version].join(" · "));
  for (const theme of ["light","dark"]) {
    await t.test("Standalone "+theme,async t => {
      const page = await privacy(t,browser,server.url,theme);
      await page.goto(server.url+"site/");
      await page.locator("#choose").waitFor();
      const before = await storage(page);
      await page.setInputFiles("#file",["a","b"].map(key=>"../fixtures/out/browser-"+key+".rl"));
      await page.waitForFunction(() => document.querySelectorAll(".source").length===2 &&
        [...document.querySelectorAll(".source span")].every(s=>!s.textContent));
      await activate(page,button(page,"Fleet"));
      await page.locator("#workbench").evaluate(el=>el.style.zoom="125%");
      await activate(page,button(page,"Select open"));
      await activate(page,button(page,"Schema"),true);
      await activate(page,button(page,"Compare selection"));
      const first = page.getByRole("button",{name:/^Nodes · A · /});
      await reach(page,first);
      await page.keyboard.press("ArrowRight");
      const second = page.getByRole("button",{name:/^Nodes · B · /});
      assert(await focused(second));
      await reach(page,second);
      await activate(page,button(page,"Query across"),true);
      const query = page.getByRole("textbox",{name:"Cypher",exact:true});
      assert(await focused(query));
      await page.keyboard.insertText("MATCH (b:Book)-[r:SET_IN]->(p:Place) RETURN b, r, p ORDER BY p.name LIMIT 25");
      await page.keyboard.press("Control+Enter");
      await page.locator("#answers tbody tr").first().waitFor();
      assert.deepEqual(await page.locator("#answers details").evaluateAll(groups =>
        groups.map(g=>g.querySelectorAll("tbody tr").length)),[2,3]);
      const compare = button(page,"Compare graphs");
      await activate(page,compare);
      const dialog = page.getByRole("dialog",{name:"Compare result graphs"});
      const book = dialog.getByRole("button",{name:/^Red Mars #/}).first();
      await reach(page,book);
      await page.keyboard.press("Enter");
      assert.equal(await book.getAttribute("aria-pressed"),"true");
      await page.keyboard.press("Escape");
      await dialog.waitFor({state:"hidden"});
      assert(await focused(compare));
      // No new assets needed for a bounded read from two attached workers.
      await page.context().setOffline(true);
      await reach(page,query,true);
      await page.keyboard.press("Control+a");
      await page.keyboard.insertText("RETURN $marker AS marker");
      await page.keyboard.press("Tab");
      await page.keyboard.press("Control+a");
      await page.keyboard.insertText(JSON.stringify({marker:canary}));
      await page.keyboard.press("Control+Enter");
      await page.locator("#answers tbody tr").first().waitFor();
      await page.waitForFunction(value=>document.querySelector("#answers").innerText.includes(value),canary);
      await page.keyboard.press("Escape");
      assert(await focused(button(page,"Fleet")));
      assert.deepEqual(await storage(page),before);
    });
    await t.test("Embed "+theme,async t => {
      const page = await privacy(t,browser,server.url,theme);
      await page.goto(server.url+"example/");
      await page.locator("#enable:enabled").waitFor();
      const before = await storage(page);
      const enable = button(page,"Enable inspection");
      await activate(page,enable);
      const frame = page.frameLocator("#inspector > iframe");
      const attach = frame.getByLabel("Attach Orders");
      await attach.waitFor();
      assert(await focused(attach));
      await frame.locator("#workbench").evaluate(el=>el.style.zoom="125%");
      await reach(page,attach);
      await page.keyboard.press("Space");
      await activate(page,button(frame,"Attach selected"),true);
      await frame.locator("#preview").getByText(/1 nodes/).first().waitFor();
      await activate(page,button(frame,"Inspect"));
      await frame.getByText(/Order 1/).first().waitFor();
      await activate(page,button(frame,"Detach app"),true);
      await frame.locator("#live-review").getByText(/App disconnected/).waitFor();
      assert.equal(await frame.getByText(/Order 1/).count(),0);
      await page.keyboard.press("Escape");
      await activate(page,button(page,"Close inspector"),true);
      assert(await focused(enable));
      assert.equal(await page.locator("iframe").count(),0);
      assert.deepEqual(await storage(page),before);
    });
  }
});
