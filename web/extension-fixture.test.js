// Test-only writer and Chromium driver. No test hooks in the extension.
import { chromium } from "playwright-core";
import { createServer } from "node:http";
import { once } from "node:events";
import { readFile, readdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";

export async function loopback(t) {
  const packaged = new URL("./dist/extension/",import.meta.url);
  const names = new Set(await readdir(packaged,{recursive:true}));
  const policy = JSON.parse(await readFile(new URL("manifest.json",packaged),"utf8"))
    .content_security_policy.extension_pages;
  const server = createServer(async (request,response) => {
    const url = request.url;
    if (url === "/favicon.ico") return response.writeHead(204).end();
    if (names.has(url.slice(1)) && /\.(js|html|css|wasm)$/.test(url)) {
      const type = {js:"text/javascript",html:"text/html",css:"text/css",wasm:"application/wasm"};
      const headers = {"Content-Type":type[url.split(".").at(-1)],"Content-Security-Policy":policy};
      return response.writeHead(200,headers).end(await readFile(new URL(url.slice(1),packaged)));
    }
    if (url === "/") {
      return response.writeHead(200,{"Content-Type":"text/html"}).end(
        '<!doctype html><title>Synthetic host</title><button>Enable</button>');
    }
    const path = url.replace(/^\/writer\//,"/node_modules/@relate/relate-wasm/");
    if (!["/extension/route.js","/extension/bridge.js"].includes(path) &&
        !/^\/(sdk(-changes|-trace|-host\.test|-worker\.test)?|protocol|devtools)\.js$/.test(path) &&
        !/^\/dist\/engine(\.js|_bg.wasm)$/.test(path) &&
        !/^\/node_modules\/@relate\/relate-wasm\/(relate(_bg.wasm|.js)|trap.js|snippets\/[a-z0-9-]+\/js\/opfs.js)$/.test(path)) {
      return response.writeHead(404).end();
    }
    const bytes = await readFile(new URL("." + path,import.meta.url));
    response.writeHead(200,{"Content-Type":path.endsWith(".wasm")?"application/wasm":"text/javascript"}).end(bytes);
  });
  server.listen(0,"127.0.0.1");
  await once(server,"listening");
  t.after(() => server.close());
  return "http://127.0.0.1:" + server.address().port;
}

export async function registerWorkers({extensionId,statements}) {
  const {createRegistry} = await import("/sdk.js");
  const {appWorker} = await import("/sdk-host.test.js");
  const {connectDevTools} = await import("/devtools.js");
  self.registry = createRegistry();
  self.owners = [];
  for (const [name,statement] of statements) {
    const owner = await appWorker();
    await owner.call("execute",statement);
    self.owners.push(owner);
    registry.register({name,kind:"memory",port:owner.port});
  }
  self.offer = () => {
    self.link = connectDevTools({extensionId,registry,app:"Agent"});
    link.ready.catch(error => { self.fault = error.message; });
  };
  if (location.pathname === "/") document.querySelector("button").onclick = offer;
}

export async function fixture(t) {
  const origin = await loopback(t);
  const dir = fileURLToPath(new URL("./dist/extension",import.meta.url));
  const context = await chromium.launchPersistentContext("",{
    ...(process.env.EXTENSION_CHROME_PATH ? {executablePath:process.env.EXTENSION_CHROME_PATH} : {channel:"chromium"}),
    headless:true,ignoreDefaultArgs:["--disable-extensions"],args:["--disable-extensions-except=" + dir,"--load-extension=" + dir],
  });
  t.after(() => context.close());
  const worker = context.serviceWorkers()[0] ?? await context.waitForEvent("serviceworker");
  t.diagnostic("Unpacked Chromium " + (context.browser()?.version() ?? await worker.evaluate(()=>navigator.userAgent)));
  const extensionId = new URL(worker.url()).hostname;
  const panelUrl = "chrome-extension://" + extensionId + "/extension/panel.html";

  async function host(url=origin) {
    const page = await context.newPage();
    await page.goto(url);
    await page.bringToFront();
    const tab = await worker.evaluate(async () => (await chrome.tabs.query({active:true}))[0].id);
    return {page,tab};
  }

  async function instrument(page, statements) {
    await page.evaluate(registerWorkers,{extensionId,statements});
  }

  async function enable(page) {
    await page.getByRole("button",{name:"Enable"}).click();
    await page.evaluate(() => link.ready);
  }

  async function panel(tab, colorScheme="light", observe = () => {}) {
    const page = await context.newPage();
    observe(page);
    await page.emulateMedia({colorScheme});
    // Real packaged panel and service worker. Only Chrome DevTools' trusted
    // tab-ID provider is supplied by the harness in this direct page test.
    if (tab !== undefined) await page.addInitScript(tabId => {
      if (window !== top) return;
      Object.defineProperty(chrome,"devtools",{value:{inspectedWindow:{tabId}}});
    },tab);
    await page.goto(panelUrl);
    return page;
  }
  return {origin,context,extensionId,host,instrument,enable,panel};
}

export function syntheticPorts() {
  if (window !== top) return;
  function event() {
    const listeners = [];
    return {addListener:fn=>listeners.push(fn),emit:value=>listeners.forEach(fn=>fn(value))};
  }
  // Simulate only Chrome's JSON transport. Keep SDK, grants, protocol,
  // sender checks, bridge and the application worker on production paths.
  const ready = new Promise(resolve => { self.beginRoute = resolve; });
  const runtime = {id:"a".repeat(32),getURL:p=>location.origin+"/"+p,
    onConnect:event(),onConnectExternal:event(),
    connect(name,external) {
      const a = {onMessage:event(),onDisconnect:event()};
      const b = {onMessage:event(),onDisconnect:event(),name:(external??name).name,
        sender:external ?
          {tab:{id:31},frameId:0,documentId:"demo",documentLifecycle:"active",origin:location.origin,url:location.href} :
          {id:runtime.id,url:runtime.getURL("extension/panel.html")}};
      let dead = false;
      for (const [from,to] of [[a,b],[b,a]]) {
        from.postMessage = m => {
          const body = JSON.stringify(m);
          ready.then(() => { if (!dead) to.onMessage.emit(JSON.parse(body)); });
        };
        from.disconnect = () => {
          if (dead) return;
          dead = true;
          ready.then(() => to.onDisconnect.emit());
        };
      }
      ready.then(() => (external ? runtime.onConnectExternal : runtime.onConnect).emit(b));
      return a;
    },
  };
  Object.defineProperty(window.chrome,"runtime",{value:runtime});
  Object.defineProperty(window.chrome,"tabs",{value:{onRemoved:event(),onUpdated:event()}});
  Object.defineProperty(window.chrome,"devtools",{value:{inspectedWindow:{tabId:31}}});
}
