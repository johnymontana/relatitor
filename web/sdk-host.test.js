// Synthetic app only. Never expose call() or the worker to an inspector.
export async function appWorker(options = {}) {
  const worker = new Worker(new URL("./sdk-worker.test.js", import.meta.url), {type:"module"});
  function call(op,...args) {
    return new Promise((resolve,reject) => {
      const {port1,port2} = new MessageChannel();
      const fail = error => { finish(); reject(error); };
      const timer = setTimeout(() => fail(Error("App worker timeout")),60000);
      function finish() {
        clearTimeout(timer);
        port1.close();
        worker.removeEventListener("error",fail);
      }
      worker.addEventListener("error", fail);
      port1.onmessage = ({data}) => {
        finish();
        if (data.error) reject(Error(data.error)); else resolve(data.value);
      };
      worker.postMessage({op,args},[port2]);
    });
  }
  try {
    const port = await call("open",{kind:"memory",...options});
    return {worker, port, call, async close() {
      try { await call("dispose"); } finally { worker.terminate(); }
    }};
  } catch (error) {
    worker.terminate();
    throw error;
  }
}
