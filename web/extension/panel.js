import { mount } from "../embed.js";
import { listen } from "./bridge.js";

const el = id => document.getElementById(id);
el("extension-id").textContent = chrome.runtime.id;
const tab = chrome.devtools?.inspectedWindow?.tabId;
const panels = chrome.devtools?.panels;
let session, inspector, shown = true;

function state(message,mode) {
  el("status").textContent = message;
  el("connect").hidden = mode !== "available";
  el("disconnect").hidden = !session;
  el("retry").hidden = !!session;
  el("setup").hidden = mode === "mounted";
  el("inspector").hidden = mode !== "mounted";
}

function end() {
  session = undefined;
  inspector?.dispose();
  inspector = undefined;
  el("inspector").replaceChildren();
  state("Disconnected. Enable the app again and retry. Use a compatible v1 SDK.");
  if (shown) el("retry").focus();
}

function theme() {
  return ["dark","light"].includes(panels?.themeName) ? panels.themeName : "auto";
}

async function opened(connection) {
  const active = session;
  try {
    state("Loading the read-only workbench…","mounted");
    inspector = mount({
      container:el("inspector"),connection,theme:theme(),
      assets:new URL("../viewer/",import.meta.url),
      onError:() => { if (session === active) active.close(); },
    });
    await inspector.ready;
    if (session !== active) return;
    const {app,origin} = connection.ticket;
    state("Connected · " + app + " · " + origin,"mounted");
    inspector.focus();
  } catch {
    if (session === active) {
      active.close();
      state("Inspector unavailable. Check the SDK version, packaged assets and authorization, then retry.");
    }
  }
}

function start() {
  if (session || !shown || !Number.isSafeInteger(tab) || tab < 0) return;
  session = listen(tab,{
    available:(app,origin) => {
      state("Review the application before connecting · " + app + " · " + origin,"available");
      el("connect").focus();
    },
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
window.suspend = () => {
  shown = false;
  session?.close();
};
window.activate = () => {
  shown = true;
  start();
};
panels?.onThemeChanged?.addListener(() => {
  const frame = el("inspector").querySelector("iframe");
  if (frame) frame.style.colorScheme = theme();
});
addEventListener("pagehide",window.suspend);
start();
