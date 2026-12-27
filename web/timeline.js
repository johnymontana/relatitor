// One bounded stream per consenting registration. Sequence orders one source,
// never a cross-worker clock. The timeline keeps no second result history.
import { TraceBuffer } from "./sdk-trace.js";
import init, { QueryAcross } from "./dist/engine.js";

const el = id => document.getElementById(id);
const node = (tag,textContent) => Object.assign(document.createElement(tag),{textContent});
const message = value => { el("trace-message").textContent = value; };
const summary = (source,event) => [
  new Date(event.at).toISOString(), source.name+" #"+event.sequence, event.origin,
  event.operation, event.status, event.transaction, event.durationMs+" ms", event.rows+" rows",
].join(" · ");

export class Timeline {
  streams = new Map();
  buttons = new WeakMap();

  constructor(fleet) {
    this.fleet = fleet;
    this.editor = fleet.editor;
    this.filter = el("timeline-source");
    fleet.tab("timeline", () => { this.draw(); this.filter.focus(); });
    fleet.live.addEventListener("connection", () => this.connect(fleet.live.client));
    this.filter.onchange = () => { this.reset(); this.draw(); };
    el("trace-clear").onclick = () => this.control("clear");
    el("trace-pause").onclick = () => this.control(this.stream()?.paused ? "resume" : "pause");
    el("pin-read").onclick = () => this.pin();
    el("capture-after").onclick = () => this.capture();
  }

  reset() {
    this.selected = null;
    el("trace-detail").replaceChildren();
    message("");
  }

  connect(client) {
    this.unsubscribe?.();
    this.reset();
    this.streams.clear();
    this.filter.replaceChildren(new Option("All live sources",""));
    el("timeline-tab").hidden = !client;
    if (!client && !el("timeline").hidden) el("browse-tab").click();
    for (const source of client?.sources ?? []) {
      this.streams.set(source,new TraceBuffer());
      this.filter.add(new Option(source.name,source.id));
    }
    this.draw();
    this.unsubscribe = client?.subscribe(({type,source,event}) => {
      if (type === "trace") {
        const buffer = this.streams.get(source);
        buffer.push(event);
        if (this.selected?.source === source && !buffer.events.includes(this.selected.event)) this.reset();
        // Purge sensitive rows immediately even when the tab is hidden.
        if (!buffer.events.length) this.draw();
      }
      if (this.frame || el("timeline").hidden) return;
      this.frame = requestAnimationFrame(() => { this.frame = null; this.draw(); });
    });
  }

  source() { return [...this.streams.keys()].find(s => s.id === this.filter.value); }
  stream() { return this.streams.get(this.source()); }
  entry(source) {
    return source && this.fleet.host.entries.find(e => e.opened && e.input.remote === source);
  }

  async control(action) {
    const client = this.fleet.live.client;
    try { await client.control(this.source(),action); }
    catch {
      if (client === this.fleet.live.client) message("Control unavailable. Check the app’s trace consent and pause state.");
    }
  }

  draw() {
    const filter = this.source();
    const events = [], coverage = [];
    for (const [source,buffer] of this.streams) {
      if (filter && source !== filter) continue;
      const state = source.capabilities.includes("trace") ? buffer.consent : "unsupported";
      coverage.push(source.name+" · "+state+(buffer.paused ? " · paused" : "")+" · "+buffer.dropped+" dropped");
      for (const event of buffer.events) events.push({source,event});
    }
    el("trace-coverage").textContent = coverage.join(" | ")+
      " — Recent events only. Pauses leave gaps. Times may tie or differ between workers. Use sequence within a source.";
    el("trace-pause").textContent = this.stream()?.paused ? "Resume" : "Pause";
    el("trace-pause").disabled = el("trace-clear").disabled = !filter || this.stream().consent === "off";
    const list = el("trace-events");
    const rows = events.sort((a,b) => b.event.at-a.event.at).map(({source,event}) => {
      let button = this.buttons.get(event);
      if (!button) {
        button = node("button",summary(source,event));
        button.onclick = () => this.select(source,event);
        this.buttons.set(event,button);
      }
      button.setAttribute("aria-pressed",String(this.selected?.event === event));
      return button;
    });
    // Preserve keyboard focus when unrelated events arrive.
    const keep = new Set(rows);
    for (const old of [...list.children]) if (!keep.has(old)) old.remove();
    rows.forEach((row,i) => { if (list.children[i] !== row) list.insertBefore(row,list.children[i] ?? null); });
    this.review();
  }

  select(source,event) {
    this.reset();
    this.selected = {source,event};
    this.draw();
    const detail = el("trace-detail");
    detail.append(node("strong",summary(source,event)),node("pre",[
      event.statement || "Statement withheld by app",
      event.stats && JSON.stringify(event.stats),event.diagnostic,
      event.status !== "ok" && "Raw errors are withheld.",
    ].filter(Boolean).join("\n")));
    const entry = this.entry(source);
    if (!entry || !source.capabilities.includes("explain") || !event.readOnly ||
        !event.statement || event.statement.length >= 4096 || event.status !== "ok") {
      detail.append(node("p","New plan unavailable. Attach an Explain-capable source and select a complete, visible read."));
    } else {
      const label = node("label","Original parameters unavailable. Review the statement and supply JSON parameters.");
      const parameters = node("textarea","{}");
      label.append(parameters);
      const explain = node("button","Explain read");
      const plan = node("pre","");
      plan.setAttribute("role","status");
      explain.onclick = async () => {
        explain.disabled = true;
        try {
          await init();
          if (!detail.contains(explain)) return;
          const query = new QueryAcross(JSON.stringify([{source:entry.session.source,label:entry.label}]),
            event.statement,parameters.value);
          let wire;
          try { wire = query.wire(); } finally { query.free(); }
          const answer = await entry.session.runWire(event.statement,wire,{explain:true});
          plan.textContent = "New read-only plan · "+new Date().toISOString()+"\n"+answer;
        } catch { plan.textContent = "No plan. Check required parameter values and source availability."; }
        finally { explain.disabled = false; }
      };
      detail.append(label,explain,plan);
    }
    detail.focus();
  }

  previous(entry) {
    const base = this.editor.difference.slots[0];
    if (entry && base && this.fleet.resolve(base.source) === entry) return base;
  }

  latest(entry,result) {
    return entry && result?.targets.find(t => t.live && t.status === "done" && !t.stale &&
      this.fleet.resolve(t.source) === entry && t.sequence === entry.input.sequence);
  }

  review() {
    const entry = this.entry(this.source());
    const base = this.previous(entry);
    const current = this.editor.current();
    const latest = this.latest(entry,current);
    el("pin-read").disabled = !latest;
    el("capture-after").disabled = !base || this.capturing;
    el("pin-info").textContent = [
      base ? "Pinned · "+base.at+" · sequence "+base.sequence+"\nCapture again runs this new read with the same inputs:\n"+
        base.statement+"\n"+base.parameters : "No earlier snapshot. Select an attached source and pin a Query across read.",
      latest ? "Selected read · "+current.at+" · sequence "+latest.sequence+"\n"+current.statement : "",
    ].filter(Boolean).join("\n");
  }

  pin() {
    const result = this.editor.current();
    const target = this.latest(this.entry(this.source()),result);
    const diff = this.editor.difference;
    if (!target || !diff.capture(0,result,target)) return message("Run a fresh, smaller read first.");
    diff.set(1,null);
    this.review();
    message("Baseline pinned. Capture again replaces the comparison candidate.");
  }

  async capture() {
    const entry = this.entry(this.source());
    const base = this.previous(entry);
    if (!base || this.capturing) return;
    this.capturing = true;
    this.review();
    const result = await this.editor.execute([{source:entry.session.source,label:entry.label}],base.statement,base.parameters);
    this.capturing = false;
    this.review();
    if (this.entry(this.source()) !== entry || this.previous(entry) !== base) return;
    const target = this.latest(entry,result);
    const diff = this.editor.difference;
    if (!target || !diff.capture(1,result,target)) return message("Capture unavailable. Check Query across and retry with a stable source.");
    diff.open();
  }
}
