import { connect } from "../protocol.js";
import { listen } from "./bridge.js";

const el = id => document.getElementById(id);
el("extension-id").textContent = chrome.runtime.id;
const tab = chrome.devtools?.inspectedWindow?.tabId;
let session, client;

function state(message,canConnect=false) {
  el("status").textContent = message;
  el("connect").disabled = !canConnect;
  el("disconnect").disabled = !session;
  el("retry").disabled = !!session;
}

function end() {
  session = undefined;
  client?.close();
  client = undefined;
  el("inspector").replaceChildren();
  state("Disconnected. Enable inspection again in the app and retry.");
}

async function opened({port,ticket}) {
  const active = session;
  try {
    client = connect(port,ticket);
    const sources = await client.ready;
    if (session !== active) return;
    state("Connected · " + ticket.app + " · " + ticket.origin);
    const list = document.createElement("ul");
    for (const source of sources) {
      const row = document.createElement("li");
      row.textContent = source.name + " · " + source.kind;
      list.append(row);
    }
    el("inspector").append(list);
  } catch {
    if (session === active) active.close();
  }
}

function start() {
  if (session || !Number.isSafeInteger(tab) || tab < 0) return;
  session = listen(tab,{
    available:(app,origin) => state("Review the application before connecting · " + app + " · " + origin,true),
    missing:() => state("No enabled app in this tab. Use the inspection SDK on localhost."),
    opened,ended:end,
  });
  state("Checking for an enabled app…");
}

el("connect").onclick = () => {
  state("Connecting…");
  session?.connect();
};
el("retry").onclick = start;
el("disconnect").onclick = () => session?.close();
window.suspend = () => session?.close();
window.activate = start;
addEventListener("pagehide",window.suspend);
start();
