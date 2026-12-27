import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cp, mkdtemp, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { chromium } from "playwright-core";
import { serveFixture } from "./fixture-server.js";

const release = "dist/release/";
const sha = b => createHash("sha256").update(b).digest("hex");
const json = async path => JSON.parse(await readFile(path));

// Check static resources even when the feature that loads them is not
// exercised in the smoke test. Include wasm-bindgen's relative URL literals.
function validate(files, name) {
  for (const file of ["LICENSE.txt","NOTICES.txt","SHA256SUMS","VERSION.json"]) {
    assert.ok(files.get(file)?.length, "Missing " + file);
  }
  for (const [path, bytes] of files) {
    assert.doesNotMatch(path, /(?:^|\/)(?:\.|fixtures?|example|test|node_modules)|\.(?:rl|db|pem|key|p12|map|test\.js)$/i);
    if (path.endsWith(".json")) {
      assert.ok(["VERSION.json","manifest.json","package.json","embed/package.json"].includes(path));
    }
    if (name !== "playground") assert.doesNotMatch(path, /(?:^|\/)(playground|writer|owner\.js)(?:$|\/)/);
    if (!/\.(?:html|js|css)$/.test(path) || path.endsWith("/nvl-bundle.js")) continue;
    const text = bytes.toString();
    if (path === "index.html" && name === "viewer") {
      assert.match(text, /Content-Security-Policy.*script-src 'self' 'wasm-unsafe-eval';.*worker-src 'self' blob:;/);
      assert.doesNotMatch(text, /'unsafe-eval'/);
    }
    const pattern = path.endsWith(".html") ? /(?:src|href)=["']([^"']+)["']/g :
      path.endsWith(".css") ? /url\(["']?([^'")]+)["']?\)/g :
      /(?:\bfrom\s*|\bimport\s*\(?\s*|new (?:URL|Worker)\(\s*)["']([^"']+)["']/g;
    for (const [,link] of text.matchAll(pattern)) {
      // Mount resolves this one against its caller-supplied assets URL.
      if (link === "data:," || (path.endsWith("embed.js") && link==="index.html#inspect")) continue;
      const target = new URL(link, "https://test.invalid/package/"+path);
      assert.ok(target.href.startsWith("https://test.invalid/package/"), "External URL in "+path);
      const asset = target.pathname.slice("/package/".length)+(link.endsWith("/") ? "index.html" : "");
      assert.ok(files.has(asset), path+" missing "+asset);
    }
  }
}

async function unpack(root, item, versions) {
  const name = item.file.slice(0,-4);
  const destination = join(root,name);
  const bytes = await readFile(release+item.file);
  assert.equal(bytes.length,item.bytes);
  assert.equal(sha(bytes),item.sha256);
  execFileSync("python3",["-m","zipfile","-e",release+item.file,destination]);
  const files = new Map();
  for (const entry of await readdir(destination,{withFileTypes:true,recursive:true})) {
    if (entry.isDirectory()) continue;
    assert.ok(entry.isFile());
    const path = join(entry.parentPath,entry.name);
    files.set(path.slice(destination.length+1),await readFile(path));
  }
  assert.deepEqual([...files.keys()].sort(),item.members);
  const sums = item.members.filter(k=>k!=="SHA256SUMS").map(k=>sha(files.get(k))+"  "+k+"\n").join("");
  assert.equal(files.get("SHA256SUMS").toString(),sums);
  const localOnly = ["embed","extension","playground"].includes(name);
  assert.equal(item.localOnly,localOnly);
  assert.deepEqual(JSON.parse(files.get("VERSION.json")),{...versions,package:name,use:item.use,localOnly});
  validate(files,name);
  if (name === "viewer") {
    for (const path of ["NOTICES.txt","dist/viewer_bg.wasm","worker.js"]) {
      const changed = new Map(files);
      changed.delete(path);
      assert.throws(()=>validate(changed,name),/missing/i);
    }
    for (const path of ["fixture.rl","cert.key","host.json","writer/relate.js","playground/index.html"]) {
      assert.throws(()=>validate(new Map(files).set(path,"secret"),name));
    }
    assert.throws(()=>validate(new Map(files).set("session.js",'new Worker("../worker.js")'),name),/External URL/);
    const unsafe = files.get("index.html").toString().replace("wasm-unsafe-eval","unsafe-eval");
    assert.throws(()=>validate(new Map(files).set("index.html",unsafe),name));
    assert.match(files.get("NOTICES.txt").toString(),/Made with Natural Earth/);
  }
  if (name === "sdk" || name === "loader") {
    assert.equal(JSON.parse(files.get("package.json")).version,versions.relatitor);
    assert.doesNotMatch(item.members.join(" "),/nvl-bundle|relate-app-icon/);
  }
}

test("Unpack and serve all archives to a clean typed consumer",async t=>{
  const root = await mkdtemp(join(tmpdir(),"relatitor-packages-"));
  t.after(()=>rm(root,{recursive:true,force:true}));
  const {versions,artifacts} = await json(release+"inventory.json");
  assert.deepEqual(artifacts.map(a=>a.file),["viewer.zip","sdk.zip","loader.zip","embed.zip","extension.zip","playground.zip"]);
  for (const item of artifacts) await unpack(root,item,versions);

  // The typed SDK has exactly one peer, installed here from the locked npm tree.
  await cp("node_modules/@relate/relate-wasm",join(root,"node_modules/@relate/relate-wasm"),{recursive:true});
  await writeFile(join(root,"consumer.mts"),`
    import {createRegistry, createOwner} from "./sdk/sdk.js";
    import {RelateDb} from "@relate/relate-wasm";
    import {isWasmTrap} from "@relate/relate-wasm/trap.js";
    import {binding_params, binding_result} from "./sdk/dist/engine.js";
    import {mount} from "./loader/embed.js";
    const owner = await createOwner({RelateDb,isWasmTrap,binding_params,binding_result,kind:"memory"});
    const registry = createRegistry();
    registry.register({port:owner.connect(),name:"Local",kind:"memory"});
    const connection = registry.enable({origin:location.origin,app:"Local"});
    mount({container:document.body,assets:"./embed/viewer/",connection});
  `);
  execFileSync("../crates/relatitor/web/node_modules/.bin/tsc",[
    "--strict","--noEmit","--target","es2023","--module","nodenext","--lib","es2023,dom,esnext.disposable",
    join(root,"consumer.mts")],{stdio:"inherit"});

  await writeFile(join(root,"index.html"),'<!doctype html><link rel="icon" href="data:,"><main style="height:80vh"></main>');
  await writeFile(join(root,"consumer.js"),`
    import init,{RelateDb} from "./node_modules/@relate/relate-wasm/relate.js";
    import {isWasmTrap} from "./node_modules/@relate/relate-wasm/trap.js";
    import engine,{binding_params,binding_result} from "./sdk/dist/engine.js";
    import {createOwner} from "./sdk/sdk.js";
    await Promise.all([init(),engine()]);
    const owner=await createOwner({RelateDb,isWasmTrap,binding_params,binding_result,kind:"memory"});
    await owner.execute("CREATE (:Order)");
    const port=owner.connect();
    postMessage({port},[port]);
  `);
  const server = await serveFixture(root);
  t.after(server.close);
  const browser = await chromium.launch(process.env.CHROME_PATH ?
    {executablePath:process.env.CHROME_PATH} : {channel:"chrome"});
  t.after(()=>browser.close());
  const errors = [];
  const page = await browser.newPage();
  page.setDefaultTimeout(45000);
  page.on("pageerror",error=>errors.push(error.message));
  page.on("request",r=>{if (!r.url().startsWith(server.url)) errors.push(r.url());});
  page.on("response",r=>{
    const type = {js:"text/javascript",wasm:"application/wasm",css:"text/css"}[r.url().split(".").pop()];
    if (r.status()>=400 || (type && r.url().startsWith(server.url) && !r.headers()["content-type"]?.startsWith(type))) {
      errors.push(r.url());
    }
  });
  await page.goto(server.url+"viewer/");
  await page.locator("#files").waitFor();
  await page.goto(server.url);
  await page.evaluate(async()=>{
    const {createRegistry} = await import("./sdk/sdk.js");
    const {mount} = await import("./loader/embed.js");
    const worker = new Worker("./consumer.js",{type:"module"});
    const port = await new Promise((resolve,reject)=>{
      worker.onmessage = e=>resolve(e.data.port);
      worker.onerror = ()=>reject(Error("Worker failed"));
    });
    const registry = createRegistry();
    registry.register({name:"Local",kind:"memory",port});
    const connection = registry.enable({app:"Host",origin:location.origin});
    await mount({container:document.querySelector("main"),assets:"./embed/viewer/",connection}).ready;
  });
  const frame = page.frameLocator("iframe");
  await frame.getByLabel("Attach Local").check();
  await frame.getByRole("button",{name:"Attach selected"}).click();
  await frame.locator("#preview").getByText(/1 nodes?/).first().waitFor();
  await page.goto(server.url+"playground/playground/");
  await page.waitForFunction(()=>!document.querySelector("#reset").disabled);
  assert.deepEqual(errors,[]);
});

test("Load the unpacked extension with its own service worker and panel",async t=>{
  const root = await mkdtemp(join(tmpdir(),"relatitor-extension-"));
  t.after(()=>rm(root,{recursive:true,force:true}));
  const {versions,artifacts} = await json(release+"inventory.json");
  await unpack(root,artifacts.find(a=>a.file==="extension.zip"),versions);
  const dir = join(root,"extension");
  const browser = await chromium.launchPersistentContext("",{
    ...(process.env.EXTENSION_CHROME_PATH ? {executablePath:process.env.EXTENSION_CHROME_PATH} : {channel:"chromium"}),
    headless:true,ignoreDefaultArgs:["--disable-extensions"],args:["--disable-extensions-except="+dir,"--load-extension="+dir],
  });
  t.after(()=>browser.close());
  const worker = browser.serviceWorkers()[0] ?? await browser.waitForEvent("serviceworker");
  const extension = new URL("/",worker.url()).href;
  const page = await browser.newPage();
  page.setDefaultTimeout(45000);
  await page.goto(extension+"extension/panel.html");
  await page.locator("#status").waitFor();
  assert.equal(await page.title(),"Relatitor");
});
