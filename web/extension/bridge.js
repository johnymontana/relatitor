import { checked, exact, local } from "../devtools.js";
import { validTicket } from "../protocol.js";

// The panel chooses the tab from DevTools. An offer is only public metadata.
// Do not transfer a channel to the viewer until the user accepts this offer.
export function listen(tab,{available,missing,opened,ended}) {
  const runtime = chrome.runtime;
  const link = runtime.connect({name:"relatitor-panel-v1"});
  let port, offer, ticket, waiting = false, closed = false;
  function close() {
    if (closed) return;
    closed = true;
    if (port) {
      port.postMessage({v:1,connection:ticket.connection,type:"detach"});
      port.close();
    }
    link.disconnect();
    ended();
  }
  link.onDisconnect.addListener(() => { void runtime.lastError; close(); });
  link.onMessage.addListener(message => {
    if (closed) return;
    try {
      if (port) {
        port.postMessage(checked(message,ticket,false));
        if (message.type === "detach") close();
      } else if (waiting) {
        exact(message,["op","ticket"]);
        ticket = message.ticket;
        if (message.op !== "connected" || !validTicket(ticket) || ticket.tab !== tab ||
            ticket.app !== offer.app || ticket.origin !== offer.origin) return close();
        const channel = new MessageChannel();
        port = channel.port1;
        port.onmessage = ({data}) => {
          if (closed) return;
          try {
            link.postMessage(checked(data,ticket,true));
            if (data.type === "detach") close();
          } catch { close(); }
        };
        port.addEventListener("close",close);
        port.onmessageerror = close;
        opened({port:channel.port2,ticket});
      } else if (message.op === "available") {
        exact(message,["op","origin","app","nonce"]);
        if (!local(message.origin) || typeof message.app !== "string" ||
            message.app.length > 128 || typeof message.nonce !== "string" ||
            message.nonce.length !== 36) return close();
        offer = message;
        available(offer.app,offer.origin);
      } else {
        exact(message,["op"]);
        if (message.op !== "missing") return close();
        offer = undefined;
        missing();
      }
    } catch { close(); }
  });
  link.postMessage({op:"inspect",tab});
  return {
    close,
    connect() {
      if (!offer || waiting || closed) return;
      waiting = true;
      try { link.postMessage({op:"connect",nonce:offer.nonce}); }
      catch { close(); }
    },
  };
}
