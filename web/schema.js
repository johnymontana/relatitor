import { schema_matrix } from "./dist/viewer.js";
import { Catalog } from "./catalog.js";

const el = id => document.getElementById("schema-" + id);
const node = (tag, text) => Object.assign(document.createElement(tag), {textContent:text});
const date = fact => new Date(fact.observedAt).toLocaleString();

export class Schema {
  columns = [];
  reference;
  busy = false;
  constructor(fleet) {
    this.fleet = fleet;
    fleet.tab("schema", () => {
      this.review(fleet.targets());
      (el("use").disabled ? el("pick") : el("use")).focus();
    });
    el("use").onclick = () => {
      this.replace(fleet.targets().map(t => ({...t, data:fleet.resolve(t.source).facts})));
      this.render();
    };
    el("pick").onclick = () => el("files").click();
    el("files").onchange = event => {
      const files = [...event.target.files];
      event.target.value = "";
      if (files.length < 2 || files.length > 8) {
        el("message").textContent = "Choose two to eight .rl files.";
        return;
      }
      this.replace(files.map((file,i) => ({file,label:String.fromCharCode(65+i) + " · " + file.name})));
      this.read(this.columns);
    };
    el("reset").onclick = () => { this.replace([]); this.render(); };
    el("refresh").onclick = () => this.read(this.columns);
    el("reference").onchange = event => {
      this.reference = Number(event.target.value);
      this.render();
    };
    this.render();
  }

  replace(columns) {
    for (const c of this.columns) c.handle?.close();
    this.columns = columns;
    this.reference = undefined;
    this.busy = false;
  }

  invalidate(source) {
    const column = this.columns.find(c => c.source === source);
    if (!column?.data || column.stale) return;
    column.stale = true;
    for (const fact of Object.values(column.data)) if (fact.coverage) fact.coverage = "stale";
    this.render();
  }

  revoke(source) {
    if (this.columns.some(c => c.source === source)) {
      this.replace([]);
      this.render();
    }
  }

  review(selected) {
    el("use").disabled = selected.length < 2;
    let changed = false;
    for (const c of this.columns) {
      if (c.file || c.closed) continue;
      const entry = this.fleet.resolve(c.source);
      if (!entry || entry.changed) {
        c.closed = changed = true;
        c.error = "Source closed or replaced. Compare a new selection.";
        c.data = null;
      }
    }
    if (changed) this.render();
  }

  // Sequential file reads allow eight columns within the resident cap.
  // Compare only completed observations, never reuse a former incarnation.
  async read(targets) {
    const run = this.columns;
    this.busy = true;
    this.render();
    for (const c of targets) {
      if (c.closed) continue;
      let reader;
      try {
        if (c.file) {
          c.handle = this.fleet.host.pool.open(c.file);
          await c.handle.ready;
          reader = new Catalog(c.handle);
          c.data = await reader.refresh();
        } else {
          const entry = this.fleet.resolve(c.source);
          await this.fleet.observe(entry);
          if (!c.closed) { c.stale = false; c.data = entry.facts; }
        }
        if (!c.closed) c.error = "";
      } catch (error) {
        if (!c.closed) {
          c.error = error.message || String(error);
          c.data = null;
        }
      } finally {
        reader?.close();
        c.handle?.close();
        c.handle = null;
      }
      if (run !== this.columns) return;
      this.render();
    }
    this.busy = false;
    this.render();
  }

  render() {
    const columns = this.columns;
    el("refresh").disabled = !columns.length || this.busy;
    el("reset").disabled = !columns.length;
    const grid = el("grid"), detail = el("detail"), reference = el("reference");
    grid.replaceChildren();
    detail.replaceChildren();
    reference.replaceChildren();
    reference.disabled = true;
    el("message").textContent = !columns.length ?
      "Check two or more open databases, or compare two to eight files using one free worker slot." :
      this.busy ? "Refreshing… Previous observations keep their original dates." :
      "Use arrow keys to inspect cells. Differences require exact coverage on both sides.";
    if (!columns.length) return;
    let matrix;
    try {
      matrix = JSON.parse(schema_matrix(JSON.stringify(columns.map(c => c.data)),this.reference));
    } catch (error) {
      el("message").textContent = String(error);
      return;
    }
    const table = document.createElement("table");
    table.setAttribute("aria-label","Schema comparison");
    const header = table.createTHead().insertRow();
    header.append(node("th","Catalog"));
    columns.forEach((c,i) => {
      const base = i === matrix.reference;
      const th = node("th", c.label + (base ? " · Reference" : ""));
      if (matrix.readable[i]) {
        reference.disabled = false;
        reference.add(new Option(c.label,String(i),false,base));
      }
      const status = c.error || (c.data ? date(c.data.nodes) : "Waiting…");
      th.append(node("div",status));
      const retry = node("button","Retry");
      retry.setAttribute("aria-label","Retry " + c.label);
      retry.disabled = this.busy || c.closed;
      retry.onclick = async () => {
        await this.read([c]);
        if (columns === this.columns) grid.querySelectorAll("thead button")[i]?.focus();
      };
      th.append(retry);
      header.append(th);
    });
    const body = table.createTBody();
    let current;
    matrix.rows.forEach(({field,title,cells},r) => {
      const row = body.insertRow();
      row.append(node("th",title));
      cells.forEach(({value,difference},i) => {
        const c = columns[i], fact = c.data?.[field];
        const caption = [value,difference,fact && fact.coverage !== "exact" && fact.coverage].filter(Boolean).join(" · ");
        const button = node("button",caption);
        button.setAttribute("aria-label",[title,c.label,caption].join(" · "));
        if (difference) button.className = "delta";
        button.tabIndex = r || i ? -1 : 0;
        current ??= button;
        button.onclick = button.onfocus = () => {
          current.tabIndex = -1;
          current = button;
          button.tabIndex = 0;
          detail.replaceChildren(node("strong",title + " · " + c.label + " · " + caption),
            node("div",fact ? [fact.coverage,date(fact),fact.error].filter(Boolean).join(" · ") : c.error || "Unknown"),
            node("pre",matrix.statements[field]));
        };
        button.onkeydown = event => {
          const move = {ArrowUp:[-1,0],ArrowDown:[1,0],ArrowLeft:[0,-1],ArrowRight:[0,1]}[event.key];
          if (!move) return;
          event.preventDefault();
          body.rows[r+move[0]]?.cells[i+1+move[1]]?.querySelector("button")?.focus();
        };
        row.insertCell().append(button);
      });
    });
    grid.append(table);
  }
}
