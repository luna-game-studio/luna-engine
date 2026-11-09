// Runs one path on one scenario at one scale in a worker, so the page stays responsive while a
// large run takes minutes. Posts back the record (with the engine memory's size) or an error.

import init, * as eng from "./pkg/ecs_web.js";

// Which views each system's terms take: 0 = Float32Array, 1 = Uint32Array (see `systems.js`).
const KINDS = [[0, 0], [1, 0, 0], [0, 0], [0, 0], [0, 1], [0], [0], [0, 1], [1, 0], [1, 0], [1, 0], [1, 0, 0]];

onmessage = async ({ data }) => {
  try {
    // The JS systems as a global script: their functions become globals.
    (0, eval)(await (await fetch("systems.js")).text());
    const wasm = await init();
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
    const rec = JSON.parse(eng.run(data.path, data.scen, data.n));
    rec.wasm_bytes = wasm.memory.buffer.byteLength;
    postMessage({ rec });
  } catch (e) {
    postMessage({ error: String((e && e.stack) || e) });
  }
};
