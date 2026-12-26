import assert from "node:assert/strict";
import { test } from "node:test";

export function overlayTests(start,viewerPage) {
  test("Overlay preserves original values and endpoints through visibility changes", async t => {
    const {browser,url} = await start(t,true);
    for (const theme of ["light","dark"]) {
      await t.test(theme,async t => {
        const page = await viewerPage(browser,url,theme,t);
        const button = name => page.getByRole("button",{name,exact:true});
        await page.setInputFiles("#file", ["a","b"].map(id => "../fixtures/out/browser-" + id + ".rl"));
        await page.waitForFunction(() => document.querySelectorAll(".source").length === 2 &&
          [...document.querySelectorAll(".source span")].every(item => !item.textContent));
        await button("Fleet").click();
        await button("Select open").click();
        await button("Query across").click();
        await page.fill("#across-statement","MATCH (b:Book)-[r:SET_IN]->(p:Place) RETURN b,r,p ORDER BY p.name LIMIT 25");
        await page.locator("#across-statement").press("Control+Enter");
        await page.waitForFunction(() => !document.querySelector("#across-run").disabled);
        await button("Compare graphs").click();
        await page.locator(".linked-graphs summary").click();
        for (const [label,property] of [["Book","isbn"],["Place","name"]]) {
          if (label === "Place") await button("Add mapping").click();
          for (const side of ["Left","Right"]) {
            await page.getByLabel(side+" label",{exact:true}).last().fill(label);
            await page.getByLabel(side+" property",{exact:true}).last().fill(property);
          }
        }
        await button("Overlay graphs").press("Enter");
        const view = page.locator(".projection");
        const count = async expected => {
          await view.getByText(expected,{exact:true}).waitFor();
          assert.equal(await view.locator("iframe").count(),1);
        };
        await count("4 nodes · 3 relationships");
        assert.equal(await view.locator("tbody tr").count(),7);
        assert.equal(await view.getByRole("button",{name:/SET_IN · Shared/}).count(),2);
        const right = view.getByRole("checkbox",{name:/Right/});
        await right.press("Space");
        await count("3 nodes · 2 relationships");
        assert.doesNotMatch(await view.innerText(), /Mars \(Planet\)/);
        await right.press("Space");
        await count("4 nodes · 3 relationships");
        await view.getByRole("button",{name:/Red Mars · Shared/}).press("Enter");
        const evidence = view.locator(".evidence");
        assert.match(await evidence.innerText(), /pages[\s\S]*512[\s\S]*528/);
        await view.getByRole("button",{name:/SET_IN · Shared/}).first().press("Enter");
        assert.equal(await evidence.locator("pre").count(),2);
        await view.getByRole("button",{name:/Earth · Shared/}).press("Enter");
        await button("Open original in B · browser-b.rl").press("Enter");
        assert.equal(await page.locator(".graph-pair [aria-pressed=true]").textContent(),"Earth #3");
        assert.equal(await view.count(),0);
        await button("Overlay graphs").click();
        await page.getByLabel("Left property",{exact:true}).first().fill("other");
        assert.equal(await view.count(),0);
      });
    }
  });
}
