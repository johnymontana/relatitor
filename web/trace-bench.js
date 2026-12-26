// Informational only. Never gate a release on local wall-clock comparisons.
import { sdkPage } from "./sdk-server.test.js";
import { cpus,platform } from "node:os";
const cleanup = [];
const page = await sdkPage({after:task => cleanup.unshift(task)});
try {
  const report = await page.evaluate(async () => {
    const {appWorker} = await import("./sdk-host.test.js");
    const {createRegistry} = await import("./sdk.js");
    const {connect} = await import("./protocol.js");
    const worker = await appWorker();
    const registry = createRegistry();
    const handle = registry.register({name:"Books",kind:"memory",port:worker.port,trace:true});
    const grant = registry.enable({app:"trace",origin:location.origin});
    const client = connect(grant.port,grant.ticket);
    let rows = 0;
    client.subscribe(m => { if (m.type === "trace") rows += m.event.rows; });
    await client.ready;
    const median = times => times.sort((a,b)=>a-b)[Math.floor(times.length/2)];
    const off = [], on = [];
    const trial = async enabled => {
      if (enabled) handle.trace.start(); else handle.trace.revoke();
      await client.read(handle.source,"RETURN 1");
      const {elapsed,total} = await worker.call("readMany",24);
      if (total !== 24) throw Error("Missing read result");
      return elapsed/24;
    };
    try {
      await trial(false);
      await trial(true);
      for (let round=0;round<11;round++) {
        for (const enabled of [round % 2 === 0,round % 2 !== 0]) {
          (enabled ? on : off).push(await trial(enabled));
        }
      }
      handle.trace.revoke();
      await client.read(handle.source,"RETURN 1");
      return {browser:navigator.userAgent,offMs:median(off),onMs:median(on),observedRows:rows};
    } finally {
      registry.dispose();
      await worker.close();
    }
  });
  console.log({cpu:cpus()[0].model,platform:platform(),...report});
} finally {
  for (const task of cleanup) await task();
}
