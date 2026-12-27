import { createRegistry } from "./sdk.js";
import { mount } from "../embed/embed.js";
const el = id => document.getElementById(id);
const registry=createRegistry();
const writer=new Worker("./owner.js",{type:"module"});
let inspector;
writer.onerror=()=>{el("state").textContent="Check worker assets.";};
writer.onmessage=({data:{port,count}})=>{
  if (port) {
    registry.register({name:"Orders",kind:"memory",port});
    el("enable").disabled=el("add").disabled=false;
  }
  el("state").textContent=count+" orders";
};
el("add").onclick=()=>writer.postMessage("add");
el("enable").onclick=async ()=>{
  el("enable").disabled=true;
  const connection=registry.enable({origin:location.origin,app:"Orders example"});
  inspector=mount({container:el("inspector"),assets:"../embed/viewer/",connection});
  el("close").disabled=false;
  try { await inspector.ready; }
  catch (error) { el("state").textContent=error.message; closeInspector(); }
};
function closeInspector() {
  inspector?.dispose();
  inspector=null;
  el("close").disabled=true;
  el("enable").disabled=false;
  el("enable").focus();
}
el("close").onclick=closeInspector;
addEventListener("pagehide",()=>{closeInspector();registry.dispose();writer.terminate();});
