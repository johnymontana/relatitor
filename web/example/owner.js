import init, {RelateDb} from "./writer/relate.js";
import {isWasmTrap} from "./writer/trap.js";
import engine, {binding_params,binding_result} from "../embed/viewer/dist/engine.js";
import {createOwner} from "./sdk.js";

await Promise.all([init(),engine()]);
const owner=await createOwner({kind:"memory",RelateDb,isWasmTrap,binding_params,binding_result});
let count=0;
async function add() {
  const result=JSON.parse(await owner.execute("CREATE (:Order {name:$name})",JSON.stringify({name:"Order "+(count+1)})));
  if (result.error) throw Error("Order failed.");
  return ++count;
}
await add();
const port=owner.connect();
postMessage({count,port},[port]);
onmessage=async ({data})=>{
  if (data==="add") postMessage({count:await add()});
};
