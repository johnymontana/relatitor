// Browser-only entry point. Loading this module starts no workers or Wasm.
import { transfer, validTicket } from "./protocol.js";

const occupied = new WeakSet();
export function mount({container,assets,connection,theme="auto",onError}) {
  const url=new URL(assets,document.baseURI);
  if (url.origin!==location.origin || url.origin==="null" || url.search || url.hash ||
      !["auto","light","dark"].includes(theme)) throw Error("Choose a local same-origin viewer directory and valid theme.");
  if (!container?.isConnected || occupied.has(container)) throw Error("Choose a connected, unoccupied container.");
  if (!connection?.port || !validTicket(connection.ticket)) throw Error("Authorize a fresh v1 inspection session.");
  const frame=document.createElement("iframe");
  frame.title="Relatitor inspector";
  frame.style.cssText="display:block;width:100%;height:100%;border:0";
  if (theme!=="auto") frame.style.colorScheme=theme;
  if (!url.pathname.endsWith("/")) url.pathname+="/";
  frame.src=new URL("index.html#inspect",url).href;
  const origin=url.origin;
  const previous=document.activeElement;
  let disposed=false, offered=false, connected=false;
  const {promise:ready,resolve,reject}=Promise.withResolvers();
  const timeout=setTimeout(()=>fail("Viewer unavailable. Check the asset path, Wasm MIME type and content security policy."),30000);
  function dispose() {
    if (disposed) return;
    disposed=true;
    clearTimeout(timeout);
    removeEventListener("pagehide",dispose);
    removeEventListener("message",receive);
    frame.onerror=null;
    const focused=document.activeElement===frame;
    frame.remove();
    occupied.delete(container);
    connection.port.close();
    connection.revoke?.();
    if (focused && previous?.isConnected) previous.focus();
    if (!connected) reject(Error("Inspector closed."));
  }
  function fail(message) {
    const error=Error(message);
    reject(error);
    dispose();
    onError?.(error);
  }
  function receive(event) {
    if (disposed || event.origin!==origin || event.source!==frame.contentWindow) return;
    if (event.data==="relatitor-awaiting-v1" && !offered) {
      try {
        // Check the loaded document too. A redirect must not receive the grant.
        if (frame.contentWindow.location.href!==frame.src) throw Error();
        offered=true;
        transfer(frame.contentWindow,origin,connection);
      } catch { fail("Connection unavailable. Authorize a new session."); }
    } else if (event.data==="relatitor-attached-v1" && offered && !connected) {
      connected=true;
      clearTimeout(timeout);
      resolve();
    } else if (event.data==="relatitor-unavailable-v1") {
      fail("Inspector disconnected. Verify the local assets and authorize again.");
    }
  }
  occupied.add(container);
  frame.onerror=()=>fail("Inspector blocked. Check iframe permissions and local assets.");
  addEventListener("message",receive);
  addEventListener("pagehide",dispose);
  container.append(frame);
  return Object.freeze({ready,dispose,focus:()=>frame.focus()});
}
