// One same-origin NVL document per visible comparison graph. The closure
// binds its callbacks to the specific mount, never to the active source.
// ComparisonGraph keeps the selection, positions and camera between mounts.
import { comparison_theme } from "./dist/viewer.js";

let serial = 0;
export class CompareSurface {
  #ready = false;
  #waiting = [];

  constructor({host, graph, label, current, onSelect, onError, onRender}) {
    const mount = ++serial;
    graph.attach(mount);
    const frame = this.frame = document.createElement("iframe");
    frame.title = "Comparison graph for " + label;
    host.append(frame);
    const doc = frame.contentDocument;
    doc.body.style.cssText = "margin:0;overflow:hidden;font:14px system-ui";
    const canvas = doc.createElement("div");
    canvas.id = "viz";
    canvas.style.cssText = "position:absolute;inset:0;contain:strict";
    doc.body.append(canvas);
    const active = () => this.frame === frame && frame.isConnected && current();
    const child = frame.contentWindow;
    const media = matchMedia("(prefers-color-scheme: dark)");
    const theme = () => {
      const [colors, roles] = JSON.parse(comparison_theme(media.matches));
      const container = host.closest("dialog") ?? host;
      for (const [name, color] of Object.entries(roles)) container.style.setProperty(name, color);
      return colors;
    };
    child.__RELATITOR = {theme:theme()};
    const send = command => {
      if (active()) child.nvlBridge.receive(command);
    };
    const update = json => {
      const reply = JSON.parse(json);
      if (this.#ready) reply.commands.forEach(send);
      if ("selection" in reply) onSelect(reply.selection);
    };
    const action = body => {
      if (!active()) return;
      const command = {reqId:null, ...body};
      if (this.#ready) send(command);
      else this.#waiting.push(command);
    };
    const change = () => action({cmd:"setTheme",theme:theme()});
    media.addEventListener("change", change);
    child.ipc = {postMessage: text => {
      if (!active()) return;
      try {
        const event = JSON.parse(text);
        if (event.t !== "ready" && !this.#ready) return;
        const reply = graph.receive(mount, ++serial, text);
        if (event.t === "ready") {
          this.#ready = true;
          change();
        }
        update(reply);
        if (event.t === "ready") this.#waiting.splice(0).forEach(send);
        if (event.t === "rendered") onRender?.(event);
      } catch (error) {
        onError(String(error));
      }
    }};
    this.fit = () => action({cmd:"fit",nodes:[]});
    this.zoom = factor => action({cmd:"zoomBy",factor});
    this.select = target => {
      // The next ready snapshot already includes pre-ready selections.
      if (active()) update(graph.select(JSON.stringify(target)));
    };
    this.close = () => {
      this.frame = null;
      media.removeEventListener("change", change);
      frame.remove();
    };
    const script = doc.createElement("script");
    script.src = new URL("./dist/nvl-bundle.js", import.meta.url).href;
    script.onerror = () => { if (active()) onError("Graph bundle failed to load."); };
    doc.head.append(script);
  }
}
