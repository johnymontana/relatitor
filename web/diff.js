// Each slot owns a serialized, immutable copy. Captures never borrow a
// worker, query history entry, editor draft or a newer source generation.
import { stringifyWire, parseWire } from "./across.js";
import { Mappings } from "./linked.js";
import { ProjectionView } from "./overlay.js";

const names = ["Baseline","Candidate"];
const text = (tag, value = "", css = "") => Object.assign(document.createElement(tag),
  {textContent:value,className:css});
function button(title, onclick) {
  return Object.assign(text("button",title), {type:"button", onclick});
}

export class Difference {
  slots = [null,null];

  constructor(editor) {
    this.editor = editor;
    const dialog = this.dialog = text("dialog","","linked-graphs");
    dialog.setAttribute("aria-label","Snapshot differences");
    const top = text("div","","tools");
    top.append(text("h1","Snapshot differences"),
      button("Return to results", () => dialog.close()));
    const cards = text("div","","graph-pair");
    this.cards = names.map((name,i) => {
      const card = text("section","","graph-pane");
      const select = text("select");
      select.setAttribute("aria-label",name+" result");
      const summary = text("div");
      const tools = text("div","","tools");
      tools.append(select,button("Freeze "+name.toLowerCase(), () => this.freeze(i)),
        button("Discard "+name.toLowerCase(), () => this.set(i,null)));
      card.append(text("h2",name),tools,summary);
      cards.append(card);
      return {select,summary};
    });
    const settings = text("details");
    settings.open = true;
    settings.append(text("summary","Match baseline (left) to candidate (right)"));
    this.rules = new Mappings(settings, () => this.clear());
    const tools = text("div","","tools");
    this.status = text("div");
    this.status.setAttribute("role","status");
    tools.append(button("Compare captures", () => this.compare()),
      button("Reverse sides", () => this.reverse()),this.status);
    dialog.append(top,text("p","Freeze returned rows from the selected observation. Return to results to run another query. Captures stay in this page until discarded."),cards,settings,tools);
    editor.fleet.dialog.addEventListener("close", () => dialog.close());
    dialog.onclose = () => { if (!dialog.open) { this.clear(); dialog.remove(); } };
  }

  open() {
    if (!this.dialog.isConnected) this.editor.fleet.dialog.append(this.dialog);
    const result = this.editor.current();
    this.cards.forEach(({select},i) => {
      select.replaceChildren(...result.targets.map(t => new Option(t.label+" · "+t.status)));
      select.selectedIndex = Math.min(i,result.targets.length-1);
    });
    this.describe();
    this.dialog.showModal();
  }

  clear() {
    this.view?.close();
    this.view = null;
    this.status.textContent = "";
  }

  set(i,capture) {
    this.clear();
    this.slots[i] = capture;
    this.describe();
  }

  freeze(i) {
    const result = this.editor.current();
    this.capture(i,result,result.targets[this.cards[i].select.selectedIndex]);
  }

  capture(i,{statement,parameters,at,columns},target) {
    const {source,label,status,truncated,shown,total,rows,message} = target;
    const complete = status === "done" && !truncated && shown === total;
    const wire = stringifyWire({statement,parameters,columns,side:{
      source,label,version:at,complete,rows:rows ?? [],error:status === "done" ? null : message || status,
    }});
    if (new TextEncoder().encode(wire).length > 8*1024*1024) {
      this.status.textContent = "Over 8 MiB. Narrow the read. The current capture is unchanged.";
      return;
    }
    this.set(i,Object.freeze({wire,source,label,at,shown,total,status,complete,statement,parameters,columns,message,sequence:target.sequence}));
    return true;
  }

  stale(capture) {
    const entry = this.editor.fleet.resolve(capture.source);
    return !entry || !!entry.changed || (capture.sequence != null && capture.sequence !== entry.input.sequence);
  }

  revoke(matches) {
    this.dialog.close();
    this.clear();
    for (const {select} of this.cards) select.replaceChildren();
    this.slots = this.slots.map(c => c && matches(c) ? null : c);
    this.describe();
  }

  review() {
    if (this.view && this.slots.some((c,i) => this.stale(c) !== this.offline[i])) {
      this.clear();
      this.status.textContent = "Source availability changed. Compare the frozen rows again.";
    }
    this.describe();
  }

  describe() {
    this.cards.forEach(({summary},i) => {
      const c = this.slots[i];
      summary.replaceChildren();
      if (!c) {
        summary.textContent = "No capture";
        return;
      }
      const {statement,parameters,columns,message} = c;
      const details = text("details");
      details.append(text("summary","Capture details"),
        text("pre",["Source "+c.source.id+" · generation "+c.source.generation,
          c.sequence == null ? "" : "Observed sequence "+c.sequence,
          statement,parameters,"Columns · "+columns.join(", "),message].filter(Boolean).join("\n")));
      summary.append(text("strong",c.label+" · "+c.at),
        text("p",c.shown+" of "+c.total+" rows · "+(c.complete ? "Complete result" :
          c.status === "done" ? "Truncated" : c.status)+(this.stale(c) ? " · Stale capture" : "")),details);
    });
  }

  reverse() {
    this.clear();
    this.slots.reverse();
    for (const row of this.rules.rows.children) {
      const [a,b,c,d] = row.querySelectorAll("input");
      [a.value,b.value,c.value,d.value] = [c.value,d.value,a.value,b.value];
    }
    this.describe();
    this.compare();
  }

  compare() {
    this.clear();
    if (this.slots.some(c => !c)) {
      this.status.textContent = "Freeze both a baseline and a candidate.";
      return;
    }
    this.offline = this.slots.map(c => this.stale(c));
    const [baseline,candidate] = this.slots.map((c,i) => {
      const capture = parseWire(c.wire);
      capture.side.rules = this.rules.rules(i);
      capture.stale = this.offline[i];
      return capture;
    });
    try {
      this.view = new ProjectionView({host:this.dialog, input:{baseline,candidate},
        current:() => this.dialog.open, diff:true});
    } catch (error) {
      this.status.textContent = "Check the key mappings. " + String(error);
    }
  }
}
