import { Difference } from "./diff.js";
// The shared runner owns validation, ordering, alignment and worker scheduling.
// This view only owns drafts, observation history and explicit presentation.
import { LinkedGraphs } from "./linked.js";
import { startAcross, stringifyWire } from "./across.js";

const el = id => document.getElementById(id);
function text(tag, value) {
  const node = document.createElement(tag);
  node.textContent = value;
  return node;
}
function button(title, click) {
  const node = text("button", title);
  node.onclick = click;
  return node;
}

function cellText(cell) {
  const v = cell.value;
  switch (cell.type) {
    case "NULL": return "null";
    case "NODE": {
      const name = v.properties.name ?? v.properties.title;
      const caption = name?.type === "STRING" ? " · " + name.value : "";
      return v.labels.join(" · ") + " #" + v.id + caption;
    }
    case "RELATIONSHIP": return v.start + " → " + v.end + " · " + v.relType + " #" + v.id;
    case "PATH": return v.nodes.map(n => "#" + n.id).join(" — ");
    case "STRING": return v;
    default: return stringifyWire(v);
  }
}

function description(target) {
  const count = target.status !== "done" ? target.message :
    target.shown + " of " + target.total + " rows" + (target.truncated ? " · truncated" : "");
  return target.label + " · " + count + " · " + target.elapsedMs + " ms";
}

// Only materialized rows in expanded groups are eligible. Omit the query,
// parameters, error payloads, handles and renderer state from both formats.
export function exported(observation, shown) {
  const targets = observation.targets.map(target => {
    const {source,label,status,elapsedMs,total,truncated} = target;
    const rows = target.rows.slice(0, shown(target));
    return {source,label,status,elapsedMs,total,truncated,shown:rows.length,rows};
  });
  const partial = observation.partial || targets.some(t => t.status !== "done" || t.total !== t.shown);
  return {observedAt:observation.at,partial,columns:observation.columns,targets};
}

export function csv(report) {
  const header = ["source","id","generation","status","observedAt","elapsedMs","shown","total","partial","truncated",
    ...report.columns.map(name => "value." + name)];
  const lines = [header];
  for (const target of report.targets) {
    const {label,source,status,elapsedMs,shown,total,truncated} = target;
    const meta = [label,source.id,source.generation,status,report.observedAt,elapsedMs,shown,total,report.partial,truncated];
    if (!shown) lines.push([...meta, ...report.columns.map(() => "")]);
    for (const row of target.rows) lines.push([...meta, ...row.map(cell => stringifyWire(cell))]);
  }
  // Data cells are typed JSON objects, including STRING values beginning with '='.
  return lines.map(line => line.map(value => '"' + String(value ?? "").replaceAll('"','""') + '"').join(",")).join("\r\n");
}

function download(type, body) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([body], {type:type === "csv" ? "text/csv" : "application/json"}));
  link.download = "relatitor-results." + type;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

export class QueryEditor {
  #history = [];
  #groups = new Map();
  #busy = false;
  #run;
  #reviewed = [];
  #inspect;

  constructor(fleet) {
    this.fleet = fleet;
    const tab = across => {
      this.#inspect = null;
      el("across").hidden = !across;
      el("browse").hidden = across;
      el("across-tab").setAttribute("aria-pressed",String(across));
      el("browse-tab").setAttribute("aria-pressed",String(!across));
      this.review(fleet.targets());
      el(across ? "across-statement" : "filter").focus();
    };
    fleet.dialog.addEventListener("close", () => { this.#inspect = null; });
    el("browse-tab").onclick = () => tab(false);
    el("across-tab").onclick = () => tab(true);
    el("across-editor").onsubmit = event => {
      event.preventDefault();
      this.execute(this.#reviewed, el("across-statement").value, el("across-params").value);
    };
    el("across-editor").onkeydown = event => {
      if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
        event.preventDefault();
        if (!el("across-run").disabled) el("across-editor").requestSubmit();
      }
    };
    this.linked = new LinkedGraphs(this);
    this.difference = new Difference(this);
    el("compare-captures").onclick = () => this.difference.open();
    el("compare-graphs").onclick = () => this.linked.open(this.current());
    el("stop").onclick = () => this.#run?.stop();
    el("observation").onchange = () => {
      this.message(this.current().targets.map(description).join(" | "));
      this.draw();
    };
    el("view-mode").onchange = () => this.draw();
    el("retry").onclick = () => {
      const previous = this.current();
      const failed = previous.targets.filter(t => this.#groups.get(t)?.retry?.checked);
      if (!failed.length) return this.message("Check failures to retry against the original sessions.");
      this.execute(failed, previous.statement, previous.parameters);
    };
    for (const name of ["copy-rows","csv","json"]) el(name).onclick = async () => {
      try {
        const report = exported(this.current(), target => {
          const group = this.#groups.get(target);
          return group.details && !group.details.open ? 0 : group.shown;
        });
        if (name === "copy-rows") {
          await navigator.clipboard.writeText(stringifyWire(report));
          this.message("Copied shown rows and coverage.");
        } else download(name, name === "csv" ? csv(report) : stringifyWire(report));
      } catch (error) { this.message("Could not export. " + error.message); }
    };
  }

  message(value) { el("progress").textContent = value; }

  review(targets) {
    this.difference.review();
    this.linked.review();
    this.#reviewed = targets;
    el("across-run").disabled = !targets.length || this.#busy;
    el("retry").disabled = this.#busy;
    if (this.#busy) return;
    el("targets").replaceChildren(...targets.map(t =>
      text("span", t.label + (this.fleet.resolve(t.source) ? " · Ready" : " · Unavailable"))));
    if (!targets.length) el("targets").textContent = "Check open sources in Databases first.";
  }

  async execute(targets, statement, parameters) {
    if (this.#busy || !targets.length) return;
    this.#inspect = null;
    this.#busy = true;
    this.review(this.fleet.targets());
    this.message("Validating read…");
    try {
      const run = await startAcross({
        targets, statement, parameters,
        resolve: source => this.fleet.resolve(source)?.session,
        onProgress: report => {
          el("targets").replaceChildren(...report.targets.map(t => text("span", t.label + " · " + t.status)));
          this.message("Running independent reads…");
        },
      });
      this.#run = run;
      el("stop").disabled = false;
      const report = await run.done;
      const at = new Date().toISOString();
      const result = {...report, statement:run.statement, parameters:run.parameters, at};
      // Keep the previous successful observation even after repeated failures.
      const good = this.#history.find(h => h.targets.some(t => t.status === "done"));
      this.#history = [...new Set([result, this.#history[0], good].filter(Boolean))];
      el("observation").replaceChildren(...this.#history.map((h, i) => new Option(
        h.at.slice(11,23) + " UTC · " + (h.targets.some(t => t.status !== "done" || t.truncated)
          ? "Partial" : "Complete"), i)));
      el("observations").hidden = false;
      this.message(report.targets.map(description).join(" | "));
      this.draw();
    } catch (error) {
      this.message(error.message || String(error));
    } finally {
      this.#busy = false;
      this.#run = null;
      el("stop").disabled = true;
      this.review(this.fleet.targets());
    }
  }

  current() { return this.#history[el("observation").selectedIndex]; }

  draw() {
    this.linked.review();
    this.#inspect = null;
    this.#groups.clear();
    const result = this.current();
    const answers = el("answers");
    answers.replaceChildren();
    el("row-detail").hidden = true;
    el("provenance").querySelector("pre").textContent =
      result.statement + "\n" + result.parameters + "\n" + result.targets.map(t => t.label).join(" · ");
    const grouped = el("view-mode").value === "Grouped";
    const stacked = grouped ? null : this.table(answers, result.columns);
    el("retry").hidden = true;
    for (const target of result.targets) {
      const group = {shown:0};
      this.#groups.set(target, group);
      let body = stacked?.createTBody();
      let container = answers;
      if (grouped) {
        container = group.details = document.createElement("details");
        container.open = true;
        container.append(text("summary", description(target)));
        answers.append(container);
        if (target.shown) body = this.table(container, result.columns).createTBody();
      }
      if (!target.shown || (!grouped && target.truncated)) {
        const status = text("div", description(target));
        if (target.status !== "done") {
          const retry = group.retry = document.createElement("input");
          retry.type = "checkbox";
          retry.setAttribute("aria-label", "Retry " + target.label);
          status.prepend(retry);
          el("retry").hidden = false;
        }
        if (grouped) {
          if (group.retry) container.append(status);
        } else {
          const cell = body.insertRow().insertCell();
          cell.colSpan = result.columns.length + 1;
          cell.append(status);
        }
      }
      if (!target.shown) continue;
      // Bound the first paint for wide and long results. In stacked layout
      // each source has a separate tbody so adding rows preserves order.

      const page = () => {
        const end = Math.min(target.shown, group.shown + Math.min(100,Math.ceil(2000 / Math.max(1,result.columns.length))));
        for (; group.shown < end; group.shown++) this.row(body, target, group.shown);
        if (group.shown < target.shown) {
          const more = body.insertRow();
          const cell = more.insertCell();
          cell.colSpan = result.columns.length + 1;
          cell.append(button("Show more · " + target.label + " · " + group.shown + " of " + target.total,
            () => { more.remove(); page(); }));
        }
      };
      page();
    }
  }

  table(parent, columns) {
    const table = document.createElement("table");
    const header = table.createTHead().insertRow();
    for (const name of ["Source", ...columns]) header.append(text("th", name));
    parent.append(table);
    return table;
  }

  row(body, target, index) {
    const values = target.rows[index];
    const row = body.insertRow();
    const detail = button(target.label, () => {
      const panel = el("row-detail");
      panel.hidden = false;
      panel.replaceChildren(button("Close row", () => { panel.hidden = true; detail.focus(); }),
        text("strong", target.label + " · Row " + (index + 1)));
      values.forEach((cell, i) => panel.append(text("pre", this.current().columns[i] + " · " + stringifyWire(cell))));
      panel.querySelector("button").focus();
    });
    detail.setAttribute("aria-label", "Inspect row " + (index + 1) + " in " + target.label);
    row.insertCell().append(detail);
    for (const cell of values) {
      const td = row.insertCell();
      const value = cellText(cell);
      if (["NODE","RELATIONSHIP"].includes(cell.type)) {
        const inspect = button(value, () => this.inspect(target, cell));
        const identity = cell.type === "NODE" ? cell.value.labels.join(" · ") + " #" + cell.value.id : value;
        inspect.setAttribute("aria-label","Inspect " + identity + " in " + target.label);
        td.append(inspect);
      } else td.textContent = value;
      td.title = cell.type;
    }
  }

  async inspect(target, cell) {
    const entry = this.fleet.resolve(target.source);
    if (!entry) return this.message("Source closed. This result belongs to the previous session.");
    const request = this.#inspect = Symbol();
    const element = {source:target.source,kind:cell.type.toLowerCase(),id:String(cell.value.id)};
    try {
      let result = await entry.catalog.inspect(element);
      if (element.kind === "node") {
        const nearby = await entry.catalog.neighbors(element);
        if (JSON.parse(nearby.rows).rows.length) result = nearby;
      }
      if (request !== this.#inspect || el("across").hidden || !this.fleet.dialog.open) return;
      if (!JSON.parse(result.rows).rows.length) return this.message("This element is unavailable.");
      this.fleet.show(entry, {element, rows:result.rows});
    } catch (error) {
      if (request === this.#inspect) this.message(error.message);
    }
  }
}
