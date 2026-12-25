// Native File, OPFS and textarea controls sit outside the graph. GPUI owns
// each rectangle. The same unmodified NVL bundle runs on desktop and web.
import init from "./dist/viewer.js";
import { SnapshotPool } from "./pool.js";
import { SnapshotReads } from "./session.js";

const element = id => document.getElementById(id);
const pool = new SnapshotPool();
let session;
let busy = false;
let reads;
let emit;
let statements;

async function copies() {
  try {
    const names = await pool.list();
    element("saved").replaceChildren(...names.map(name => new Option(name, name)));
    element("saved").hidden = element("reopen").hidden = !names.length;
  } catch {
    // OPFS may be disabled. File drops and queries remain available.
    element("saved").hidden = element("reopen").hidden = true;
  }
}

async function job(message, task) {
  if (busy || !emit) return;
  busy = true;
  const controls = document.querySelectorAll("#files button, #files select, #query button, #statement");
  controls.forEach(control => control.disabled = true);
  emit("notice", message);
  try {
    await task();
  } catch (error) {
    emit("notice", error.message);
  } finally {
    controls.forEach(control => control.disabled = false);
    busy = false;
  }
}

function open(input) {
  return job("Opening a read-only snapshot…", async () => {
    const pending = pool.open(input);
    const info = await pending.ready;
    // The worker leaves the previous session in place on a failed open.
    // A successful open always retires old results, even if sampling fails.
    session?.close();
    session = pending;
    reads = new SnapshotReads(session.source, emit);
    emit("open", JSON.stringify({ source: reads.source, body: info }));
    element("statement").value = statements.sample;
    element("keep").hidden = info.stored;
    const run = reads.beginRun();
    for (const [key, statement] of Object.entries(statements)) {
      if (!await run(key, () => session.runWire(statement))) break;
    }
  });
}

function listen() {
  addEventListener("dragover", event => event.preventDefault());
  element("drop").addEventListener("drop", event => {
    event.preventDefault();
    const file = event.dataTransfer.files[0];
    if (file) open(file);
  });
  element("choose").onclick = () => element("file").click();
  element("file").onchange = event => {
    const file = event.target.files[0];
    event.target.value = "";
    if (file) open(file);
  };
  element("reopen").onclick = () => open(element("saved").value);
  element("keep").onclick = () => job("Saving a local copy…", async () => {
    const name = await session.keep();
    element("keep").hidden = true;
    await copies();
    emit("notice", "Saved " + name + " in this browser.");
  });
  element("query").onsubmit = event => {
    event.preventDefault();
    const text = element("statement").value;
    job("Running with a 30 s timeout…", () => reads.beginRun()("query", () => session.runWire(text)));
  };
  element("statement").onkeydown = event => {
    if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      element("query").requestSubmit();
    }
  };
  // Native text editing and browser file controls keep their keys. There
  // are no page-wide plain-key bindings.
  for (const id of ["files", "query"]) {
    for (const type of ["keydown", "keyup", "paste", "copy", "cut"]) {
      element(id).addEventListener(type, event => event.stopPropagation());
    }
  }
  addEventListener("pagehide", event => { if (!event.persisted) pool.close(); });
}

// Rust callbacks are asynchronous to avoid re-entering GPUI while painting.
window.viewer = {
  mount(callback, config) {
    emit = (kind, text) => queueMicrotask(() => callback(kind, text));
    const options = JSON.parse(config);
    statements = options.statements;
    for (const [name, colour] of Object.entries(options.roles)) {
      document.documentElement.style.setProperty(name, colour);
    }
    element("loading").remove();
    listen();
    copies();
    window.__RELATITOR = { theme: options.theme };
    window.ipc = { postMessage(text) {
      const body = JSON.parse(text);
      if (body.t === "ready") emit("ready", text);
      else if (reads) emit("bridge", JSON.stringify({ source: reads.source, body }));
    } };
    const script = document.createElement("script");
    script.src = "./dist/nvl-bundle.js";
    script.onerror = () => emit("notice", "The graph bundle could not load. Reload this page.");
    document.head.append(script);
  },
  send(json) {
    try {
      window.nvlBridge.receive(JSON.parse(json));
    } catch (error) {
      emit("notice", "Graph error. " + error.message);
    }
  },
  place(id, left, top, width, height) {
    const host = element(id);
    host.hidden = width <= 0 || height <= 0;
    if (!host.hidden) {
      for (const [key, value] of Object.entries({ left, top, width, height })) {
        host.style[key] = value + "px";
      }
    }
  },
  announce(text) {
    const output = element("status");
    if (output.textContent !== text) output.textContent = text;
  },
};

init().catch(error => {
  element("loading").textContent = "Unable to start Relatitor. " + error.message;
});
