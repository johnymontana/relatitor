// Per-source drafts live with the reviewed Fleet selection. Wasm owns typed
// observations and all pair calculations, including the optional local metric.
import { ContentsData, contents_read } from "./dist/viewer.js";
import { stringifyWire } from "./across.js";

const el = name => document.getElementById("contents-" + name);
const text = (tag, value) => Object.assign(document.createElement(tag), { textContent:value });
const button = (title, onclick) => Object.assign(text("button",title), { onclick });
const parse = wire => JSON.parse(wire, (_, value, ctx) =>
  Number.isInteger(value) && !Number.isSafeInteger(value) && /^-?\d+$/.test(ctx.source)
    ? BigInt(ctx.source) : value);
const rules = {
  exact:"Match typed keys exactly. Inspect missing and duplicate keys separately.",
  names:"Match non-blank text after lowercasing and collapsing whitespace, ignoring leading and trailing spaces.",
  edges:"Match directed edges by endpoint keys, type and multiplicity. Include both directions between the labels. Only participating nodes contribute keys.",
  values:"Compare frequencies by type and value. Missing fields count as NULL.",
  vectors:"Match unique normalized names. Average (cosine + 1) / 2 locally. Exclude zero vectors, invalid values and unequal dimensions or known different models.",
};
const preferred = {
  key:["isbn","id","name","title"], name:["name","title"], vector:["embedding","vector"],
  model:["model","embeddingmodel","embedding_model"], field:["pages","name","title"],
};

function schema(entry) {
  const {labels,nodeProperties:properties} = entry.facts ?? {};
  const fields = properties?.value ?? [];
  // The existing Overview is optional. Never start another read to suggest
  // a field and never use a preview to decide whether a key exists.
  const preview = new Map();
  if (entry.sample && entry.sample.length <= 131072) {
    for (const row of parse(entry.sample).rows) {
      for (const cell of row) if (cell.type === "NODE") {
        for (const label of cell.value.labels) {
          if (!preview.has(label)) preview.set(label,cell.value.properties);
        }
      }
    }
  }
  return {
    labels:[...new Set([...(labels?.value ?? []).map(l => l.name), ...fields.map(p => p.owner)])],
    fields:label => fields.filter(p => p.owner === label),
    preview:(label,field) => {
      const values = preview.get(label);
      if (!values) return "no sample";
      return Object.hasOwn(values,field) ? describe(values[field]) : "absent in sample";
    },
    coverage:labels && properties ? "Labels " + labels.coverage + " · fields " + properties.coverage +
      " · " + new Date(properties.observedAt).toLocaleString() : "Catalog unavailable",
    available:!!(labels?.value || properties?.value),
  };
}
function options(source,label,role) {
  return source.fields(label).filter(p => {
    if (role === "vector") return p.types.some(t => /^(VECTOR|LIST<(FLOAT|INTEGER))/.test(t));
    if (role === "name" || role === "model") return p.types.some(t => t.startsWith("STRING"));
    return true;
  });
}
function suggest(source,label,role) {
  const keys = options(source,label,role).map(p => p.key);
  for (const name of preferred[role]) {
    const match = keys.find(k => k.toLowerCase() === name);
    if (match) return match;
  }
  return role === "model" ? "" : keys[0] ?? "";
}
function defaults(m,source) {
  const normalized = ["names","vectors"].includes(m.mode);
  m.key = suggest(source,m.label,normalized ? "name" : "key");
  m.field = suggest(source,m.label,m.mode === "vectors" ? "vector" : "field");
  m.model = suggest(source,m.label,"model");
  m.other = source.labels.find(name => name !== m.label) ?? m.label;
  m.otherKey = suggest(source,m.other,"key");
}

function describe(value) {
  if (!value) return "absent";
  const v = value.value;
  if (value.type === "NULL") return "NULL";
  const string = stringifyWire(v);
  return value.type + " " + (string.length > 100 ? string.slice(0,100) + "…" : string);
}
function coverage(mode,p) {
  const lines = [p.rows + " rows" + (p.truncated ? " · truncated" : "")];
  if (mode === "values") lines.push(p.nonNull + " non-null", (p.rows-p.nonNull) + " NULL");
  if (mode === "vectors") {
    const counts = obj => Object.entries(obj).map(([key,n]) => key + " × " + n).join(", ");
    lines.push(p.valid + " valid nonzero vectors", "dimensions " + (counts(p.dimensions) || "none"),
      "models " + (counts(p.models) || "unknown"));
    if (p.coordinates) lines.push((100*p.zeros/p.coordinates).toFixed(1) + "% zero coordinates");
  }
  return lines.join(" · ");
}

function release(column) {
  column.data?.free();
  column.data = column.error = column.plan = null;
}

export class Contents {
  columns = [];
  busy = false;
  constructor(fleet) {
    this.fleet = fleet;
    fleet.tab("contents", () => { this.review(fleet.targets()); el("mode").focus(); });
    el("mode").onchange = () => {
      for (const c of this.columns) {
        release(c);
        c.accept = false;
        c.mapping.mode = el("mode").value;
        defaults(c.mapping,c.schema);
      }
      this.render();
    };
    el("run").onclick = () => this.read(this.columns.filter(c => c.schema.available));
    this.render();
  }

  invalidate(source) {
    const column = this.columns.find(c => c.mapping.source === source);
    if (!column || column.stale) return;
    column.stale = true;
    this.render();
  }

  review(targets) {
    const selected = targets.map(t => ({...t, entry:this.fleet.resolve(t.source)}));
    if (selected.length === this.columns.length && selected.every(({source,entry},i) =>
      source === this.columns[i].mapping.source && entry.facts === this.columns[i].facts &&
      !!entry.changed === this.columns[i].changed)) return;
    const previous = this.columns;
    for (const column of previous) {
      if (!selected.some(t => t.source === column.mapping.source && t.entry.facts === column.facts &&
          !!t.entry.changed === column.changed)) release(column);
    }
    this.busy = false;
    this.columns = selected.map(({label,source,entry}) => {
      const facts = entry.facts;
      const catalog = schema(entry);
      const old = previous.find(c => c.mapping.source === source);
      if (old && old.facts === facts && old.changed === !!entry.changed) return old;
      const mapping = old?.mapping ?? {source,title:label,mode:el("mode").value,label:catalog.labels[0] ?? ""};
      if (!old || !mapping.label) {
        mapping.label = catalog.labels[0] ?? "";
        defaults(mapping,catalog);
      }
      if (entry.changed) catalog.available = false;
      return {mapping,schema:catalog,facts,changed:!!entry.changed,accept:old?.facts === facts && old?.accept};
    });
    this.render();
  }

  card(c) {
    const card = document.createElement("fieldset");
    const m = c.mapping;
    card.append(text("legend",m.title + (c.stale ? " · Stale" : "")));
    card.disabled = this.busy;
    if (!c.schema.available) {
      card.append(text("p",c.changed ? "Storage changed. Reopen and review." : "Catalog unavailable."));
      if (!c.changed) {
        const retry = button("Retry catalog for " + m.title, async () => {
          retry.disabled = true;
          try {
            await this.fleet.observe(this.fleet.resolve(m.source));
            this.review(this.fleet.targets());
          } catch (e) { card.append(text("p",e.message)); }
          finally { retry.disabled = false; }
        });
        card.append(retry);
      }
      return card;
    }
    const fields = [];
    const warning = text("p","");
    const sample = text("small","");
    const allow = text("label","");
    const check = Object.assign(document.createElement("input"),{type:"checkbox", checked:!!c.accept});
    allow.append(check,"Use unobserved fields for " + m.title);
    check.onchange = () => { c.accept = check.checked; validate(); };
    const trace = text("div","");
    const validate = () => {
      let error;
      const missing = [];
      const preview = [];
      const examples = [];
      for (const {name,role,caption,owner,list} of fields) {
        const value = m[name];
        const optionsForField = role === "label" ? c.schema.labels.map(key => ({key,types:[]})) :
          options(c.schema,m[owner],role);
        list.replaceChildren(...optionsForField.map(p => new Option(p.types.join(" | ") || p.key,p.key)));
        if (!value.trim()) {
          if (role !== "model") error = "Choose " + caption.toLowerCase() + ".";
          continue;
        }
        const property = optionsForField.find(p => p.key === value);
        if (property) {
          if (role !== "label") {
            preview.push(value + " · " + property.types.join(" | "));
            examples.push(value + " · " + c.schema.preview(m[owner],value));
          }
        } else if (role === "label") error = "Choose an observed label.";
        else if (c.schema.fields(m[owner]).some(p => p.key === value)) error = "Incompatible " + caption.toLowerCase() + " · " + value;
        else missing.push(value);
      }
      if (m.mode === "edges" && m.other === m.label && m.key !== m.otherKey) error = "Choose the same key for both endpoints on one label.";
      warning.textContent = error || (missing.length ? "Unobserved · " + missing.join(", ") : preview.join(" / "));
      sample.textContent = examples.length ? "Overview sample · " + examples.join(" / ") : "";
      allow.hidden = !missing.length || !!error;
      c.valid = !error && (!missing.length || c.accept);
      this.update();
    };
    const field = (name,caption,role,owner="label") => {
      const label = text("label",caption);
      const input = Object.assign(document.createElement("input"),{type:"text", value:m[name],autocomplete:"off"});
      input.setAttribute("aria-label",caption + " for " + m.title);
      const list = document.createElement("datalist");
      list.id = "suggest-" + m.source.id + "-" + name;
      input.setAttribute("list",list.id);
      fields.push({name,caption,role,owner,list,input});
      input.oninput = () => {
        release(c);
        trace.replaceChildren();
        c.accept = check.checked = false;
        m[name] = input.value;
        if (name === "label" || name === "other") {
          if (name === "label") defaults(m,c.schema);
          else m.otherKey = suggest(c.schema,m.other,"key");
          for (const f of fields) if (f.input !== input) f.input.value = m[f.name];
        }
        validate();
        this.pairs();
      };
      label.append(input,list);
      card.append(label);
    };
    field("label","Label","label");
    if (m.mode === "names" || m.mode === "vectors") field("key","Name","name");
    else if (m.mode !== "values") field("key","Key","key");
    if (m.mode === "edges") {
      field("other","Other label","label");
      field("otherKey","Other key","key","other");
    }
    if (m.mode === "values") field("field","Property","field");
    if (m.mode === "vectors") {
      field("field","Vector","vector");
      field("model","Model field (optional)","model");
    }
    card.append(text("small",c.schema.coverage),warning,allow,sample,trace);
    validate();
    if (c.error) {
      trace.append(text("p",c.error),button("Retry " + m.title,() => this.read([c])));
    }
    if (c.data) trace.append(text("p",coverage(m.mode,parse(c.data.profile()))));
    if (c.plan) {
      const query = document.createElement("details");
      query.append(text("summary","Executed read · " + c.at),
        text("pre",c.plan.statement + "\n" + c.plan.parameters),
        text("small","First " + c.plan.limit + " rows · one extra row checks truncation"));
      trace.append(query);
    }
    return card;
  }

  update() {
    const ready = this.columns.filter(c => c.schema.available);
    const reason = ready.length < 2 ? "Select at least two open databases with catalogs." :
      ready.some(c => !c.valid) ? "Review the required or unobserved fields." : "";
    el("progress").textContent = this.busy ? "Reading…" : reason;
    el("run").disabled = this.busy || !!reason;
    el("mode").disabled = this.busy;
  }

  render() {
    const mode = el("mode").value;
    el("rule").textContent = rules[mode] + (mode === "vectors" ? "" :
      " Overlap is shared groups divided by their union, excluding unresolved groups.");
    el("fields").replaceChildren(...this.columns.map(c => this.card(c)));
    this.update();
    this.pairs();
  }

  async read(columns) {
    const run = this.columns;
    this.busy = true;
    columns.forEach(release);
    this.render();
    // The snapshot pool bounds concurrent reads. Never move a pending reply
    // to a reopened source, even if its filename and mapping are unchanged.
    await Promise.all(columns.map(async c => {
      const mapping = JSON.stringify(c.mapping);
      const entry = this.fleet.resolve(c.mapping.source);
      const current = () => this.columns === run && entry && !entry.changed &&
        this.fleet.resolve(c.mapping.source) === entry;
      try {
        if (!current()) throw Error("Source closed or replaced.");
        c.plan = parse(contents_read(mapping));
        c.at = new Date().toISOString();
        const wire = await entry.session.runWire(c.plan.statement,c.plan.parameters,{current});
        if (current()) { c.data = new ContentsData(mapping,c.at,wire); c.stale = false; }
      } catch (error) { c.error = String(error.message ?? error); }
    }));
    if (this.columns === run) {
      this.busy = false;
      this.render();
      (el("pairs").querySelector("button:not(:disabled)") ?? el("run")).focus();
    }
  }

  pairs() {
    el("evidence").replaceChildren();
    const pairs = el("pairs");
    pairs.replaceChildren();
    if (this.busy || !this.columns.some(c => c.data || c.error)) return;
    for (const [i,a] of this.columns.entries()) {
      for (const b of this.columns.slice(i+1)) {
        const title = a.mapping.title + " ↔ " + b.mapping.title;
        const item = button(title, () => this.detail(item,a,b,title));
        pairs.append(item);
        try {
          if (!a.data || !b.data) throw Error("Unavailable");
          const pair = parse(a.data.pair(b.data,false));
          const score = pair.percent === null ? "" : " · " + pair.percent.toFixed(1) + "%";
          item.append(" · " + pair.note + score + " · " + pair.shared + " shared" +
            (pair.union ? " / " + pair.union : "") + " · " + pair.excluded + " excluded");
        } catch (e) {
          item.disabled = true;
          item.append(" · " + String(e.message ?? e));
        }
      }
    }
  }

  detail(buttonNode,a,b,title) {
    const panel = el("evidence");
    const pair = parse(a.data.pair(b.data,true));
    for (const node of el("pairs").children) node.setAttribute("aria-pressed",String(node === buttonNode));
    const heading = text("h2",title + " · " + pair.note);
    heading.tabIndex = -1;
    panel.replaceChildren(heading);
    for (const item of pair.items) {
      const card = document.createElement("article");
      const first = item.baseline[0] ?? item.candidate[0];
      const edge = first.value.value;
      const key = item.key ? describe(item.key) : first.element.kind === "relationship"
        ? "#" + edge.start + " → " + edge.relType + " → #" + edge.end : "No key";
      card.append(text("h3",key + " · " + item.status +
        (item.similarity === null ? "" : " · " + (100*item.similarity).toFixed(1) + "%")),
        text("p",item.reason));
      const controls = text("div","");
      controls.className = "tools";
      const original = text("div","");
      for (const [c,records] of [[a,item.baseline],[b,item.candidate]]) {
        controls.append(text("span",c.mapping.title + " × " + records.length));
        for (const {element,value} of records) {
          controls.append(button("Inspect " + c.mapping.title + " · " + element.kind + " " + element.id, () => {
            original.className = "original";
            const rows = c.data.inspect(JSON.stringify(element));
            const entry = this.fleet.resolve(element.source);
            const open = button("Open in graph · " + c.mapping.title,() =>
              this.fleet.show(entry,{element,rows}));
            original.replaceChildren(text("h3",c.mapping.title + " · " + c.at),
              text("pre",stringifyWire(element.kind === "relationship" ? parse(rows).rows[0] : value)),open);
            open.focus();
          }));
        }
      }
      card.append(controls,original);
      for (const {property,before,after} of item.changes) {
        card.append(text("p",property + " · " + describe(before) + " → " + describe(after)));
      }
      panel.append(card);
    }
    heading.focus();
  }
}
