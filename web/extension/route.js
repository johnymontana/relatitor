import { checked, exact, local } from "../devtools.js";
import { validTicket } from "../protocol.js";

export function identity(sender) {
  const tab = sender.tab?.id;
  if (sender.id || !Number.isSafeInteger(tab) || tab < 0 || sender.frameId !== 0 ||
      !sender.documentId || sender.documentLifecycle !== "active" ||
      !local(sender.origin) || new URL(sender.url).origin !== sender.origin) {
    throw Error("An enabled top-level localhost page is required.");
  }
  return {tab,frame:0,origin:sender.origin,document:sender.documentId};
}

// Runtime ports belong to the lifetime of this service worker. No payload,
// connection identifier or source list survives a restart.
export function install(runtime,tabs) {
  const apps = new Map(), panels = new Map(), used = new Map();
  let pending = 0;

  function close(endpoint) {
    if (!endpoint || endpoint.dead) return;
    endpoint.dead = true;
    if (endpoint.waiting) pending--;
    clearTimeout(endpoint.timer);
    if (endpoint.map.get(endpoint.tab) === endpoint) endpoint.map.delete(endpoint.tab);
    endpoint.port.disconnect();
    close(endpoint.peer);
    if (endpoint.ticket && !endpoint.peer) advertise(endpoint.tab);
  }

  function send(endpoint,message) {
    try { endpoint.port.postMessage(message); }
    catch { close(endpoint); }
  }

  function advertise(tab) {
    const panel = panels.get(tab), app = apps.get(tab);
    if (!panel || panel.peer) return;
    if (!app?.ticket) return send(panel,{op:"missing"});
    send(panel,{op:"available",app:app.ticket.app,origin:app.ticket.origin,nonce:app.nonce});
  }

  function endpoint(port,map,receive) {
    if (pending >= 32 || map.size >= 32) return port.disconnect();
    pending++;
    const e = {map,port,waiting:true};
    e.timer = setTimeout(() => close(e),5000);
    port.onDisconnect.addListener(() => { void runtime.lastError; close(e); });
    port.onMessage.addListener(message => {
      if (e.dead) return;
      try {
        if (!e.peer) return receive(e,message);
        const ticket = e.ticket ?? e.peer.ticket;
        if (ticket.expires <= Date.now()) return close(e);
        const frame = checked(message,ticket,map === panels);
        send(e.peer,frame);
        if (frame.type === "detach") close(e);
      } catch { close(e); }
    });
    return e;
  }

  function put(e,tab) {
    if (!e.waiting || e.map.has(tab)) throw Error("Duplicate route");
    pending--;
    e.waiting = false;
    clearTimeout(e.timer);
    e.tab = tab;
    e.map.set(tab,e);
  }

  runtime.onConnectExternal.addListener(port => {
    let who;
    try { who = identity(port.sender); }
    catch { return port.disconnect(); }
    if (port.name !== "relatitor-app-v1" || apps.has(who.tab)) return port.disconnect();
    const app = endpoint(port,apps,(e,message) => {
      exact(message,["op","ticket","nonce"]);
      const {ticket,nonce,op} = message;
      if (op !== "offer" || nonce !== e.nonce || !validTicket(ticket) ||
          Object.keys(who).some(key => ticket[key] !== who[key])) return close(e);
      const now = Date.now();
      for (const [id,expiry] of used) if (expiry <= now) used.delete(id);
      if (used.size >= 256 || used.has(ticket.connection)) return close(e);
      put(e,who.tab);
      used.set(ticket.connection,ticket.expires);
      e.ticket = ticket;
      e.timer = setTimeout(() => close(e),Math.max(0,ticket.expires-now));
      send(e,{op:"accepted"});
      advertise(who.tab);
    });
    if (app) {
      app.nonce = crypto.randomUUID();
      send(app,{op:"identify",...who,nonce:app.nonce});
    }
  });

  runtime.onConnect.addListener(port => {
    if (port.name !== "relatitor-panel-v1" || port.sender?.id !== runtime.id ||
        port.sender.url !== runtime.getURL("extension/panel.html")) return port.disconnect();
    endpoint(port,panels,(panel,message) => {
      if (panel.waiting) {
        exact(message,["op","tab"]);
        if (message.op !== "inspect" || !Number.isSafeInteger(message.tab) || message.tab < 0) {
          return close(panel);
        }
        put(panel,message.tab);
        return advertise(panel.tab);
      }
      exact(message,["op","nonce"]);
      const app = apps.get(panel.tab);
      if (message.op !== "connect" || !app || app.peer || app.nonce !== message.nonce ||
          app.ticket.expires <= Date.now()) return close(panel);
      panel.peer = app;
      app.peer = panel;
      send(panel,{op:"connected",ticket:app.ticket});
    });
  });

  function invalidate(tab) {
    close(panels.get(tab));
    close(apps.get(tab));
  }
  tabs.onUpdated.addListener((tab,info) => { if (info.status === "loading") invalidate(tab); });
  tabs.onRemoved.addListener(invalidate);
}
