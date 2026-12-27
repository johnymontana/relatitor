import { ProjectionView } from "./overlay.js";
// Query results own the observations. This dialog borrows a pair for as long
// as their original sessions survive. No query, expansion or source switch.
import { ComparisonGraph, compare_graphs } from "./dist/viewer.js";
import { parseWire, stringifyWire } from "./across.js";
import { CompareSurface } from "./compare-surface.js";

const sides = ["baseline", "candidate"];
const key = item => item.kind + ":" + item.id;
function text(tag, value = "") {
  const node = document.createElement(tag);
  node.textContent = value;
  return node;
}
function button(value, task) {
  const node = text("button", value);
  node.type = "button";
  node.onclick = task;
  return node;
}
function named(tag, label) {
  const node = document.createElement(tag);
  node.setAttribute("aria-label", label);
  return node;
}
function bar(...children) {
  const row = text("div");
  row.className = "tools";
  row.append(...children);
  return row;
}

class Pane {
  constructor(owner, index, target) {
    this.owner = owner;
    this.index = index;
    this.target = target;
    this.root = named("section", target.label);
    this.root.className = "graph-pane";
    this.records = new Map();
    try {
      this.graph = new ComparisonGraph(stringifyWire(target.rows));
      const [nodes, relationships, omitted] = JSON.parse(this.graph.table());
      const count = nodes.length + " nodes · " + relationships.length + " relationships";
      const status = this.status = text("span", "Drawing…");
      const heading = text("h2", target.label + (target.truncated ? " · Truncated" : ""));
      const control = (name, task) => {
        const node = button(name, task);
        node.setAttribute("aria-label", name + " " + target.label);
        return node;
      };
      const host = this.host = text("div");
      host.className = "comparison-host";
      this.root.append(bar(heading,
        control("Zoom out", () => this.surface?.zoom(0.8)),
        control("Zoom in", () => this.surface?.zoom(1.25)),
        control("Fit", () => this.surface?.fit())), host, status);
      if (omitted) this.root.append(text("span", "Missing endpoints · " + omitted + " relationships omitted."));
      this.count = count;
      const table = named("table", "Graph elements in " + target.label);
      const header = table.createTHead().insertRow();
      header.append(text("th", "Element"), text("th", "Label or direction"));
      const body = table.createTBody();
      for (const node of nodes) this.row(body, {kind:"node",id:node.id}, node.caption, node.labels.join(" · "));
      for (const edge of relationships) {
        this.row(body, {kind:"relationship",id:edge.id}, edge.type, "#" + edge.from + " → #" + edge.to);
      }
      const scroll = text("div");
      scroll.className = "graph-table";
      scroll.append(table);
      const inspector = this.inspector = named("pre", "Inspector for " + target.label);
      inspector.tabIndex = 0;
      inspector.textContent = "Select an element to inspect its returned values.";
      this.root.append(scroll, inspector);
    } catch (error) {
      this.close(String(error));
    }
  }

  row(body, item, caption, detail) {
    const row = body.insertRow();
    const action = button(caption + " #" + item.id, () => {
      this.select(item);
      this.owner.follow(this.index, item);
    });
    action.setAttribute("aria-pressed", "false");
    action.tabIndex = this.records.size ? -1 : 0;
    action.onkeydown = event => {
      const i = row.sectionRowIndex;
      const next = {ArrowDown:i + 1, ArrowUp:i - 1, Home:0, End:body.rows.length - 1}[event.key];
      if (next === undefined) return;
      event.preventDefault();
      const move = body.rows[next]?.querySelector("button");
      if (move) {
        this.tabStop.tabIndex = -1;
        this.tabStop = move;
        move.tabIndex = 0;
        move.focus();
      }
    };
    this.tabStop ??= action;
    this.records.set(key(item), action);
    row.insertCell().append(action);
    row.insertCell().textContent = detail;
  }

  mount() {
    if (!this.graph || this.surface) return;
    this.status.textContent = "Drawing…";
    this.surface = new CompareSurface({
      host:this.host, graph:this.graph, label:this.target.label,
      current:() => this.owner.current(this.index, this.target),
      onRender:report => {
        this.status.textContent = this.count + (report.nonBlank ? "" : " · Check the graph or choose Fit.");
      },
      onError:message => { this.status.textContent = message; },
      onSelect:item => {
        this.highlight(item);
        this.owner.follow(this.index, item);
      },
    });
  }

  select(item) {
    const {source} = this.target;
    if (!this.surface || (item && !this.records.has(key(item)))) return;
    if (item?.source && (item.source.id !== source.id ||
        item.source.generation !== source.generation)) return;
    this.surface.select(item);
    this.highlight(item);
  }

  highlight(item) {
    this.chosen?.setAttribute("aria-pressed", "false");
    this.chosen = item && this.records.get(key(item));
    this.inspector.textContent = "No selection";
    if (!this.chosen) return;
    this.tabStop.tabIndex = -1;
    this.tabStop = this.chosen;
    this.chosen.tabIndex = 0;
    this.chosen.setAttribute("aria-pressed", "true");
    // Scroll only the table. A counterpart must not take keyboard focus
    // or move the document away from the initiating pane on narrow screens.
    const scroll = this.chosen.closest(".graph-table");
    scroll.scrollTop = this.chosen.offsetTop - scroll.clientHeight / 2;
    this.inspector.textContent = this.target.label + " · " + item.kind + " #" + item.id +
      "\n" + this.graph.inspect(JSON.stringify({kind:item.kind, id:item.id}));
    this.inspector.scrollTop = 0;
  }

  unmount() {
    this.surface?.close();
    this.surface = null;
  }

  close(message = "Source closed. Choose another result.") {
    this.unmount();
    this.graph?.free();
    this.graph = null;
    this.records.clear();
    this.chosen = this.tabStop = this.inspector = this.host = null;
    this.root.replaceChildren(text("h2", this.target.label), text("p", message));
  }
}

// One row specifies the corresponding labels and keys on both sides.
// No selection is linked until the user explicitly applies these mappings.
export class Mappings {
  constructor(host, changed) {
    this.rows = text("div");
    this.changed = changed;
    this.rows.oninput = changed;
    const add = button("Add mapping", () => { this.add(); changed(); });
    host.append(this.rows, add);
    this.add();
  }

  add() {
    const mode = named("select", "Key mode");
    mode.append(new Option("Exact typed key", "exact"), new Option("Normalized name", "normalized"));
    const inputs = ["Left label", "Left property", "Right label", "Right property"].map(name => {
      const input = named("input", name);
      input.placeholder = name;
      input.spellcheck = false;
      return input;
    });
    const row = bar(...inputs, mode, button("Remove mapping", () => {
      row.remove();
      this.number();
      if (!this.rows.childElementCount) this.add();
      this.changed();
    }));
    row.setAttribute("role", "group");
    this.rows.append(row);
    this.number();
    inputs[0].focus();
  }

  number() {
    Array.from(this.rows.children).forEach((row,i) => row.setAttribute("aria-label", "Mapping " + (i + 1)));
  }

  rules(index) {
    return Array.from(this.rows.children, row => {
      const fields = row.querySelectorAll("input");
      return {label:fields[index * 2].value, property:fields[index * 2 + 1].value,
        mode:row.querySelector("select").value};
    });
  }
}

export class LinkedGraphs {
  panes = [];
  targets = [];

  constructor(editor) {
    this.editor = editor;
    const dialog = this.dialog = named("dialog", "Compare result graphs");
    dialog.className = "linked-graphs";
    editor.fleet.dialog.append(dialog);
    this.controls = bar(text("h1","Compare graphs"), button("Return to results", () => dialog.close()));
    this.overlayButton = button("Overlay graphs", () => this.toggleOverlay());
    this.controls.append(this.overlayButton);
    this.pickers = ["Left result","Right result"].map((name, i) => {
      const select = named("select", name);
      select.onchange = () => {
        const next = this.targets.slice();
        next[i] = this.available[select.selectedIndex];
        if (next[i] === next[1-i]) next[1-i] = this.targets[i];
        this.show(next);
      };
      return select;
    });
    this.at = text("span");
    const settings = text("details");
    settings.append(text("summary","Link selections by key"));
    this.rules = new Mappings(settings, () => this.unlink());
    this.link = button("Link selections", () => this.toggle());
    settings.append(this.link);
    this.notice = text("div");
    this.notice.setAttribute("role", "status");
    this.grid = text("div");
    this.grid.className = "graph-pair";
    dialog.append(this.controls, bar(...this.pickers, this.at), settings, this.notice, this.grid);
    dialog.onclose = () => {
      if (dialog.open) return;
      this.endOverlay(false);
      for (const pane of this.panes) pane.unmount();
    };
    editor.fleet.dialog.addEventListener("close", () => dialog.close());
    this.unlink();
  }

  current(i, target) {
    return this.dialog.open && this.observation === this.editor.current() &&
      this.targets[i] === target && !!this.editor.fleet.resolve(target.source);
  }

  toggleOverlay() {
    if (this.overlay) return this.endOverlay();
    this.unlink();
    if (this.panes.some(p => !p.graph)) {
      this.notice.textContent = "Choose two available result graphs.";
      return;
    }
    const targets = this.targets;
    const current = () => targets.every((target,i) => this.current(i,target));
    if (!current()) return;
    try {
      this.overlay = new ProjectionView({
        host:this.dialog, input:this.input(), current,
        visit:(i,{kind,id}) => {
          if (!current()) return;
          this.endOverlay();
          const pane = this.panes[i];
          pane.select({kind,id});
          pane.chosen?.focus();
        },
      });
      for (const pane of this.panes) pane.unmount();
      this.grid.hidden = true;
      this.overlayButton.textContent = "Side by side";
    } catch (error) {
      this.notice.textContent = "Set corresponding keys under Link selections by key. " + String(error);
    }
  }

  endOverlay(remount = true) {
    if (!this.overlay) return;
    this.overlay.close();
    this.overlay = null;
    this.grid.hidden = false;
    this.overlayButton.textContent = "Overlay graphs";
    if (remount && this.dialog.open) for (const pane of this.panes) pane.mount();
  }

  reset() {
    this.endOverlay(false);
    this.unlink();
    for (const pane of this.panes) pane.close();
    this.grid.replaceChildren();
    this.targets = [];
    this.panes = [];
    this.observation = null;
    this.available = [];
  }

  review() {
    if (!this.observation) return;
    if (this.observation !== this.editor.current()) {
      this.dialog.close();
      this.reset();
      return;
    }
    const stale = this.available.filter(t => t.stale).map(t => t.label);
    this.at.textContent = this.observation.at + " · Returned rows only" + (stale.length ? " · Stale " + stale.join(", ") : "");
    for (const [i, target] of this.available.entries()) {
      const closed = !this.editor.fleet.resolve(target.source);
      for (const picker of this.pickers) picker.options[i].disabled = closed;
    }
    for (const pane of this.panes) {
      if (pane.graph && !this.editor.fleet.resolve(pane.target.source)) {
        this.unlink();
        pane.close();
      }
    }
  }

  open(observation) {
    if (observation !== this.observation) {
      this.reset();
      const open = observation.targets.filter(t => t.status === "done" && this.editor.fleet.resolve(t.source));
      if (open.length < 2) return this.editor.message("Compare graphs needs two completed results from open sources.");
      this.observation = observation;
      this.available = open;
      this.at.textContent = observation.at + " · Returned rows only";
      for (const picker of this.pickers) picker.replaceChildren(...open.map(t => new Option(t.label)));
    }
    this.review();
    this.dialog.showModal();
    this.show(this.targets.length ? this.targets : this.available.slice(0,2));
  }

  show(targets) {
    if (targets !== this.targets) this.unlink();
    const next = targets.map((target, i) => {
      this.pickers[i].selectedIndex = this.available.indexOf(target);
      const pane = this.panes[i];
      if (pane?.target === target) return pane;
      pane?.close();
      const replacement = new Pane(this, i, target);
      if (pane) pane.root.replaceWith(replacement.root);
      else this.grid.append(replacement.root);
      return replacement;
    });
    this.panes = next;
    this.targets = targets;
    for (const pane of next) pane.mount();
  }

  input() {
    return Object.fromEntries(this.targets.map((target, i) => [sides[i], {
      source:target.source, label:target.label, version:this.observation.at,
      complete:!target.truncated && target.shown === target.total,
      rows:target.rows, rules:this.rules.rules(i),
    }]));
  }

  unlink() {
    this.endOverlay();
    if (this.report) for (const pane of this.panes) pane.select(null);
    this.report = null;
    this.notice.replaceChildren();
    this.link.textContent = "Link selections";
    this.link.setAttribute("aria-pressed", "false");
  }

  toggle() {
    this.endOverlay();
    if (this.report) return this.unlink();
    if (this.panes.some(p => !p.graph)) {
      this.notice.textContent = "Choose two available graphs first.";
      return;
    }
    try {
      this.report = parseWire(compare_graphs(stringifyWire(this.input())));
      this.link.textContent = "Unlink selections";
      this.link.setAttribute("aria-pressed", "true");
      this.notice.textContent = "Linked · Select a node or relationship in either graph or table.";
    } catch (error) {
      this.notice.textContent = String(error);
    }
  }

  follow(index, item) {
    if (!this.report) return;
    const other = this.panes[1 - index];
    const groups = item?.kind === "node" ? this.report.nodes : this.report.relationships;
    const group = item && groups.find(g => g[sides[index]].some(m => m.element.id === item.id));
    this.notice.replaceChildren();
    if (!group) return other.select(null);
    const matches = group[sides[1 - index]];
    if (matches.length === 1 && group.status !== "ambiguous") {
      other.select(matches[0].element);
      this.notice.textContent = "Linked · " + group.reason;
      return;
    }
    other.select(null);
    const ambiguous = group.status === "ambiguous";
    this.notice.textContent = (ambiguous ? "Ambiguous" : "No confirmed counterpart") + " · " + group.reason;
    for (const {element} of matches) {
      const name = other.records.get(key(element))?.textContent;
      if (name) this.notice.append(button("Choose " + name, () => other.select(element)));
    }
  }
}
