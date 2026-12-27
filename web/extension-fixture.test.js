// Test-only writer and Chromium driver. No test hooks in the extension.
import { chromium } from "playwright-core";
import { createServer } from "node:http";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

export async function loopback(t) {
  const server = createServer(async (request,response) => {
    const url = request.url;
    if (url === "/") {
      return response.writeHead(200,{"Content-Type":"text/html"}).end(
        '<!doctype html><title>Synthetic host</title><button>Enable</button>');
    }
    const path = url.replace(/^\/writer\//,"/node_modules/@relate/relate-wasm/");
    if (!["/extension/route.js","/extension/bridge.js"].includes(path) &&
        !/^\/(sdk(-host.test|-worker.test)?|protocol|devtools)\.js$/.test(path) &&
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

export async function fixture(t) {
  const origin = await loopback(t);
  const dir = fileURLToPath(new URL("./dist/extension",import.meta.url));
  const context = await chromium.launchPersistentContext("",{
    ...(process.env.EXTENSION_CHROME_PATH ? {executablePath:process.env.EXTENSION_CHROME_PATH} : {channel:"chromium"}),
    headless:true,ignoreDefaultArgs:["--disable-extensions"],args:["--disable-extensions-except=" + dir,"--load-extension=" + dir],
  });
  t.after(() => context.close());
  const worker = context.serviceWorkers()[0] ?? await context.waitForEvent("serviceworker");
  const extensionId = new URL(worker.url()).hostname;
  const panelUrl = "chrome-extension://" + extensionId + "/extension/panel.html";

  async function host() {
    const page = await context.newPage();
    await page.goto(origin);
    await page.bringToFront();
    const tab = await worker.evaluate(async () => (await chrome.tabs.query({active:true}))[0].id);
    return {page,tab};
  }

  async function instrument(page, statements) {
    await page.evaluate(async ({extensionId,statements}) => {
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
      document.querySelector("button").onclick = () => {
        self.link = connectDevTools({extensionId,registry,app:"Agent"});
        link.ready.catch(error => { self.fault = error.message; });
      };
    },{extensionId,statements});
  }

  async function enable(page) {
    await page.getByRole("button",{name:"Enable"}).click();
    await page.evaluate(() => link.ready);
  }

  async function panel(tab, colorScheme="light") {
    const page = await context.newPage();
    await page.emulateMedia({colorScheme});
    // Real packaged panel and service worker. Only Chrome DevTools' trusted
    // tab-ID provider is supplied by the harness in this direct page test.
    if (tab !== undefined) await page.addInitScript(tabId => {
      Object.defineProperty(chrome,"devtools",{value:{inspectedWindow:{tabId}}});
    },tab);
    await page.goto(panelUrl);
    return page;
  }
  return {origin,context,extensionId,host,instrument,enable,panel};
}
