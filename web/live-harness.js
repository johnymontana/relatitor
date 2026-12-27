// Test-only application origin. The staged viewer remains unchanged.
// Only the synthetic application imports a writable engine.
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { chromium } from "playwright-core";

export async function launchApp(t) {
  const server = createServer(async (request,response) => {
    try {
      const path = new URL(request.url,"http://127.0.0.1").pathname.slice(1) || "index.html";
      if (!/^[a-zA-Z0-9_./-]+$/.test(path) || path.includes("..")) throw Error();
      const file = path.startsWith("writer/") ? path.replace("writer/","node_modules/@relate/relate-wasm/") :
        /^sdk(?:[-.][\w.-]+)?\.js$/.test(path) ? path : "dist/site/"+path;
      const type = {html:"text/html",wasm:"application/wasm",js:"text/javascript",css:"text/css"}[path.split(".").pop()];
      if (!type) throw Error();
      const bytes = await readFile(new URL(file,import.meta.url));
      response.writeHead(200,{"Content-Type":type}).end(bytes);
    } catch { response.writeHead(404).end(); }
  });
  server.listen(0,"127.0.0.1");
  await once(server,"listening");
  t.after(() => server.close());
  const origin = "http://127.0.0.1:" + server.address().port;
  const browser = await chromium.launch(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {channel:"chrome"});
  t.after(() => browser.close());
  return {origin,browser};
}

export async function startLive(t) {
  const {origin,browser} = await launchApp(t);
  return async (t,colorScheme,changes=false) => {
    const page = await browser.newPage({colorScheme,viewport:{width:1200,height:780}});
    t.after(() => page.close());
    const errors = [];
    page.on("pageerror",e => errors.push(e.message));
    page.on("request",request => { if (new URL(request.url()).origin !== origin) errors.push("Unexpected external request"); });
    t.after(() => { if (errors.length) throw Error(errors.join("\n")); });
    await page.goto(origin+"/#inspect");
    await page.evaluate(async changes => {
      const {ready,acceptLive} = await import("./viewer.js");
      const {appWorker} = await import("./sdk-host.test.js");
      const {createRegistry} = await import("./sdk.js");
      await ready;
      const registry = createRegistry();
      const [memory,durable] = await Promise.all([appWorker(),appWorker({kind:"opfs",name:"proof"})]);
      const check = async (app,query) => {
        if (JSON.parse(await app.call("execute",query)).error) throw Error("Synthetic host statement failed");
      };
      await check(memory,"CREATE (:Book {title:'Memory evidence', isbn:'9780553560732'})");
      await check(durable,"CREATE (:Book {title:'Writer evidence', isbn:'9780553560732'})");
      const register = port => registry.register({name:"Notes",kind:"memory",changes,port});
      const registration = register(memory.port);
      registry.register({kind:"opfs",name:"Writer",port:durable.port,changes,explain:false});
      const app = window.app = {registry,check,memory,durable,registration,register,reads:0,held:[],events:[]};
      app.enable = async () => {
        app.grant = registry.enable({origin:location.origin,app:"Synthetic app"});
        const {ticket,port} = app.grant;
        const {port1,port2} = new MessageChannel();
        port1.onmessage = ({data}) => {
          if (data.type === "read") app.reads++;
          port.postMessage(data);
        };
        port.onmessage = ({data}) => {
          if (data.type === "change") {
            app.events.push(data.event);
            if (app.drop) { app.drop = false; return; }
          }
          if (app.delay && data.type === "result") app.held.push(() => port1.postMessage(data));
          else port1.postMessage(data);
        };
        await acceptLive({port:port2,ticket});
      };
      await app.enable();
    },changes);
    return page;
  };
}
