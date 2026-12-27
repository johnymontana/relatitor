// One consented connection per viewer. Registrations are listed without
// opening an engine or issuing any read. The app alone owns each database.
import { connect } from "./protocol.js";

const el = id => document.getElementById(id);
const node = (tag, value) => Object.assign(document.createElement(tag),{textContent:value});

export function liveDetails(input) {
  const {remote,origin,app} = input;
  const capabilities = remote.capabilities;
  return [app,origin,"App-owned " + (remote.kind === "memory" ? "memory" : "OPFS"),
    capabilities.join(", "), ...[["safe","Safe mode"],["explain","Explain"],["change","Commit events"],["trace","Tracing"]]
      .filter(([cap]) => !capabilities.includes(cap)).map(([,label]) => label+" unavailable")].join(" · ");
}

// One trailing refresh and one dirty bit per source. Even a continuous
// stream cannot enqueue unbounded reads. There is no polling.
export class AutoRefresh {
  #readyAt = 0;
  #timer;
  #active;
  #dirty = false;
  enabled = false;
  hidden = false;
  constructor(task) { this.task = task; }
  invalidate() { this.#dirty = true; this.#schedule(); }
  enable(value) { this.enabled = value; this.#schedule(); }
  hide(value) { this.hidden = value; this.#schedule(); }

  #schedule() {
    clearTimeout(this.#timer);
    if (!this.enabled || this.hidden) {
      if (this.#active) {
        this.#dirty = true;
        this.#active.abort();
      }
      return;
    }
    if (this.#active || !this.#dirty) return;
    this.#timer = setTimeout(async () => {
      this.#active = new AbortController();
      this.#dirty = false;
      this.#readyAt = Date.now() + 2000;
      try { await this.task(this.#active.signal); }
      finally { this.#active = null; this.#schedule(); }
    }, Math.max(500,this.#readyAt - Date.now()));
  }
}

export class Live extends EventTarget {
  #fleet;
  #connection;
  #inputs = [];

  constructor(fleet) {
    super();
    this.#fleet = fleet;
    document.addEventListener("visibilitychange", () => {
      for (const entry of fleet.host.entries) entry.auto?.hide(document.hidden);
    });
    addEventListener("pagehide", () => this.detach());
  }

  get client() { return this.#connection; }

  async accept({port,ticket}) {
    this.detach();
    const connection = this.#connection = connect(port,ticket);
    connection.subscribe(({type,source,event}) => {
      if (this.#connection !== connection) return;
      if (type === "close") this.detach();
      if (type === "change") this.#change(source,event);
    });
    try {
      const sources = await connection.ready;
      if (this.#connection !== connection) throw Error("Connection expired.");
      this.#inputs = sources.map(remote => ({
        kind:"live", sequence:0, name:remote.name, remote, app:ticket.app, origin:ticket.origin,
      }));
      this.dispatchEvent(new Event("connection"));
      if (!this.#fleet.dialog.open) this.#fleet.dialog.showModal();
      el("browse-tab").click();
      this.#fleet.changed();
      const review = el("live-review");
      (review.querySelector("input:enabled") ?? review.querySelector("button:enabled"))?.focus();
    } catch (error) {
      if (this.#connection === connection) this.detach();
      throw error;
    }
  }

  detach() {
    const previous = this.#connection;
    if (!previous) return;
    this.#connection = null;
    this.#inputs = [];
    previous.close();
    this.dispatchEvent(new Event("connection"));
    const host = this.#fleet.host;
    for (const entry of [...host.entries]) {
      if (entry.input.kind === "live") host.close(entry);
    }
    el("live-review").hidden = false;
    el("live-review").replaceChildren(node("span","App disconnected. Authorize a new connection to inspect it again."));
    this.#fleet.changed();
  }

  #change(source,event) {
    const input = this.#inputs.find(i => i.remote === source);
    if (!input || input.reset || input.sequence >= event.sequence) return;
    if (event.kind === "unknown") input.warning = "Unknown freshness";
    if (event.sequence !== input.sequence + 1) input.warning = "Event gap · Unknown freshness";
    input.sequence = event.sequence;
    input.bookmark = event.bookmark;
    input.reset = event.kind === "reset";
    const entry = this.#fleet.host.entries.find(e => e.input === input);
    if (input.reset) {
      if (entry) this.#fleet.host.close(entry);
      else this.review();
      return;
    }
    if (!entry?.opened) return;
    this.#fleet.invalidate(entry);
    this.badge(entry);
    entry.auto.invalidate();
  }

  track(entry) {
    entry.badge = node("small","");
    entry.badge.setAttribute("role","status");
    entry.item.insertBefore(entry.badge,entry.item.lastChild);
    entry.auto = new AutoRefresh(async signal => {
      if (entry.busy) return entry.auto.invalidate();
      if (!entry.opened || !this.#inputs.includes(entry.input)) return;
      await this.#fleet.host.refresh(entry,signal);
      if (!signal.aborted && this.#fleet.host.entries.includes(entry)) this.#fleet.updated(entry);
    });
    entry.auto.hide(document.hidden);
    this.badge(entry);
  }

  badge(entry) {
    const {input} = entry;
    if (!entry.badge) return;
    const {sequence,bookmark,warning} = input;
    const tracked = input.remote.capabilities.includes("change");
    const stale = [];
    if (entry.sampleSequence !== sequence) stale.push("overview and inspector");
    if (entry.factsSequence !== sequence) stale.push("catalog");
    if (entry.querySequence != null && entry.querySequence !== sequence) stale.push("query");
    const state = tracked ? "Change " + sequence : "Updates untracked";
    entry.badge.textContent = [state,warning,stale.length && "Stale " + stale.join(", ")].filter(Boolean).join(" · ");
    entry.coverage = [entry.badge.textContent,bookmark,
      tracked ? "Only SDK commits observed. External updates untracked." : "Refresh manually."].filter(Boolean).join(" · ");
    if (entry.observation) entry.observation.textContent = entry.coverage;
    if (entry.summary) entry.summary.textContent = entry.badge.textContent;
  }

  // Never send registration or ticket details to Rust or snapshot workers.
  // A new local Source is allocated even when a label or remote ID recurs.
  open(input) {
    if (!this.#inputs.includes(input)) throw Error("Registration expired.");
    const client = this.#connection;
    return this.#fleet.host.pool.borrow(input.name, async (statement,parameters,options) => {
      if (this.#connection !== client) throw Error("Disconnected.");
      const sequence = input.sequence;
      try {
        const data = await client.read(input.remote,statement,parameters,options);
        if (this.#connection !== client) throw Error("Disconnected.");
        if (sequence !== input.sequence) throw Error("Stale response. Refresh to see the new data.");
        return data;
      } catch (error) {
        if (error.code === "busy") {
          throw Object.assign(Error("App busy. Finish the transaction and refresh."),{code:"busy"});
        }
        throw error;
      }
    });
  }

  review() {
    if (!this.#connection) return;
    const host = this.#fleet.host;
    const panel = el("live-review");
    const boxes = this.#inputs.map(input => {
      const box = document.createElement("input");
      box.type = "checkbox";
      box.setAttribute("aria-label","Attach "+input.name);
      box.disabled = input.reset || host.entries.some(e => e.input === input);
      box.checked = !box.disabled && !!input.checked;
      return box;
    });
    const attach = node("button","Attach selected");
    const selected = () => this.#inputs.filter((_,i) => boxes[i].checked && !boxes[i].disabled);
    attach.disabled = !selected().length;
    attach.onclick = () => {
      for (const input of selected()) input.checked = false;
      host.add(selected());
      this.#fleet.changed();
      el("filter").focus();
    };
    const disconnect = node("button","Detach app");
    disconnect.onclick = () => { this.detach(); el("filter").focus(); };
    panel.hidden = false;
    panel.replaceChildren(node("strong","Review app access · Read-only · Independent observations"),attach,disconnect);
    this.#inputs.forEach((input,i) => {
      const label = node("label","");
      const box = boxes[i];
      box.onchange = () => {
        input.checked = box.checked;
        attach.disabled = !selected().length;
      };
      label.append(box,node("strong",input.name),node("small",input.reset ? "App reset · Reconnect to review the new data." : liveDetails(input)));
      panel.append(label);
    });
  }
}
