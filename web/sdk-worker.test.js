// Trusted host test RPC. The inspector gets only owner.connect()'s read port.
import init, { RelateDb } from "./writer/relate.js";
import { isWasmTrap } from "./writer/trap.js";
import engine, { binding_params, binding_result } from "./dist/engine.js";
import { createOwner } from "./sdk.js";

let owner;
self.onmessage = async ({data:{op,args}, ports:[reply]}) => {
  try {
    if (op === "open") {
      const {deny, trap, ...options} = args[0];
      await Promise.all([init(),engine()]);
      owner = await createOwner({...options, RelateDb, isWasmTrap, binding_params,
        binding_result:trap ? () => { throw new WebAssembly.RuntimeError("fixture"); } : binding_result,
        allow:request => !deny || !request.statement.includes(deny)});
    }
    if (op === "open" || op === "reconnect") {
      const port = owner.connect();
      reply.postMessage({value:port}, [port]);
    } else if (op === "readMany") {
      const start = performance.now();
      let total = 0;
      for (let i = 0; i < args[0]; i++) {
        total += JSON.parse(await owner.execute("RETURN 1 AS n")).rows[0].n;
      }
      reply.postMessage({value:{elapsed:performance.now()-start,total}});
    } else {
      reply.postMessage({value:await owner[op](...args)});
    }
  } catch (error) {
    reply.postMessage({error:String(error)});
  } finally {
    reply.close();
  }
};
