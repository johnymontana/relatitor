// Opt-in application transport. Importing this module does not create any
// connection or discover any databases. All inspection still runs in the SDK.
import { validate, validTicket } from "./protocol.js";

export function exact(message, fields) {
  if (!message || typeof message !== "object" || Array.isArray(message) ||
      fields.length !== Object.keys(message).length ||
      fields.some(key => !Object.hasOwn(message,key))) throw Error("Invalid route");
}

export function local(origin) {
  const url = new URL(origin);
  return url.protocol === "http:" && ["localhost","127.0.0.1"].includes(url.hostname) &&
    origin === url.origin;
}

const toHost = new Set(["hello","read","explain","cancel","control","ack","detach"]);
const toPanel = new Set(["welcome","result","error","change","trace","detach"]);

export function checked(frame, ticket, hostBound) {
  if (!(hostBound ? toHost : toPanel).has(frame?.type)) throw Error("Invalid direction");
  return validate(frame,ticket);
}

// Only a trusted host click should call this. Bind a new grant to Chrome's
// sender metadata. Never use an ID supplied by a frame or in a page URL.
export function connectDevTools({extensionId,registry,app,ttl}) {
  if (self !== top || !local(location.origin) || !/^[a-p]{32}$/.test(extensionId) ||
      !self.chrome?.runtime?.connect) throw Error("Load Relatitor and use the top-level localhost app.");
  const link = chrome.runtime.connect(extensionId,{name:"relatitor-app-v1"});
  let grant, ended = false, accepted = false, resolve, reject, finish;
  const ready = new Promise((ok,bad) => { resolve = ok; reject = bad; });
  const closed = new Promise(done => { finish = done; });
  let timeout = setTimeout(revoke,5000);

  function revoke() {
    if (ended) return;
    ended = true;
    clearTimeout(timeout);
    removeEventListener("pagehide",revoke);
    grant?.port.close();
    grant?.revoke();
    grant = undefined;
    link.disconnect();
    reject(Error("No compatible DevTools bridge. Check the extension ID and reconnect."));
    finish();
  }
  addEventListener("pagehide",revoke,{once:true});
  link.onDisconnect.addListener(() => { void chrome.runtime.lastError; revoke(); });
  link.onMessage.addListener(message => {
    if (ended) return;
    try {
      if (!grant) {
        exact(message,["op","tab","frame","document","origin","nonce"]);
        const {op,tab,frame,document,origin,nonce} = message;
        if (op !== "identify" || !Number.isSafeInteger(tab) || tab < 0 || frame !== 0 ||
            origin !== location.origin || typeof document !== "string" ||
            typeof nonce !== "string" || nonce.length !== 36) return revoke();
        grant = registry.enable({app,tab,frame,document,origin,ttl});
        if (!validTicket(grant.ticket)) return revoke();
        grant.port.onmessage = ({data}) => {
          if (ended) return;
          try {
            link.postMessage(checked(data,grant.ticket,false));
            if (data.type === "detach") revoke();
          } catch { revoke(); }
        };
        grant.port.onmessageerror = revoke;
        grant.port.addEventListener("close",revoke);
        link.postMessage({op:"offer",nonce,ticket:grant.ticket});
      } else if (!accepted) {
        exact(message,["op"]);
        if (message.op !== "accepted") return revoke();
        clearTimeout(timeout);
        timeout = setTimeout(revoke, Math.max(0,grant.ticket.expires - Date.now()));
        accepted = true;
        resolve();
      } else {
        grant.port.postMessage(checked(message,grant.ticket,true));
        if (message.type === "detach") revoke();
      }
    } catch { revoke(); }
  });
  return {ready,closed,revoke};
}
