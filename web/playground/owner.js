// Only this synthetic app owns these fixed writes and transaction controls.
// The inspection bridge sees neither the app RPC nor the database handle.
import init, {RelateDb} from "./writer/relate.js";
import {isWasmTrap} from "./writer/trap.js";
import engine, {binding_params,binding_result} from "../embed/viewer/dist/engine.js";
import {createOwner} from "./sdk.js";

let owner, role, retrieval;
async function run(text,params={},execute=owner.execute) {
  const envelope=JSON.parse(await execute(text,JSON.stringify(params)));
  if (envelope.error) throw Error("Demo statement failed.");
  return envelope.rows;
}
const record = id => run("MATCH (e:Evidence {key:$key}) CREATE (r:Retrieval {name:$id})-[:USED]->(e)",
  {key:"E-17",id:"Retrieval "+id});
async function seed() {
  retrieval=0;
  const params={key:"C-17",evidence:"E-17",value:role==="Knowledge"?"Friday":"Thursday"};
  if (role==="Knowledge") {
    await run("CREATE (e:Evidence {key:$evidence,name:'Release memo'})<-[:CITES]-" +
      "(c:Claim {key:$key,name:'Launch',day:$value})",params);
  } else {
    await run("CREATE (c:Claim {key:$key,name:'Launch',day:$value})-[:CITES]->" +
      "(:Evidence {key:$evidence,name:'Release memo'})",params);
  }
  if (role==="Conversation") {
    await run("MATCH (e:Evidence) CREATE (:Claim {key:$key,name:'Echo',day:$value})-[:CITES]->(e)",params);
    await record(++retrieval);
  }
}

async function act({op,name,kind,store}) {
  switch (op) {
    case "open":
      role=name;
      await Promise.all([init(),engine()]);
      owner=await createOwner({kind,name:store,RelateDb,isWasmTrap,binding_params,binding_result});
      await seed();
      return owner.connect();
    case "stage":
      await owner.begin();
      try { await run("MATCH (c:Claim {key:$key}) SET c.day=$value",{key:"C-17",value:"Friday"}); }
      catch (e) { await owner.rollback(); throw e; }
      return;
    case "commit": return owner.commit();
    case "rollback": return owner.rollback();
    case "failure": return !!JSON.parse(await owner.execute("RETURN +","{}")).error;
    case "retrieve":
      return (await run("MATCH (c:Claim {key:$key})-[:CITES]->(e:Evidence) RETURN e.key AS evidence, c.day AS day LIMIT 1",
        {key:"C-17"},owner.read))[0];
    case "record": await record(++retrieval); return retrieval;
    case "reset": await owner.reset(); return seed();
    case "dispose": return owner.dispose();
    default: throw Error("Unknown demo action");
  }
}
self.onmessage=async ({data,ports:[response]})=>{
  try {
    const value=await act(data);
    response.postMessage({value},value instanceof MessagePort?[value]:[]);
  } catch { response.postMessage({error:true}); }
  finally { response.close(); }
};
