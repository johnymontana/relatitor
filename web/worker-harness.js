// Install before navigation. Count snapshot workers only, even on a page that
// starts other workers. Keep the real Worker and hold only incoming replies.
// Tests can then pick a delivery order without guessing a timeout.
export async function installWorkerHarness(page) {
  await page.addInitScript(() => {
    const slots = [];
    const counters = {
      opens: 0, reads: 0,
      created: 0, active: 0, peak: 0, terminated: 0,
      hold(i) { slots[i].held = true; },
      pending(i) { return slots[i].replies.length; },
      release(i, offset = 0, transform = data => data) {
        const slot = slots[i];
        const [data] = slot.replies.splice(offset, 1);
        if (!data) throw new Error("No held reply at offset " + offset);
        slot.worker.dispatchEvent(new MessageEvent("message", { data:transform(data) }));
      },
      resume(i) {
        slots[i].held = false;
        while (this.pending(i)) this.release(i);
      },
      disconnect(i) {
        const { worker } = slots[i];
        worker.dispatchEvent(new ErrorEvent("error", { message: "Worker disconnected" }));
      },
    };
    window.workerHarness = counters;
    const NativeWorker = window.Worker;
    window.Worker = class extends NativeWorker {
      constructor(url, options) {
        super(url, options);
        if (!new URL(url, location.href).pathname.endsWith("/worker.js")) return;
        const send = this.postMessage.bind(this);
        this.postMessage = (message, ...args) => {
          if (["stored", "drop", "candidate"].includes(message.action)) counters.opens++;
          if (["run", "wire"].includes(message.action)) counters.reads++;
          return send(message, ...args);
        };
        const slot = { worker: this, replies: [], held: false };
        slots.push(slot);
        counters.created++;
        counters.active++;
        counters.peak = Math.max(counters.peak, counters.active);
        this.addEventListener("message", event => {
          // Synthetic events are previously held replies being released.
          if (slot.held && event.isTrusted) {
            event.stopImmediatePropagation();
            slot.replies.push(event.data);
          }
        }, { capture: true });
        this.terminate = () => {
          if (slot.closed) return;
          slot.closed = true;
          counters.active--;
          counters.terminated++;
          super.terminate();
        };
      }
    };
  });
}

// The ordinary worker test page creates its own Session. Use an empty
// same-origin page so the test owns every worker counted by the harness.
export async function startSessions(page, url, count) {
  await installWorkerHarness(page);
  await page.route(url + "/sessions", route => route.fulfill({
    contentType: "text/html", body: "<!doctype html><title>Worker sessions</title>",
  }));
  await page.goto(url + "/sessions");
  await page.evaluate(async count => {
    const { Session } = await import("./session.js");
    window.sessions = Array.from({ length: count }, () => new Session());
  }, count);
}
