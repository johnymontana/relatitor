// Local development artifacts. The example's writable binding never goes
// into the viewer or the embed package.
import { cp, mkdir, rm, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL(".",import.meta.url)));
for (const dir of ["dist/embed","dist/example"]) {
  await rm(dir,{force:true,recursive:true});
  await mkdir(dir,{recursive:true});
}
for (const name of ["protocol.js","protocol.d.ts","embed.js","embed.d.ts"]) await cp(name,"dist/embed/"+name);
await cp("dist/site","dist/embed/viewer",{recursive:true});
await writeFile("dist/embed/package.json",JSON.stringify({
  name:"@relatitor/inspector",version:"0.3.1",private:true,type:"module",main:"./embed.js",types:"./embed.d.ts",
},null,2)+"\n");
await cp("example","dist/example",{recursive:true});
for (const file of ["sdk.js","protocol.js","sdk-changes.js","sdk-trace.js"]) await cp(file,"dist/example/"+file);
await cp("node_modules/@relate/relate-wasm","dist/example/writer",{recursive:true});
