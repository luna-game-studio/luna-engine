// Runs one path on one scenario at one scale: `?path=web-rust|web-js|web-quickjs&scen=..&n=..`.
// The record lands in `window.__result`, with the engine memory's size and the JS heap; the
// title becomes `done` or `error`.

const params = new URLSearchParams(location.search);
const eng = await import("./pkg/ecs_web.js");
const log = (s) => { document.getElementById("log").textContent += s + "\n"; };

// Which views each system's terms take: 0 = Float32Array, 1 = Uint32Array (see `systems.js`).
const KINDS = [[0, 0], [1, 0, 0], [0, 0], [0, 0], [0, 1], [0], [0], [0, 1], [1, 0], [1, 0], [1, 0], [1, 0, 0]];

async function main() {
  const wasm = await eng.default();
  globalThis.host_get = eng.host_get;
  globalThis.host_send = eng.host_send;
  globalThis.host_spawn = eng.host_spawn;
  globalThis.host_despawn = eng.host_despawn;
  let bound = null, F32 = null, U32 = null;
  const view = (k) => (k === 1 ? U32 : F32);
  globalThis.__chunk = (s, n, p0, p1, p2) => {
    if (bound !== wasm.memory.buffer) {
      bound = wasm.memory.buffer;
      F32 = new Float32Array(bound);
      U32 = new Uint32Array(bound);
      set_scratch(F32);
    }
    const k = KINDS[s];
    const r = run(s, n, view(k[0]), p0 >>> 2, view(k[1]), p1 >>> 2, view(k[2]), p2 >>> 2);
    if (bound !== wasm.memory.buffer) throw new Error("engine memory grew during a JS chunk");
    return r;
  };
  const rec = JSON.parse(eng.run(params.get("path"), params.get("scen"), Number(params.get("n"))));
  rec.wasm_bytes = wasm.memory.buffer.byteLength;
  rec.js_heap_bytes = performance.memory ? performance.memory.usedJSHeapSize : null;
  globalThis.__result = rec;
  log(JSON.stringify(rec).slice(0, 2000));
  document.title = "done";
}

main().catch((e) => {
  globalThis.__error = String((e && e.stack) || e);
  log(globalThis.__error);
  document.title = "error";
});
