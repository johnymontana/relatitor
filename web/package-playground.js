import { cp, rm } from "node:fs/promises";
import "./package-embed.js";
await rm("dist/playground",{force:true,recursive:true});
await cp("playground","dist/playground",{recursive:true});
for (const item of ["writer","sdk.js","protocol.js","sdk-changes.js","sdk-trace.js"]) {
  await cp("dist/example/"+item,"dist/playground/"+item,{recursive:true});
}
await cp("devtools.js","dist/playground/devtools.js");
