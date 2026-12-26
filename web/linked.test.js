import assert from "node:assert/strict";
import { test } from "node:test";

export function linkedTests(start, viewerPage) {
  test("Linked result graphs retain independent cameras, keys and inspectors", async t => {
    const {browser,url} = await start(t,true);
    for (const theme of ["light","dark"]) {
      await t.test(theme, async t => {
        const page = await viewerPage(browser,url,theme,t);
        page.setDefaultTimeout(30000);
        const button = name => page.getByRole("button",{name,exact:true});
        const panes = page.locator(".graph-pane");
        const a = panes.nth(0);
        const b = panes.nth(1);
        const selected = pane => pane.locator("[aria-pressed=true]");
        const open = () => button("Compare graphs").press("Enter");
        const leave = async () => {
          await button("Return to results").click();
          await page.waitForFunction(() => !document.querySelector(".graph-pair iframe"));
        };
        await page.setInputFiles("#file", ["a","b","c"].map(id => "../fixtures/out/browser-" + id + ".rl"));
        await page.waitForFunction(() => document.querySelectorAll(".source").length === 3 &&
          [...document.querySelectorAll(".source span")].every(item => !item.textContent));
        await button("Fleet").click();
        await button("Select open").click();
        await button("Query across").click();
        // Observe live NVL callbacks, without substituting a renderer.
        await page.evaluate(async () => {
          const {ComparisonGraph} = await import("./dist/viewer.js");
          const {receive,select} = ComparisonGraph.prototype;
          window.pairEvents = [];
          window.changes = [];
          ComparisonGraph.prototype.receive = function(mount,serial,text) {
            const result = receive.call(this,mount,serial,text);
            pairEvents.push({mount, ...JSON.parse(text), commands:JSON.parse(result).commands});
            return result;
          };
          ComparisonGraph.prototype.select = function(target) {
            changes.push(JSON.parse(target));
            return select.call(this,target);
          };
        });
        const run = async statement => {
          await page.fill("#across-statement",statement);
          await page.locator("#across-statement").press("Control+Enter");
          await page.waitForFunction(() => !document.querySelector("#across-run").disabled);
          await open();
        };
        await run("MATCH (b:Book)-[r:SET_IN]->(p:Place) RETURN b,r,p ORDER BY p.name LIMIT 25");
        await page.waitForFunction(() => pairEvents.filter(e => e.t === "rendered" && e.nonBlank).length === 2);
        assert.deepEqual(await page.evaluate(() => pairEvents.filter(e => e.t === "rendered")
          .map(e => [e.nodeCount,e.relationshipCount]).sort()), [[3,2],[4,3]]);
        const left = await page.evaluate(() => pairEvents.find(e => e.t === "rendered" && e.nodeCount === 3).mount);
        await page.waitForFunction(() => ["viewport", "layoutPositions"].every(t =>
          new Set(pairEvents.filter(e => e.t === t).map(e => e.mount)).size === 2));
        const rightCamera = () => page.evaluate(id => pairEvents.findLast(e => e.t === "viewport" && e.mount !== id),left);
        // Wait for a distinct user camera on the right. A fit animation can
        // report an intermediate zoom even after the layout has settled.
        await b.locator("iframe").evaluate(frame => {
          frame.contentWindow.nvlBridge.receive({cmd:"setViewport",reqId:null,zoom:1.5,panX:5,panY:10});
        });
        await page.waitForFunction(id => pairEvents.findLast(e => e.t === "viewport" && e.mount !== id)?.zoom === 1.5,left);
        const camera = await rightCamera();
        await a.locator("iframe").evaluate(frame => {
          window.lateGraph = frame.contentWindow.ipc.postMessage;
          frame.contentWindow.nvlBridge.receive({cmd:"setViewport",reqId:null,zoom:1.25,panX:12,panY:2});
        });
        await page.waitForFunction(id => pairEvents.some(e => e.mount === id && e.t === "viewport" && e.zoom === 1.25),left);
        assert.deepEqual(await rightCamera(),camera);
        await a.getByText("Earth #2",{exact:true}).press("Enter");
        assert.equal(await selected(b).count(),0);
        await page.locator(".linked-graphs summary").click();
        const rule = async (label, property) => {
          for (const side of ["Left","Right"]) {
            await page.getByLabel(side + " label",{exact:true}).last().fill(label);
            await page.getByLabel(side + " property",{exact:true}).last().fill(property);
          }
        };
        await rule("Book","isbn");
        await button("Add mapping").click();
        await rule("Place","name");
        await button("Link selections").press("Enter");
        await a.getByText("Earth #2",{exact:true}).press("Enter");
        assert.equal(await selected(b).textContent(),"Earth #3");
        await b.getByText("Mars (Planet) #2",{exact:true}).press("Enter");
        assert.equal(await selected(a).count(),0);
        assert.match(await page.textContent(".linked-graphs [role=status]"),/No confirmed counterpart/);
        await b.getByText("Red Mars #0",{exact:true}).press("Enter");
        assert.match(await a.locator("pre").textContent(),/512/);
        assert.match(await b.locator("pre").textContent(),/528/);
        assert.equal(await selected(b).evaluate(el => el === document.activeElement),true);
        await a.getByText("Earth #2",{exact:true}).click();
        await page.locator(".linked-graphs summary").click();
        await a.locator("iframe").evaluate(frame => {
          changes.length = 0;
          window.focusStart = pairEvents.length;
          frame.contentWindow.nvlBridge.receive({cmd:"focus",reqId:null,node:"0"});
        });
        await page.waitForFunction(id => pairEvents.slice(focusStart).some(e => e.mount === id && e.t === "viewport" && e.zoom === 1),left);
        await a.locator("iframe").click();
        await b.locator("[aria-pressed=true]").filter({hasText:"Red Mars"}).waitFor();
        assert.equal(await selected(a).textContent(),"Red Mars #0");
        assert.equal(await page.evaluate(() => changes.length),1);
        await a.locator("iframe").click({button:"right"});
        const inspect = a.frameLocator("iframe").getByRole("menuitem",{name:"Show in Inspector"});
        await inspect.waitFor();
        await b.locator("iframe").evaluate(frame => {
          const {id} = pairEvents.findLast(e => e.t === "contextMenu").commands[0].popup;
          frame.contentWindow.ipc.postMessage(JSON.stringify({
            t:"popupResult",id,action:"graph.inspect",values:[],
          }));
        });
        assert.equal(await page.evaluate(() => changes.length),1);
        await inspect.click();
        assert.match(await a.locator("pre").textContent(),/512/);
        assert.deepEqual(await rightCamera(),camera);
        await leave();
        await open();
        await page.waitForFunction(() => pairEvents.filter(e => e.t === "ready").length === 4);
        assert.equal(await page.evaluate(() => pairEvents.filter(e => e.t === "ready").slice(2).every(e =>
          e.commands.some(c => c.cmd === "setGraph" && c.positions.length === c.nodes.length) &&
          e.commands.some(c => c.cmd === "setViewport"))),true);
        await page.evaluate(() => lateGraph(JSON.stringify({t:"selectionChanged", source:"click",
          selection:{nodes:["2"],relationships:[]}})));
        assert.equal(await selected(a).textContent(),"Red Mars #0");
        const ground = await page.locator(".linked-graphs").evaluate(el => getComputedStyle(el).backgroundColor);
        await page.emulateMedia({colorScheme:theme === "light" ? "dark" : "light"});
        await page.waitForFunction(before => getComputedStyle(document.querySelector(".linked-graphs"))
          .backgroundColor !== before, ground);
        await page.setViewportSize({width:650,height:680});
        assert.ok((await b.boundingBox()).y > (await a.boundingBox()).y);
        await selected(a).press("ArrowDown");
        await page.keyboard.press("Enter");
        assert.equal(await selected(b).textContent(),"Earth #3");
        await leave();
        await run("MATCH (b:Book) RETURN b ORDER BY b.title LIMIT 10");
        await page.getByLabel("Right result",{exact:true}).selectOption({index:2});
        await page.locator(".linked-graphs summary").click();
        await button("Link selections").press("Enter");
        await a.getByText("Red Mars #0",{exact:true}).click();
        assert.match(await page.textContent(".linked-graphs [role=status]"),/Ambiguous/);
        assert.equal(await selected(b).count(),0);
        await page.getByRole("button",{name:/Choose Duplicate/}).press("Enter");
        assert.match(await selected(b).textContent(),/Duplicate/);
        await page.evaluate(() => {
          const picker = document.querySelector('[aria-label="Right result"]');
          picker.selectedIndex = 1;
          picker.dispatchEvent(new Event("change"));
          document.querySelectorAll(".source button:last-child")[1].click();
        });
        assert.equal(await panes.locator("iframe").count(),1);
        assert.match(await b.textContent(),/Source closed/);
        await a.getByText("Red Mars #0",{exact:true}).click();
        assert.match(await a.locator("pre").textContent(),/512/);
        await leave();
      });
    }
  });
}
