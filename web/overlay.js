// A projection borrows one immutable pair. All geometry, membership and
// matching decisions come from Rust. No read is issued from this view.
import { Overlay } from "./dist/viewer.js";
import { CompareSurface } from "./compare-surface.js";
import { parseWire, stringifyWire } from "./across.js";

const sides = ["baseline","candidate"];
const el = (tag, text = "", css = "") => Object.assign(document.createElement(tag),
  {textContent:text,className:css});
function button(title, click) {
  return Object.assign(el("button",title), {type:"button",onclick:click});
}

export class ProjectionView {
  constructor({host,input,current,visit,diff = false}) {
    this.current = current;
    this.visit = visit;
    this.diff = diff;
    this.source = diff ? Overlay.difference(stringifyWire(input)) : new Overlay(stringifyWire(input));
    this.report = parseWire(this.source.report());
    const tools = el("div","","tools");
    this.visible = sides.map((side,i) => {
      const box = Object.assign(el("input"), {type:"checkbox",checked:true});
      const label = el("label");
      label.append(box, (i ? "Right · " : "Left · ") + this.report[side].label);
      box.onchange = () => this.draw();
      tools.append(label);
      return box;
    });
    if (diff) {
      this.filter = el("select");
      this.filter.setAttribute("aria-label","Change filter");
      this.filter.add(new Option("All changes and unchanged",""));
      for (const name of ["Added","Removed","Changed","Unchanged","Ambiguous","Unknown"]) {
        this.filter.add(new Option(name,name.toLowerCase()));
      }
      this.filter.onchange = () => this.draw();
      tools.append(this.filter);
    }
    tools.append(button(diff ? "Fit difference" : "Fit overlay", () => this.surface?.fit()));
    const complete = sides.every(side => this.report[side].complete);
    this.status = el("div");
    this.status.setAttribute("role","status");
    this.host = el("div","","comparison-host");
    this.list = el("div","","graph-table");
    this.detail = el("section","","evidence");
    this.root = el("section","","graph-pane projection");
    this.root.append(tools, el("span", (complete ? "Returned rows" : "Partial results · unobserved items are unknown") +
      " · Shared means one match on each side. Left and right mark original sources. Unresolved items stay separate."),
      this.status, this.host, this.list, this.detail);
    if (diff) {
      this.root.prepend(el("div",JSON.parse(this.source.warnings()).join(" "),"warnings"));
    }
    host.append(this.root);
    this.draw();
  }

  clear() {
    this.surface?.close();
    this.surface = null;
    this.graph?.free();
    this.graph = null;
    this.list.replaceChildren();
    this.detail.replaceChildren();
    this.host.hidden = this.list.hidden = true;
    this.chosen = null;
  }

  close() {
    this.clear();
    this.source.free();
    this.root.remove();
  }

  draw() {
    this.clear();
    if (!this.current()) return;
    try {
      this.graph = this.source.show(...this.visible.map(box => box.checked),this.filter?.value || undefined);
      const items = JSON.parse(this.source.items());
      if (!items.length) {
        this.status.textContent = this.filter?.value ? "No visible items with this status." : "Nothing visible. Show a source or include nodes in the query.";
        return;
      }
      this.host.hidden = this.list.hidden = false;
      const nodes = items.filter(i => i.kind === "node");
      const captions = new Map(nodes.map(n => [n.id,n.caption]));
      const edges = items.length - nodes.length;
      const count = nodes.length + (nodes.length === 1 ? " node" : " nodes") +
        " · " + edges + (edges === 1 ? " relationship" : " relationships");
      this.status.textContent = "Drawing…";
      const table = el("table");
      table.setAttribute("aria-label","Projected elements");
      const header = table.createTHead().insertRow();
      for (const name of ["Element","Match and origin","Direction"]) header.append(el("th",name));
      const body = table.createTBody(), buttons = new Map();
      this.list.append(table);
      for (const item of items) {
        const row = body.insertRow();
        row.insertCell().textContent = item.kind;
        const select = button(item.caption, () => {
          this.surface.select({kind:item.kind,id:item.id});
          this.inspect(item,select);
        });
        select.setAttribute("aria-pressed","false");
        select.onkeydown = e => {
          const next = e.key === "ArrowDown" ? row.nextElementSibling :
            e.key === "ArrowUp" ? row.previousElementSibling : null;
          if (next) {
            e.preventDefault();
            next.querySelector("button").focus();
          }
        };
        row.insertCell().append(select);
        row.insertCell().textContent = item.endpoints?.map(id => captions.get(id)).join(" → ") ?? "";
        buttons.set(item.id,{item,select});
      }
      this.surface = new CompareSurface({
        host:this.host, graph:this.graph, label:this.diff ? "Differences" : "Overlay", current:this.current,
        onSelect:target => {
          const found = buttons.get(target?.id);
          this.inspect(found?.item,found?.select);
        },
        onError:error => { this.status.textContent = error; },
        onRender:event => { this.status.textContent = count + (event.nonBlank ? "" : " · Try Fit overlay."); },
      });
    } catch (error) {
      this.clear();
      this.status.textContent = String(error);
    }
  }

  inspect(item,select) {
    this.chosen?.setAttribute("aria-pressed","false");
    this.chosen = select;
    this.detail.replaceChildren();
    if (!item) return;
    select.setAttribute("aria-pressed","true");
    this.list.scrollTop = select.offsetTop - this.list.clientHeight/2;
    const group = this.report[item.kind === "node" ? "nodes" : "relationships"][item.group];
    this.detail.append(el("h2",item.caption), el("p",group.reason));
    if (group.changes.length) this.detail.append(el("p",
      "Conflicting properties · " + group.changes.map(c => c.property).join(", ")));
    if (this.diff) {
      const value = item => item === null ? "Absent" : item.type === "NULL" ? "Null" : stringifyWire(item);
      for (const change of group.changes) {
        this.detail.append(el("div",change.property + " · Old " + value(change.before) + " → New " + value(change.after)));
      }
    }
    item.members.forEach((index,i) => {
      if (index === null) return;
      const side = sides[i], record = group[side][index], observation = this.report[side];
      const rule = observation.rules[group.rule];
      const heading = observation.label + " · " + record.element.kind + " #" + record.element.id;
      const title = el("div","","tools");
      title.append(el("strong",heading));
      if (rule) title.append(el("span",rule.label+"."+rule.property+" · "+rule.mode));
      if (this.diff) {
        title.append(el("span",(i ? "Candidate" : "Baseline") + " · " + observation.version));
        const original = el("details");
        original.append(el("summary","Inspect frozen " + heading),el("pre",stringifyWire(record)));
        this.detail.append(title,original);
        return;
      }
      title.append(button("Open original in " + observation.label, () => this.visit(i,record.element)));
      this.detail.append(title,el("pre",stringifyWire(record.value.value)));
    });
  }
}
