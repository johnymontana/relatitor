import assert from "node:assert/strict";
import { test } from "node:test";

export function differenceTests(start,viewerPage) {
  test("Frozen graph differences retain evidence and filter graph and table together", async t => {
    const {browser,url} = await start(t,true);
    for (const theme of ["light","dark"]) {
      await t.test(theme,async t => {
        const page = await viewerPage(browser,url,theme,t);
        const button = name => page.getByRole("button",{name,exact:true});
        const run = async query => {
          await page.fill("#across-statement",query);
          await page.locator("#across-statement").press("Control+Enter");
          await page.waitForFunction(() => !document.querySelector("#across-run").disabled);
          await button("Snapshot differences").click();
        };
        await page.setInputFiles("#file", ["a","b"].map(id => "../fixtures/out/browser-" + id + ".rl"));
        await page.waitForFunction(() => document.querySelectorAll(".source").length === 2 &&
          [...document.querySelectorAll(".source span")].every(item => !item.textContent));
        await button("Fleet").click();
        await button("Select open").click();
        await button("Query across").click();
        await run("MATCH (b:Book)-[r:SET_IN]->(p:Place) RETURN b,r,p ORDER BY p.name LIMIT 25");
        await button("Freeze baseline").press("Enter");
        await button("Freeze candidate").press("Enter");
        const before = await page.evaluate(() => workerHarness.reads);
        for (const [label,property] of [["Book","isbn"],["Place","name"]]) {
          if (label === "Place") await button("Add mapping").click();
          for (const side of ["Left","Right"]) {
            await page.getByLabel(side+" label",{exact:true}).last().fill(label);
            await page.getByLabel(side+" property",{exact:true}).last().fill(property);
          }
        }
        await button("Compare captures").press("Enter");
        const view = page.locator(".projection");
        await view.getByText("4 nodes · 3 relationships",{exact:true}).waitFor();
        assert.equal(await view.getByRole("button",{name:/^Added ·/}).count(),2);
        await view.getByRole("button",{name:/^Changed · Red Mars/}).press("Enter");
        assert.match(await view.innerText(),/pages · Old .*512.*New .*528/);
        await view.getByText(/Inspect frozen A/).press("Enter");
        assert.match(await view.locator(".evidence pre").first().innerText(),/512/);
        await page.getByLabel("Change filter").selectOption("added");
        await view.getByText("2 nodes · 1 relationship",{exact:true}).waitFor();
        assert.equal(await view.locator("tbody tr").count(),3);
        assert.equal(await view.getByRole("button",{name:/^Context ·/}).count(),1);
        await button("Reverse sides").click();
        assert.equal(await view.getByRole("button",{name:/^Removed ·/}).count(),2);
        await button("Reverse sides").click();
        assert.equal(await page.evaluate(() => workerHarness.reads),before);
        await button("Return to results").click();
        await run("MATCH (b:Book) RETURN b LIMIT 1");
        await button("Compare captures").click();
        assert.equal(await view.getByRole("button",{name:/^Added ·/}).count(),2);
        await button("Freeze candidate").click();
        await button("Compare captures").click();
        assert.match(await view.innerText(),/Different statements/);
        assert.equal(await view.getByRole("button",{name:/^(Removed|Added) ·/}).count(),0);
        await button("Return to results").click();
        await button("Back to workspace").click();
        await button("Close A · browser-a.rl").click();
        await button("Fleet").click();
        await button("Snapshot differences").click();
        await button("Compare captures").click();
        assert.match(await view.innerText(),/Stale capture/);
        await button("Discard baseline").click();
        assert.equal(await view.count(),0);
        await button("Compare captures").click();
        await page.getByText("Freeze both a baseline and a candidate.").waitFor();
      });
    }
  });
}
