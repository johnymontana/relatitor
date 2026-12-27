// Serve only local build outputs on a loopback origin, under a non-root path.
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { once } from "node:events";
import { extname, resolve, sep } from "node:path";

const mime={".html":"text/html; charset=utf-8",".js":"text/javascript",".wasm":"application/wasm",".css":"text/css",".svg":"image/svg+xml",".woff2":"font/woff2"};
export async function serveFixture(root,port=0) {
  const base=resolve(root)+sep;
  const server=createServer(async (req,res)=>{
    try {
      let path=new URL(req.url,"http://localhost").pathname;
      if (!path.startsWith("/local/")) throw Error();
      if (path.endsWith("/")) path+="index.html";
      const file=resolve(base,decodeURIComponent(path.slice(7)));
      const type=mime[extname(file)];
      if (!file.startsWith(base) || !type) throw Error();
      const content=await readFile(file);
      res.writeHead(200,{"Content-Type":type,"Cache-Control":"no-store","X-Content-Type-Options":"nosniff"});
      res.end(content);
    } catch { res.writeHead(404).end(); }
  });
  server.listen(port,"127.0.0.1");
  await once(server,"listening");
  return {url:"http://127.0.0.1:"+server.address().port+"/local/",close:()=>server.close()};
}
