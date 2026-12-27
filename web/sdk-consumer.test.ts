import { RelateDb } from "@relate/relate-wasm";
import { isWasmTrap } from "@relate/relate-wasm/trap.js";
import { binding_params, binding_result } from "./dist/engine.js";
import { createOwner, createRegistry } from "./sdk.js";
import { connect } from "./protocol.js";
import { mount } from "./embed.js";
import { connectDevTools } from "./devtools.js";

export async function worker() {
  const owner = await createOwner({kind:"opfs",name:"demo",RelateDb,isWasmTrap,
    binding_params,binding_result,timeoutMs:10000,inspectMs:500,allow:req => req.op === "read"});
  await owner.begin();
  await owner.execute("CREATE (:Book)");
  await owner.rollback();
  return owner.connect();
}

export async function host(port:MessagePort) {
  const registry = createRegistry();
  const handle = registry.register({name:"Books",kind:"opfs",port,explain:false});
  const grant = registry.enable({app:"Host",origin:location.origin});
  const client = connect(grant.port,grant.ticket);
  await client.ready;
  await client.read(handle.source,"RETURN 1");
  // @ts-expect-error The inspector cannot change access mode.
  await client.read(handle.source,"RETURN 1","{}",{readOnly:false});
  grant.revoke();
  registry.unregister(handle.source);
  registry.dispose();
}

export async function review(registry:ReturnType<typeof createRegistry>, container:HTMLElement) {
  const connection = registry.enable({app:"Review",origin:location.origin});
  const inspector = mount({container,assets:new URL("./viewer/",location.href),connection,theme:"auto"});
  try {
    await inspector.ready;
    inspector.focus();
  } finally {
    inspector.dispose();
  }
}

export async function pair(registry:ReturnType<typeof createRegistry>, extensionId:string) {
  const link = connectDevTools({app:"Review",registry,extensionId});
  await link.ready;
  link.revoke();
  await link.closed;
}
