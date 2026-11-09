// Runs one path on one scenario at one scale: `?path=web-rust|web-js|web-quickjs&scen=..&n=..`,
// in a module worker (`worker.js`). The record lands in `window.__result`; for the `gc` run it
// also gets the page's JS memory (`measureUserAgentSpecificMemory`, workers included). The
// title becomes `done` or `error`.

const params = new URLSearchParams(location.search);
const log = (s) => { document.getElementById("log").textContent += s + "\n"; };

async function main() {
  const worker = new Worker("worker.js", { type: "module" });
  const msg = await new Promise((resolve, reject) => {
    worker.onmessage = (e) => resolve(e.data);
    worker.onerror = (e) => reject(new Error(e.message || "worker error"));
    worker.postMessage({ path: params.get("path"), scen: params.get("scen"), n: Number(params.get("n")) });
  });
  if (msg.error) throw new Error(msg.error);
  const rec = msg.rec;
  rec.js_heap_bytes = null;
  if (params.get("scen") === "gc" && performance.measureUserAgentSpecificMemory) {
    const m = await performance.measureUserAgentSpecificMemory();
    rec.js_heap_bytes = m.breakdown.filter((b) => b.types.includes("JavaScript")).reduce((s, b) => s + b.bytes, 0);
    rec.ua_memory_bytes = m.bytes;
  }
  worker.terminate();
  globalThis.__result = rec;
  log(JSON.stringify(rec).slice(0, 2000));
  document.title = "done";
}

main().catch((e) => {
  globalThis.__error = String((e && e.stack) || e);
  log(globalThis.__error);
  document.title = "error";
});
