import { Timeline } from "./timeline.js";
import { Live, liveDetails } from "./live.js";
import { Schema } from "./schema.js";
import { QueryEditor } from "./query-across.js";
import { Contents } from "./contents.js";
import { Catalog } from "./catalog.js";

const el = id => document.getElementById(id);
function text(tag, value) {
  const item = document.createElement(tag);
  item.textContent = value;
  return item;
}
function action(label, task) {
  const button = text("button", label);
  button.type = "button";
  button.onclick = task;
  return button;
}
function kind(input) {
  if (input.kind === "live") return "Live · App-owned " + (input.remote.kind === "opfs" ? "OPFS" : "memory");
  return input.kind === "opfs" ? "OPFS" : input.kind === "copy" ? "Saved copy" : "File";
}
function matches(a, b) {
  return a.kind && a.kind === b.kind && a.name === b.name &&
    a.lastModified === b.lastModified && a.size === b.size && a.error === b.error;
}
function rows(wire) {
  return JSON.parse(wire, (_, value, ctx) => {
    if (Number.isInteger(value) && !Number.isSafeInteger(value)) {
      if (!ctx?.source) throw Error("Update the browser for exact IDs.");
      if (/^-?\d+$/.test(ctx.source)) return BigInt(ctx.source);
    }
    return value;
  }).rows;
}

const facts = {
  labels: "Node labels", types: "Relationship types", nodeProperties: "Node properties",
  relationshipProperties: "Relationship properties", indexes: "Indexes", constraints: "Constraints",
};

function summary(entry) {
  const data = entry.facts;
  if (!data) return entry.opened ? "Reading catalog…" : entry.input.error || entry.status?.textContent || "Available to open";
  const count = fact => (fact.value ?? "Unknown") + (fact.coverage === "exact" ? "" : " (" + fact.coverage + ")");
  const when = new Date(data.nodes.observedAt).toLocaleTimeString();
  return count(data.nodes) + " nodes · " + count(data.relationships) + " relationships · " + when;
}

export class Fleet {
  #listed = [];
  #checked = new Set();
  #preview;
  #request;

  #tabs = new Map();
  tab(name, activate) {
    this.#tabs.set(name, activate);
    el(name + "-tab").onclick = () => {
      this.dialog.dispatchEvent(new Event("fleet-tab"));
      for (const id of this.#tabs.keys()) {
        el(id).hidden = id !== name;
        el(id + "-tab").setAttribute("aria-pressed", String(id === name));
      }
      activate();
    };
  }

  constructor(host) {
    this.host = host;
    this.dialog = el("workbench");
    this.tab("browse", () => el("filter").focus());
    this.live = new Live(this);
    this.editor = new QueryEditor(this);
    this.timeline = new Timeline(this);
    this.schema = new Schema(this);
    this.contents = new Contents(this);
    el("fleet").onclick = () => {
      this.dialog.showModal();
      this.changed();
    };
    el("back").onclick = () => this.dialog.close();
    el("filter").oninput = () => this.changed();
    el("select").onclick = () => {
      for (const entry of this.visible()) if (entry.opened) this.#checked.add(entry);
      this.changed();
    };
    el("clear").onclick = () => { this.#checked.clear(); this.changed(); };
    el("refresh").onclick = async () => {
      await host.copies();
      el("refresh").focus();
    };
    for (const type of ["keydown","keyup","copy","cut","paste","drop"]) {
      this.dialog.addEventListener(type, event => event.stopPropagation());
    }
  }

  list(inputs, error = "") {
    el("storage-error").textContent = error;
    const previous = this.#listed;
    this.#listed = inputs.map(input => {
      const old = previous.find(entry => matches(entry.input, input));
      return { input, label: old?.label ?? this.host.nextLabel(input.name) };
    });
    for (const entry of this.host.entries) {
      if (entry.input.kind && entry.input.kind !== "live" && !inputs.some(input => matches(entry.input, input))) {
        this.#checked.delete(entry);
        entry.changed = true;
      }
    }
    this.changed();
  }

  label(input) {
    const label = this.#listed.find(item => item.input === input)?.label;
    if (!this.host.entries.some(entry => entry.label === label)) return label;
  }

  added(entry) {
    if (this.#preview?.input === entry.input) this.#preview = entry;
  }

  remove(entry) {
    this.#checked.delete(entry);
    entry.auto?.enable(false);
    entry.catalog?.close();
    if (entry.input.kind === "live") {
      this.#request = null;
      if (entry === this.#preview) this.#preview = null;
      // Purge even while the dialog is hidden.
      el("preview").replaceChildren();
      el("roster").replaceChildren();
      if (entry.session) {
        this.editor.revoke(entry.session.source);
        this.schema.revoke(entry.session.source);
      }
      entry.statement = entry.parameters = entry.facts = entry.sample = null;
    }
    this.changed();
  }

  async observe(entry,signal) {
    const catalog = entry.catalog ??= new Catalog(entry.session);
    const sequence = entry.input.sequence;
    const current = () => this.host.entries.includes(entry) && entry.input.sequence === sequence && !signal?.aborted;
    const result = await catalog.refresh({signal,current,background:!!signal});
    if (!current()) throw Error("Catalog changed during refresh.");
    entry.facts = result;
    entry.factsSequence = sequence;
    this.live.badge(entry);
  }

  invalidate(entry) {
    if (entry.facts) {
      for (const fact of Object.values(entry.facts)) if (fact.coverage) fact.coverage = "stale";
    }
    const {source} = entry.session;
    this.editor.invalidate(source);
    this.schema.invalidate(source);
    this.contents.invalidate(source);
    if (this.#preview === entry) this.#request = null;
  }

  updated(entry) {
    if (entry.count) entry.count.textContent = summary(entry);
    if (this.#preview === entry && this.dialog.open) {
      const focus = entry.switch === document.activeElement;
      this.preview();
      if (focus) entry.switch?.focus();
    }
  }

  visible() {
    const filter = el("filter").value.trim().toLowerCase();
    const { entries } = this.host;
    const unopened = this.#listed.filter(item => !entries.some(entry => matches(entry.input, item.input)));
    return [...entries, ...unopened].filter(item =>
      (item.label + " " + kind(item.input)).toLowerCase().includes(filter));
  }

  targets() {
    return Object.freeze(this.host.entries.filter(e => this.#checked.has(e) && e.opened)
      .map(e => Object.freeze({ label:e.label, source:e.session.source })));
  }

  resolve(source) {
    return this.host.entries.find(e => e.opened && e.session.source.id === source.id &&
      e.session.source.generation === source.generation);
  }

  changed() {
    const visible = this.visible();
    for (const entry of this.#checked) if (!visible.includes(entry)) this.#checked.delete(entry);
    this.review();
    this.live.review();
    if (!this.dialog.open) return;
    if (!visible.includes(this.#preview)) this.#preview = visible[0];
    const roster = el("roster");
    const focus = roster.contains(document.activeElement) ? document.activeElement.getAttribute("aria-label") : null;
    roster.replaceChildren();
    if (!visible.length) roster.append(text("p", "No matches. Open a local .rl file or refresh storage."));
    for (const entry of visible) {
      const row = document.createElement("div");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.disabled = !entry.opened;
      box.checked = this.#checked.has(entry);
      box.setAttribute("aria-label", "Select " + entry.label);
      box.onchange = () => {
        if (box.checked) this.#checked.add(entry);
        else this.#checked.delete(entry);
        this.review();
      };
      const details = action(entry.label, () => {
        this.#preview = entry;
        this.changed();
      });
      details.setAttribute("aria-label", "Preview " + entry.label + " · " + kind(entry.input));
      details.setAttribute("aria-pressed", String(this.#preview === entry));
      details.append(text("small", kind(entry.input) + " · " + (entry.opened ? "Open · Read-only" : "Closed")),
        entry.count = text("small", summary(entry)));
      if (entry.badge) details.append(entry.summary = text("small",entry.badge.textContent));
      row.append(box, details);
      roster.append(row);
      for (const control of [box, details]) if (focus && control.getAttribute("aria-label") === focus) control.focus();
    }
    this.preview();
  }

  review() {
    const selected = this.targets();
    this.editor.review(selected);
    this.schema.review(selected);
    this.contents.review(selected);
    el("review").textContent = selected.length ? "Selected (" + selected.length + ") · " +
      selected.map(item => item.label).join(", ") : "Select open databases to review them here.";
  }

  preview() {
    this.#request = null;
    const panel = el("preview");
    const entry = this.#preview;
    panel.replaceChildren();
    if (!entry) return;
    const {input, label} = entry;
    panel.append(text("h2", label), text("p", kind(input) + " · " + summary(entry)));
    const tools = document.createElement("div");
    tools.className = "tools";
    panel.append(tools);
    if (!entry.item) {
      if (!input.error) tools.append(action("Open", () => { this.host.add([input]); this.changed(); }));
      return;
    }
    if (!entry.opened && !entry.button.disabled) {
      tools.append(action("Retry", () => { entry.button.click(); this.changed(); }));
    }
    tools.append(action("Close", () => { this.host.close(entry); el("filter").focus(); }));
    if (!entry.opened) return;
    if (entry.changed) panel.append(text("p", "Storage changed. This session still shows its original snapshot."));
    tools.prepend(action("View sample graph", () => this.show(entry)));
    if (input.kind === "live") this.liveTools(entry, panel, tools);
    if (!entry.facts) return;
    const refresh = action("Refresh catalog", async () => {
      refresh.disabled = true;
      try { await this.observe(entry); }
      catch (error) { if (panel.contains(refresh)) panel.append(text("p", error.message)); }
      if (panel.contains(refresh)) { this.changed(); el("filter").focus(); }
    });
    tools.append(refresh);
    for (const field of ["nodes","relationships"]) {
      if (entry.facts[field].error) panel.append(text("p", field + " · " + entry.facts[field].error));
    }
    if (entry.sample) {
      const ids = new Set();
      for (const row of rows(entry.sample)) {
        for (const cell of row) if (cell.type === "NODE") ids.add(String(cell.value.id));
      }
      if (ids.size) {
        const options = document.createElement("select");
        options.setAttribute("aria-label", "Sample node in " + label);
        for (const id of ids) options.add(new Option("Node " + id, id));
        const inspector = document.createElement("section");
        inspector.id = "fleet-inspector";
        const inspect = id => this.inspect(entry, id, inspector);
        tools.append(options, action("Inspect", () => inspect(options.value)));
        panel.append(inspector);
      }
    }
    for (const [key, title] of Object.entries(facts)) {
      const fact = entry.facts[key];
      const group = document.createElement("details");
      group.open = key === "labels" || key === "types";
      group.append(text("summary", title + " · " + fact.coverage));
      if (fact.error) group.append(text("p", fact.error));
      if (fact.value?.length === 0) group.append(text("p", "None"));
      for (const row of fact.value ?? []) {
        const detail = row.key != null ? row.owner + " · " + row.key + " · " + row.types.join(", ")
          : row.count != null ? row.name + " · " + row.count : row.name + " · " + row.kind;
        group.append(text("div", detail));
      }
      panel.append(group);
    }
  }

  liveTools(entry, panel, tools) {
    panel.append(text("p",liveDetails(entry.input)),entry.observation = text("p",entry.coverage));
    entry.observation.setAttribute("role","status");
    if (entry.input.remote.capabilities.includes("change")) {
      const box = entry.switch = document.createElement("input");
      box.type = "checkbox";
      box.checked = entry.auto.enabled;
      box.onchange = () => entry.auto.enable(box.checked);
      const label = text("label","Auto-refresh overview and catalog");
      label.prepend(box);
      tools.append(label);
    }
    tools.append(action("Refresh live source", async event => {
      event.target.disabled = true;
      await this.host.refresh(entry);
      this.changed();
      el("filter").focus();
    }));
    if (!entry.input.remote.capabilities.includes("explain")) return;
    const explain = action("Explain query draft", async () => {
      const {statement,parameters} = this.host.draft(entry);
      explain.disabled = true;
      const plan = text("pre","Requesting a new read-only plan…");
      panel.append(plan);
      try {
        const answer = await entry.session.runWire(statement,parameters.trim() || "{}",{explain:true});
        if (panel.contains(plan)) plan.textContent = "New plan · " + new Date().toLocaleString() + "\n" + answer;
      } catch (error) {
        if (panel.contains(plan)) plan.textContent = error.message;
      } finally { explain.disabled = false; }
    });
    tools.append(explain);
  }

  show(entry, inspection) {
    if (this.resolve(entry.session.source) !== entry) return;
    this.dialog.close();
    this.host.graph(entry, inspection);
  }

  async inspect(entry, id, panel) {
    const ticket = this.#request = Symbol();
    const element = {source:entry.session.source, kind:"node", id};
    panel.textContent = "Reading node…";
    try {
      const detail = await entry.catalog.inspect(element);
      const neighbors = await entry.catalog.neighbors(element);
      if (this.#request !== ticket || !panel.isConnected) return;
      const node = rows(detail.rows)[0]?.[0].value;
      if (!node) throw Error("Node unavailable.");
      const links = rows(neighbors.rows);
      panel.replaceChildren(text("h3", node.labels.join(", ") + " · Node " + id));
      for (const [k,v] of Object.entries(node.properties)) {
        panel.append(text("p", k + " · " + JSON.stringify(v.value, (_, x) => typeof x === "bigint" ? x.toString() : x)));
      }
      panel.append(action("Inspect in graph", () => this.show(entry, {element,rows:links.length ? neighbors.rows : detail.rows})));
      panel.append(text("p", "Neighbors · " + links.length + " shown · up to 50"));
      for (const [,r,m] of links) {
        const edge = r.value;
        panel.append(action((String(edge.start) === id ? "→ " : "← ") + edge.relType + " · Node " + m.value.id,
          () => this.inspect(entry, String(m.value.id), panel)));
      }
    } catch (error) {
      if (this.#request === ticket) panel.textContent = error.message;
    }
  }
}
