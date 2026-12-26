import { test } from "node:test";
import assert from "node:assert/strict";

export function contentsTests(start,viewerPage) {
  test("Contents reviews keys, directed evidence and local vector eligibility",async t => {
    const {browser,url} = await start(t,true);
    for (const theme of ["light","dark"]) {
      await t.test(theme,async context => {
        const page = await viewerPage(browser,url,theme,context);
        const button = name => page.getByRole("button",{name,exact:true});
        const field = (name,i) => page.getByLabel(name + " for " + ["A","B","C"][i] +
          " · browser-" + "abc"[i] + ".rl",{exact:true});
        const progress = () => page.waitForFunction(() => !document.querySelector("#contents-run").disabled);
        const mode = value => page.selectOption("#contents-mode",value);
        const pairs = page.locator("#contents-pairs button");
        const details = () => page.textContent("#contents-evidence");
        const compare = async () => {
          assert.equal(await button("Compare contents").isEnabled(),true,await page.innerText("#contents-fields"));
          await button("Compare contents").press("Enter");
          await progress();
          assert.equal(await pairs.count(),3,await page.innerText("#contents-fields"));
        };
        await page.setInputFiles("#file",["a","b","c"].map(x => "../fixtures/out/browser-" + x + ".rl"));
        await page.waitForFunction(() => document.querySelectorAll(".source").length===3 &&
          [...document.querySelectorAll(".source span")].every(e => !e.textContent));
        await button("Fleet").click();
        await button("Contents").press("Enter");
        assert.equal(await button("Compare contents").isEnabled(),false);
        await button("Databases").click();
        await button("Select open").click();
        await button("Contents").press("Enter");
        assert.equal(await field("Key",0).inputValue(),"isbn");
        assert.match(await page.textContent("#contents-fields"),/Overview sample · isbn · STRING "9780553560732"/);
        await compare();
        assert.match(await page.textContent("#contents-fields"),/MATCH.*\$label.*\$limit/);
        assert.match(await pairs.first().textContent(),/100.0%/,await page.innerText("#contents-fields"));
        await page.keyboard.press("Enter");
        assert.match(await details(),/pages · INTEGER 512 → INTEGER 528/);
        await pairs.nth(1).press("Enter");
        assert.match(await details(),/Duplicate key/);
        assert.match(await details(),/Missing key/);

        await mode("edges");
        for (let i=0;i<3;i++) await field("Key",i).fill("title");
        await compare();
        assert.match(await pairs.first().textContent(),/66.7%/,await page.innerText("#contents-fields"));
        await pairs.nth(1).press("Enter");
        assert.match(await details(),/Reverse direction/);
        assert.match(await details(),/SET_IN/);

        await mode("values");
        for (let i=0;i<3;i++) {
          await field("Property",i).fill("missing");
          assert.equal(await button("Compare contents").isEnabled(),false);
          await field("Use unobserved fields",i).check();
        }
        await compare();
        assert.match(await pairs.first().textContent(),/Only NULL shared/);
        assert.doesNotMatch(await pairs.first().textContent(),/%/);
        assert.match(await page.textContent("#contents-fields"),/0 non-null · 3 NULL/);

        await mode("vectors");
        await compare();
        assert.match(await pairs.first().textContent(),/Mean similarity · 100.0%/);
        assert.match(await page.textContent("#contents-fields"),/dimensions 2 × 2, 3 × 1/);
        // Return a different dimension on the same shared name. Preserve the
        // worker's actual typed row envelope and its source and request IDs.
        await page.evaluate(() => { workerHarness.hold(2); workerHarness.hold(3); });
        await button("Compare contents").click();
        await page.waitForFunction(() => workerHarness.pending(2) && workerHarness.pending(3));
        await page.evaluate(() => {
          workerHarness.release(2,0,data => {
            const result = JSON.parse(data.result);
            result.rows[0][0].value.properties.embedding = {type:"LIST",value:[{type:"INTEGER",value:1}]};
            return {...data,result:JSON.stringify(result)};
          });
          workerHarness.resume(2);
          workerHarness.release(3,0,data => {
            const result = JSON.parse(data.result);
            result.totalRows++;
            result.truncated = true;
            return {...data,result:JSON.stringify(result)};
          });
          workerHarness.resume(3);
        });
        await progress();
        assert.match(await pairs.first().textContent(),/No eligible vector pairs/);
        assert.match(await pairs.nth(1).textContent(),/Truncated/);
        assert.doesNotMatch(await pairs.nth(1).textContent(),/%/);
        await pairs.first().press("Enter");
        assert.match(await details(),/Different dimensions/);

        await mode("names");
        for (let i=0;i<3;i++) await field("Label",i).fill("Place");
        await page.evaluate(() => workerHarness.hold(2));
        await button("Compare contents").press("Enter");
        await page.waitForFunction(() => workerHarness.pending(2));
        await page.evaluate(() => {
          workerHarness.release(2,0,({id}) => ({id,error:"Read timed out"}));
          workerHarness.resume(2);
        });
        await progress();
        assert.match(await pairs.first().textContent(),/Unavailable/);
        assert.match(await pairs.nth(1).textContent(),/100.0%/);
        const reads = await page.evaluate(() => workerHarness.reads);
        await button("Retry B · browser-b.rl").press("Enter");
        await progress();
        assert.equal(await page.evaluate(() => workerHarness.reads),reads+1);
        assert.equal(await field("Label",1).inputValue(),"Place");
        assert.match(await pairs.first().textContent(),/66.7%/);
        await pairs.first().press("Enter");
        assert.match(await details(),/mars \(planet\).*added/);
        await button("Inspect B · browser-b.rl · node 2").press("Enter");
        assert.match(await page.textContent("#contents-evidence .original"),/Mars \(Planet\)/);
        await page.keyboard.press("Enter");
        await page.waitForFunction(() => document.querySelector("#status").textContent.includes("Mars (Planet)"));
        assert.equal(await page.evaluate(() => workerHarness.reads),reads+1);
        await button("Fleet").click();
        await button("Databases").press("Enter");
        await button("Clear").click();
        await button("Contents").press("Enter");
        assert.equal(await pairs.count(),0);
        assert.equal(await details(),"");
      });
    }
  });
}
