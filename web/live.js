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

export class Live {
  #fleet;
  #connection;
  #inputs = [];

  constructor(fleet) {
    this.#fleet = fleet;
    addEventListener("pagehide", () => this.detach());
  }

  async accept({port,ticket}) {
    this.detach();
    const connection = this.#connection = connect(port,ticket);
    connection.subscribe(({type}) => {
      if (this.#connection === connection && type === "close") this.detach();
    });
    try {
      const sources = await connection.ready;
      if (this.#connection !== connection) throw Error("Connection expired.");
      this.#inputs = sources.map(remote => ({
        kind:"live", name:remote.name, remote, app:ticket.app, origin:ticket.origin,
      }));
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
    const host = this.#fleet.host;
    for (const entry of [...host.entries]) {
      if (entry.input.kind === "live") host.close(entry);
    }
    el("live-review").hidden = false;
    el("live-review").replaceChildren(node("span","App disconnected. Authorize a new connection to inspect it again."));
    this.#fleet.changed();
  }

  // Never send registration or ticket details to Rust or snapshot workers.
  // A new local Source is allocated even when a label or remote ID recurs.
  open(input) {
    if (!this.#inputs.includes(input)) throw Error("Registration expired.");
    const client = this.#connection;
    return this.#fleet.host.pool.borrow(input.name, async (statement,parameters,options) => {
      if (this.#connection !== client) throw Error("Disconnected.");
      try {
        const data = await client.read(input.remote,statement,parameters,options);
        if (this.#connection !== client) throw Error("Disconnected.");
        return data;
      } catch (error) {
        if (error.code === "busy") throw Error("App busy. Finish the transaction and refresh.");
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
      box.disabled = host.entries.some(e => e.input === input);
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
      label.append(box,node("strong",input.name),node("small",liveDetails(input)));
      panel.append(label);
    });
  }
}
