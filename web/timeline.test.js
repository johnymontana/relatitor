import { test } from "node:test";
import assert from "node:assert/strict";
import { chromium } from "playwright-core";
import { serveFixture } from "./fixture-server.js";
import { fixture } from "./extension-fixture.test.js";

async function exercise(app,page) {
  page.setDefaultTimeout(20000);
  const viewer=page.frameLocator("#inspector iframe");
  const button=name=>viewer.getByRole("button",{name,exact:true});
  const field=id=>viewer.locator("#"+id);
  const act=async id=>{
    await app.locator("#"+id).click();
    await app.waitForFunction(()=>!document.querySelector("#reset").disabled);
    return app.innerText("#state");
  };
  if (app===page) assert.match(await act("enable"),/Fleet/);
  else {
    assert.match(await act("pair"),/Review/);
    await page.getByText(/Review the application/).waitFor();
    await page.getByRole("button",{name:"Connect",exact:true}).click();
  }
  for (const name of ["Memory","Knowledge","Conversation"]) await viewer.getByLabel("Attach "+name,{exact:true}).press("Space");
  await button("Attach selected").press("Enter");
  const frame=page.frames().find(f=>f.url().endsWith("#inspect"));
  await frame.waitForFunction(()=>document.querySelectorAll(".source").length===3 &&
    [...document.querySelectorAll(".source span")].every(s=>!s.textContent));
  await button("Select open").press("Enter");
  await button("Query across").press("Enter");
  await field("across-statement").fill(await app.textContent("#query"));
  await field("across-params").fill(await app.textContent("#params"));
  await button("Run read-only").press("Enter");
  await field("across-run").and(viewer.locator(":enabled")).waitFor();
  await button("Timeline").press("Enter");
  const detail=field("trace-detail"),events=field("trace-events"),filter=field("timeline-source");
  const coverage=pattern=>field("trace-coverage").filter({hasText:pattern}).waitFor();
  await coverage(/Memory · off/);
  assert.match(await field("pin-info").innerText(),/No earlier snapshot/);
  await act("trace");
  await coverage(/Conversation · metadata/);
  assert.match(await act("failure"),/failed as expected/);
  await events.getByText(/Knowledge .*app · execute · failed/).press("Enter");
  assert.match(await detail.innerText(),/Statement withheld/);
  await app.check("#text");
  await act("trace");
  await coverage(/Conversation · text/);
  assert.equal(await detail.innerText(),"");
  assert.match(await act("retrieve"),/E-17 · Friday/);
  await events.getByText(/Conversation .*app · execute/).press("Enter");
  assert.match(await detail.innerText(),/CREATE[\s\S]+unavailable/);
  assert.equal(await button("Explain read").count(),0);
  await events.getByText(/Knowledge .*app · execute/).press("Enter");
  assert.match(await detail.innerText(),/CITES/);
  assert.ok(await detail.evaluate(d=>d===document.activeElement));
  await detail.locator("textarea").fill(await app.textContent("#params"));
  await button("Explain read").press("Enter");
  await detail.getByText(/New read-only plan/).waitFor();
  await events.getByText(/Knowledge .*inspector · explain/).waitFor();
  assert.equal(await events.getByText(/Conversation .*execute/).count(),1);
  await filter.selectOption({label:"Knowledge"});
  await button("Pause").press("Enter");
  await coverage(/paused/);
  await act("failure");
  await button("Resume").press("Enter");
  await button("Pause").waitFor();
  assert.doesNotMatch(await events.innerText(),/failed/);
  await button("Clear trace").press("Enter");
  await events.locator("button").first().waitFor({state:"detached"});
  assert.equal(await detail.innerText(),"");
  await filter.selectOption({label:"Memory"});
  await button("Pin last read").press("Enter");
  await field("pin-info").filter({hasText:/Pinned/}).waitFor();
  for (const op of ["rollback","commit"]) {
    await act("stage");
    await act(op);
    await events.getByText(new RegExp("app · "+op)).waitFor();
    await button("Capture again").press("Enter");
    const difference=viewer.getByRole("dialog",{name:"Snapshot differences",exact:true});
    await difference.waitFor();
    if (op==="rollback") {
      for (const label of ["Claim","Evidence"]) {
        if (label==="Evidence") await button("Add mapping").press("Enter");
        for (const side of ["Left","Right"]) {
          await difference.getByLabel(side+" label",{exact:true}).last().fill(label);
          await difference.getByLabel(side+" property",{exact:true}).last().fill("key");
        }
      }
    }
    await button("Compare captures").press("Enter");
    const view=difference.locator(".projection");
    await view.waitFor();
    const changed=view.getByRole("button",{name:/^Changed ·/});
    assert.equal(await changed.count(),op==="rollback"?0:1);
    if (op==="commit") {
      await changed.press("Enter");
      assert.match(await view.innerText(),/day · Old .*Thursday.*New .*Friday/);
    }
    await button("Return to results").press("Enter");
  }
  await act("untrace");
  await coverage(/Memory · off/);
  assert.equal(await events.locator("button").count(),0);
  await act("close");
  await page.locator("#inspector iframe").waitFor({state:"detached"});
  await app.locator("#cleanup").click();
  await app.getByText(/demo store removed/).waitFor();
}

test("Embedded timeline compares captures and respects trace consent",async t=>{
  const server=await serveFixture("dist");
  t.after(server.close);
  const browser=await chromium.launch(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{channel:"chrome"});
  t.after(()=>browser.close());
  for (const colorScheme of ["light","dark"]) {
    const app=await browser.newPage({colorScheme,viewport:{width:1220,height:960}});
    app.on("pageerror",e=>console.error(e.stack));
    await app.goto(server.url+"playground/");
    await exercise(app,app);
    await app.close();
  }
});

test("Unpacked timeline uses the same app workers through the external runtime",async t=>{
  const server=await serveFixture("dist");
  t.after(server.close);
  const {host,panel,extensionId}=await fixture(t);
  const {page:app,tab}=await host(server.url+"playground/");
  const page=await panel(tab);
  await page.getByText(/No enabled app/).waitFor();
  await app.fill("#extension-id",extensionId);
  await exercise(app,page);
});

test("Embedded timeline isolates equal clocks, old deliveries and gaps",async t=>{
  const server=await serveFixture("dist");
  t.after(server.close);
  const browser=await chromium.launch(process.env.CHROME_PATH?{executablePath:process.env.CHROME_PATH}:{channel:"chrome"});
  t.after(()=>browser.close());
  const page=await browser.newPage();
  await page.goto(server.url+"site/");
  await page.locator("#fleet").click();
  await page.evaluate(async()=>{
    const {Timeline}=await import("./timeline.js");
    const sources=["A","B"].map(name=>({name,id:name,capabilities:["trace"]}));
    const timeline=new Timeline({live:new EventTarget(),tab(){},editor:{current(){},difference:{slots:[]}}});
    let send;
    timeline.connect({sources,subscribe(fn){send=fn;}});
    document.getElementById("timeline").hidden=false;
    document.getElementById("browse").hidden=true;
    function emit(i,sequence,statement) {
      send({source:sources[i],type:"trace",event:{at:123,sequence,dropped:0,origin:"app",rows:0,
        durationMs:0,operation:"execute",transaction:"none",consent:"text",status:"ok",statement}});
    }
    emit(0,3,"current");
    emit(1,1,"independent");
    emit(0,2,"obsolete");
  });
  const list=page.locator("#trace-events");
  await list.getByText(/A #3/).press("Enter");
  assert.match(await page.innerText("#trace-detail"),/current/);
  assert.match(await page.innerText("#trace-coverage"),/A · text · 2 dropped.*B · text · 0 dropped/);
  assert.equal(await list.locator("button").count(),2);
  await list.getByText(/B #1/).press("Enter");
  assert.match(await page.innerText("#trace-detail"),/independent/);
});
