// GPUI owns the workspace and its layout. A native control strip owns the
// File references, per-source editor drafts and the lifetime of each DOM host.
import { Fleet } from "./fleet.js";
import init from "./dist/viewer.js";
import { SnapshotPool } from "./pool.js";
import { SnapshotReads } from "./session.js";

const element = id => document.getElementById(id);
const pool = new SnapshotPool();
const entries = [];
// Never allocate a neighboring graph while the embedding frame is going away.
let unloading = false;
addEventListener("pagehide", e => { unloading = !e.persisted; });
const embedded = location.hash === "#inspect";
const mounted = Promise.withResolvers();
export const ready = mounted.promise;

// Explicit local integration only. The embedder is responsible for checking
// the sender and target origin before transferring this dedicated port.
export async function acceptLive(connection) {
  await ready;
  return fleet.live.accept(connection);
}

export function detachLive() {
  fleet?.live.detach();
}
let active;
let preferred;
let emit;
let statements;
let theme;
let serial = 0;
let pendingSize;

let fleet;
let candidates = [];
function nextLabel(name) {
  const number = serial++;
  return (number < 26 ? String.fromCharCode(65 + number) : String(number + 1)) + " · " + name;
}
async function copies() {
  if (embedded) return;
  try {
    candidates = await pool.discover();
    fleet.list(candidates);
    element("saved").replaceChildren(...candidates.map(({ name, kind, error }, i) =>
      new Option((kind === "opfs" ? "OPFS · " : "Copy · ") + name + (error ? " (unavailable)" : ""), String(i))));
    element("saved").hidden = element("reopen").hidden = !candidates.length;
    element("reopen").textContent = candidates.some(c => c.kind === "opfs") ? "Open stored" : "Open copy";
  } catch (error) {
    fleet.list([], error.message);
    element("saved").hidden = element("reopen").hidden = true;
  }
}

function notify(entry, body) {
  if (entries.includes(entry)) emit("notice", JSON.stringify({ source: entry.session.source, body }));
}

function controls() {
  element("keep").hidden = embedded || !active || active.stored || active.input.kind === "live";
  element("keep").disabled = !!active?.busy;
  for (const id of ["run", "statement", "parameters"]) element(id).disabled = !active || active.busy;
}

async function job(entry, message, task) {
  if (!entry || entry.busy) return;
  entry.busy = true;
  entry.status.textContent = message;
  controls();
  notify(entry, message);
  try {
    await task();
  } catch (error) {
    notify(entry, error.message);
  } finally {
    entry.status.textContent = "";
    entry.busy = false;
    controls();
    fleet.live.badge(entry);
  }
}

// NVL owns document-level listeners and a global bridge. Give each visited
// database its own same-origin document. Removing the frame drops them all.
function surface(entry) {
  const frame = document.createElement("iframe");
  frame.title = "Graph for " + entry.label;
  element("viz").append(frame);
  const host = frame.contentWindow;
  const doc = frame.contentDocument;
  doc.body.style.cssText = "margin:0;overflow:hidden;font:14px system-ui";
  const canvas = doc.createElement("div");
  canvas.id = "viz";
  canvas.style.cssText = "position:absolute;inset:0;contain:strict";
  doc.body.append(canvas);
  host.__RELATITOR = { theme };
  host.ipc = { postMessage: text => window.viewer.receive(entry, text) };
  host.addEventListener("drop", drop);
  const script = doc.createElement("script");
  script.src = new URL("./dist/nvl-bundle.js", import.meta.url).href;
  script.onerror = () => notify(entry, "The graph bundle could not load. Reopen this file.");
  doc.head.append(script);
  return frame;
}

function activate(entry, focus = false) {
  if (focus) preferred = null;
  if (entry !== active) {
    if (active) {
      active.statement = element("statement").value;
      active.parameters = element("parameters").value;
      active.frame.hidden = true;
      active.button.setAttribute("aria-pressed", "false");
    }
    active = entry;
    element("statement").value = entry.statement;
    element("parameters").value = entry.parameters;
    entry.button.setAttribute("aria-pressed", "true");
    emit("activate", JSON.stringify(entry.session.source));
    entry.frame ??= surface(entry);
    entry.frame.hidden = false;
    if (entry.ready) {
      window.viewer.receive(entry, entry.ready);
      entry.ready = null;
    }
    controls();
  }
  if (focus) entry.button.focus();
  entry.button.scrollIntoView({ block: "nearest", inline: "nearest" });
}

function close(entry) {
  const index = entries.indexOf(entry);
  if (index < 0) return;
  entries.splice(index, 1);
  fleet.remove(entry);
  entry.item.remove();
  entry.frame?.remove();
  entry.session?.close();
  if (entry.opened) emit("close", JSON.stringify(entry.session.source));
  if (entry === active) {
    active = null;
    const neighbor = entries.slice(index).find(e => e.opened) ?? entries.slice(0, index).findLast(e => e.opened);
    if (neighbor && !unloading) activate(neighbor, true);
    else {
      element("statement").value = element("parameters").value = "";
      element("choose").focus();
    }
  } else {
    (active?.button ?? element("choose")).focus();
  }
  controls();
  if (!entries.length) emit("files", "false");
}

async function open(entry, batch, index) {
  entry.button.disabled = true;
  entry.button.textContent = entry.label;
  entry.status.textContent = "Opening…";
  try {
    const session = entry.input.kind === "live" ? fleet.live.open(entry.input) : pool.open(entry.input);
    entry.session = session;
    const info = await session.ready;
    if (!entries.includes(entry)) return;
    entry.opened = true;
    entry.stored = info.stored;
    entry.button.disabled = false;
    entry.button.setAttribute("aria-pressed", "false");
    entry.button.onclick = () => activate(entry, true);
    entry.reads = new SnapshotReads(session.source, emit);
    emit("open", JSON.stringify({ source: session.source, body: info }));
    if (!active || (batch === preferred && index < batch.selected)) {
      batch.selected = index;
      activate(entry);
    }
    await refresh(entry);
  } catch (error) {
    if (!entries.includes(entry)) return;
    entry.button.disabled = false;
    entry.button.textContent = "Retry " + entry.label;
    entry.status.textContent = error.message;
    entry.button.onclick = () => {
      preferred = { selected: Infinity };
      open(entry, preferred, 0);
    };
  } finally {
    fleet.changed();
  }
}

async function refresh(entry,signal) {
  const sequence = entry.input.sequence;
  const current = () => !signal?.aborted && entries.includes(entry) && entry.input.sequence === sequence;
  await job(entry, "Reading overview…", async () => {
    const run = entry.reads.beginRun();
    for (const [key, statement] of Object.entries(statements)) {
      if (!await run(key, async () => {
        const wire = await entry.session.runWire(statement,"{}",{signal,current,background:!!signal});
        if (!current()) throw Error("Refresh paused.");
        if (key === "sample") {
          entry.sample = wire;
          entry.sampleSequence = sequence;
        }
        return wire;
      })) {
        if (entry.input.kind === "live") return;
        break;
      }
    }
    if (current()) await fleet.observe(entry,signal);
  });
}

function add(inputs) {
  const batch = { selected: Infinity };
  preferred = batch;
  for (const [index, input] of Array.from(inputs).entries()) {
    const name = typeof input === "string" ? input : input.name;
    const label = fleet.label(input) ?? nextLabel(name);
    const item = document.createElement("div");
    item.className = "source";
    const button = document.createElement("button");
    button.title = label;
    const status = document.createElement("span");
    status.setAttribute("role", "status");
    const remove = document.createElement("button");
    remove.textContent = "×";
    remove.setAttribute("aria-label", "Close " + label);
    const entry = { input, label, item, button, status, statement: statements.sample, parameters: "" };
    remove.onclick = () => close(entry);
    item.append(button, status, remove);
    element("sources").append(item);
    entries.push(entry);
    if (input.kind === "live") fleet.live.track(entry);
    fleet.added(entry);
    if (entries.length === 1) emit("files", "true");
    open(entry, batch, index);
  }
}

function drop(event) {
  event.preventDefault();
  add(event.dataTransfer.files);
}

function listen() {
  addEventListener("dragover", event => event.preventDefault());
  element("drop").addEventListener("drop", drop);
  element("choose").onclick = () => element("file").click();
  element("file").onchange = event => {
    add(event.target.files);
    event.target.value = "";
  };
  element("reopen").onclick = () => add([candidates[element("saved").selectedIndex]]);
  element("keep").onclick = () => {
    const entry = active;
    if (embedded || entry?.input.kind === "live") return;
    job(entry, "Saving a local copy…", async () => {
      const name = await entry.session.keep();
      entry.stored = true;
      notify(entry, "Saved " + name + " in this browser.");
      await copies();
    });
  };
  element("query").onsubmit = event => {
    event.preventDefault();
    const entry = active;
    const text = element("statement").value;
    const params = element("parameters").value.trim() || "{}";
    job(entry, entry?.input.kind === "live" ? "Requesting an app read…" : "Running with a 30 s timeout…", async () => {
      const sequence = entry.input.sequence;
      if (await entry.reads.beginRun()("query", () => entry.session.runWire(text,params))) entry.querySequence = sequence;
    });
  };
  element("query").onkeydown = event => {
    if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      element("query").requestSubmit();
    }
  };
  element("sources").onkeydown = event => {
    const open = entries.filter(e => e.opened);
    const i = open.findIndex(e => e.button === event.target);
    if (i < 0) return;
    const next = { ArrowRight: (i + 1) % open.length, ArrowLeft: (i + open.length - 1) % open.length,
      Home: 0, End: open.length - 1 }[event.key];
    if (next !== undefined) {
      event.preventDefault();
      activate(open[next], true);
    } else if (event.key === "Delete") {
      event.preventDefault();
      close(open[i]);
    }
  };
  for (const id of ["files", "sources", "query"]) {
    for (const type of ["keydown", "keyup", "paste", "copy", "cut"]) {
      element(id).addEventListener(type, event => event.stopPropagation());
    }
  }
  addEventListener("pagehide", event => {
    if (!event.persisted) pool.close();
  });
}

window.viewer = {
  mount(callback, config) {
    emit = (kind, text) => queueMicrotask(() => callback(kind, text));
    const options = JSON.parse(config);
    statements = options.statements;
    theme = options.theme;
    for (const [name, colour] of Object.entries(options.roles)) {
      document.documentElement.style.setProperty(name, colour);
    }
    element("loading").remove();
    if (embedded) element("refresh").hidden = true;
    fleet = new Fleet({ pool, entries, nextLabel, add, close, copies, refresh,
      draft:entry => entry === active ? {
        statement:element("statement").value, parameters:element("parameters").value,
      } : entry,
      graph(entry, inspect) {
      activate(entry, true);
      if (inspect) emit("inspect", JSON.stringify(inspect));
      else emit("overview", JSON.stringify(entry.session.source));
    } });
    listen();
    copies();
    mounted.resolve();
  },
  receive(entry, text) {
    if (!entries.includes(entry)) return;
    const body = JSON.parse(text);
    if (entry !== active) {
      if (body.t === "ready") entry.ready = text;
      return;
    }
    emit("bridge", JSON.stringify({ source: entry.session.source, body }));
  },
  send(source, json) {
    const { id, generation } = JSON.parse(source);
    const entry = entries.find(e => e.session?.source.id === id && e.session.source.generation === generation);
    if (!entry?.frame) return;
    try {
      entry.frame.contentWindow.nvlBridge.receive(JSON.parse(json));
    } catch (error) {
      notify(entry, "Graph error. " + error.message);
    }
  },
  place(id, left, top, width, height) {
    const host = element(id);
    host.hidden = width <= 0 || height <= 0;
    if (id === "viz") cancelAnimationFrame(pendingSize);
    if (host.hidden) return;
    host.style.left = left + "px";
    host.style.top = top + "px";
    const resize = () => {
      host.style.width = width + "px";
      host.style.height = height + "px";
    };
    // GPUI may be painting inside the parent ResizeObserver. Changing
    // a child frame's dimensions there prevents its own observers from
    // running in the same layout pass. Apply only the latest size next frame.
    if (id === "viz" && host.style.width) pendingSize = requestAnimationFrame(resize);
    else resize();
  },
  announce(text) {
    const output = element("status");
    if (output.textContent !== text) output.textContent = text;
  },
};

init().catch(error => {
  mounted.reject(error);
  element("loading").textContent = "Unable to start Relatitor. " + error.message;
});

// A top-level viewer has no global listener. A mounted viewer only accepts
// one port, from its same-origin parent, after its model has initialized.
if (embedded && window.parent !== window) {
  const tell = state => parent.postMessage(state,location.origin);
  ready.then(async () => {
    const { receivePort } = await import("./protocol.js");
    const cancel = receivePort(parent,location.origin,connection => {
      acceptLive(connection).then(() => tell("relatitor-attached-v1"),
        () => tell("relatitor-unavailable-v1"));
    });
    addEventListener("pagehide",cancel,{once:true});
    tell("relatitor-awaiting-v1");
  }).catch(() => tell("relatitor-unavailable-v1"));
}
