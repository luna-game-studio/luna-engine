// Runs one path on one scenario at one scale in a worker and posts back the record. Paths:
// - `web-rust`: the Rust systems inside the engine module;
// - `web-js`: the JavaScript systems (`systems.js`) on views of the engine's memory;
// - `web-haxe-js`: the Haxe systems compiled to JavaScript, on views of the engine's memory;
// - `web-<lang>-shared`: a language's wasm module that imports the engine's memory and works on
//   the columns in place; its static data and stack sit in a region the worker reserves at
//   SCRIPT_BASE before the engine allocates anything;
// - `web-<lang>-copy`: the same module with its own memory; the bridge copies each chunk's
//   columns into it and the written columns back.
// The scenario `calls` measures the bridge's call costs instead: the engine calling the script
// (`bench_echo`) and the script calling the engine (`luna_calls`), in ns per call.

import init, * as eng from "./pkg/langs_web.js";

const SCRIPT_BASE = 32 << 20;
const SCRIPT_SIZE = 16 << 20;
const PAGE = 65536;

// Per system, each term's bytes per row and whether the system writes it (the host's `terms`).
// The event reader (10) gets one buffer of 16-byte records through both of its terms.
const TERMS = [
  [[12, 1], [12, 0]],
  [[8, 0], [12, 0], [12, 1]],
  [[12, 0], [12, 1]],
  [[12, 1], [12, 1]],
  [[12, 0], [8, 1]],
  [[12, 1]],
  [[8, 1]],
  [[12, 0], [8, 0]],
  [[8, 0], [12, 1]],
  [[8, 0], [12, 0]],
  [[16, 0]],
];

// Which views the JS systems' terms take: 0 = Float32Array, 1 = Uint32Array.
const KINDS = [[0, 0], [1, 0, 0], [0, 0], [0, 0], [0, 1], [0], [0], [0, 1], [1, 0], [1, 0], [1, 0], [1, 0, 0]];

function median(v) {
  const s = [...v].sort((a, b) => a - b);
  return s[s.length >> 1];
}

// Any import a module asks for that the bridge does not provide traps when called.
function imports(module, env) {
  const out = {};
  for (const imp of WebAssembly.Module.imports(module)) {
    out[imp.module] ??= {};
    if (imp.module === "env" && imp.name in env) {
      out[imp.module][imp.name] = env[imp.name];
    } else if (imp.kind === "function") {
      out[imp.module][imp.name] = () => { throw new Error(`unexpected import ${imp.module}.${imp.name}`); };
    } else {
      throw new Error(`unprovided ${imp.kind} import ${imp.module}.${imp.name}`);
    }
  }
  return out;
}

async function setup(path, wasm) {
  const mem = wasm.memory;
  const stats = { copy_ms: 0, copied_bytes: 0 };
  if (path === "web-rust") return { stats };
  if (path === "web-js") {
    (0, eval)(await (await fetch("systems.js")).text());
    globalThis.host_get = eng.host_get;
    globalThis.host_send = eng.host_send;
    let bound = null, F32 = null, U32 = null;
    const view = (k) => (k === 1 ? U32 : F32);
    globalThis.__set_frame = set_frame;
    globalThis.__echo = (x) => x + 1;
    globalThis.__chunk = (s, n, p0, p1, p2) => {
      if (bound !== mem.buffer) {
        bound = mem.buffer;
        F32 = new Float32Array(bound);
        U32 = new Uint32Array(bound);
        set_scratch(F32);
      }
      const k = KINDS[s];
      return run(s, n, view(k[0]), p0 >>> 2, view(k[1]), p1 >>> 2, view(k[2]), p2 >>> 2);
    };
    return { stats, calls: (n) => { let a = 0; for (let i = 0; i < n; i++) a = eng.host_add(a, 1); return a; } };
  }
  if (path === "web-haxe-js") {
    (0, eval)(await (await fetch("systems_hx.js")).text());
    const S = globalThis.Systems;
    globalThis.luna_host_get = wasm.host_get_addr;
    globalThis.luna_host_send = wasm.host_send;
    globalThis.luna_host_add = wasm.host_add;
    let bound = null;
    globalThis.__set_frame = S.setFrame;
    globalThis.__echo = S.echo;
    globalThis.__chunk = (s, n, p0, p1, p2) => {
      if (bound !== mem.buffer) {
        bound = mem.buffer;
        S.setMemory(bound);
      }
      return S.chunk(s, n, p0, p1, p2);
    };
    return { stats, calls: (n) => S.calls(n) };
  }
  const [, lang, mode] = path.split("-");
  const module = await WebAssembly.compile(await (await fetch(`${lang}-${mode}.wasm`)).arrayBuffer());
  const abort = () => { throw new Error("script aborted"); };
  let inst;
  if (mode === "shared") {
    const cur = mem.buffer.byteLength;
    if (cur > SCRIPT_BASE) throw new Error(`engine memory already ${cur} bytes, above the script region`);
    mem.grow((SCRIPT_BASE + SCRIPT_SIZE - cur) / PAGE);
    inst = await WebAssembly.instantiate(module, imports(module, {
      memory: mem,
      luna_host_get: wasm.host_get_addr,
      luna_host_send: wasm.host_send,
      luna_host_add: wasm.host_add,
      abort,
    }));
    const x = inst.exports;
    globalThis.__chunk = x.luna_chunk;
  } else {
    // The bridge's scratch: pages grown at the end of the script's memory, which the script
    // itself never allocates from. The first 16 bytes hold an entity's Pos for `get`.
    let smem = null, base = 0, cap = 0, S8 = null, E8 = null;
    const ensure = (bytes) => {
      if (bytes + 16 > cap) {
        const pages = Math.ceil((bytes + 16 - cap) / PAGE);
        const old = smem.grow(pages);
        if (cap === 0) base = old * PAGE;
        else if (old * PAGE !== base + cap) throw new Error("script memory grew under the bridge");
        cap += pages * PAGE;
      }
      if (S8 === null || S8.buffer !== smem.buffer) S8 = new Uint8Array(smem.buffer);
      if (E8 === null || E8.buffer !== mem.buffer) E8 = new Uint8Array(mem.buffer);
    };
    inst = await WebAssembly.instantiate(module, imports(module, {
      luna_host_get: (lo, hi) => {
        const a = wasm.host_get_addr(lo, hi);
        if (a === 0) return 0;
        if (E8.buffer !== mem.buffer) E8 = new Uint8Array(mem.buffer);
        S8.set(E8.subarray(a, a + 12), base);
        return base;
      },
      luna_host_send: wasm.host_send,
      luna_host_add: wasm.host_add,
      abort,
    }));
    const x = inst.exports;
    smem = Object.values(x).find((v) => v instanceof WebAssembly.Memory);
    const ptrs = [0, 0, 0], at = [0, 0, 0];
    globalThis.__chunk = (s, n, p0, p1, p2) => {
      const t0 = performance.now();
      const terms = TERMS[s];
      ptrs[0] = p0; ptrs[1] = p1; ptrs[2] = p2;
      let total = 0;
      for (const [size] of terms) total += size * n;
      ensure(total);
      let off = base + 16;
      for (let k = 0; k < terms.length; k++) {
        const bytes = terms[k][0] * n;
        S8.set(E8.subarray(ptrs[k], ptrs[k] + bytes), off);
        at[k] = off;
        off += bytes;
      }
      const t1 = performance.now();
      // The event reader's two terms are one buffer.
      const r = s === 10 ? x.luna_chunk(s, n, at[0], at[0], 0) : x.luna_chunk(s, n, at[0], at[1], at[2]);
      const t2 = performance.now();
      if (E8.buffer !== mem.buffer) E8 = new Uint8Array(mem.buffer);
      if (S8.buffer !== smem.buffer) S8 = new Uint8Array(smem.buffer);
      for (let k = 0; k < terms.length; k++) {
        const bytes = terms[k][0] * n;
        stats.copied_bytes += bytes * (terms[k][1] ? 2 : 1);
        if (terms[k][1]) E8.set(S8.subarray(at[k], at[k] + bytes), ptrs[k]);
      }
      stats.copy_ms += (t1 - t0) + (performance.now() - t2);
      return r;
    };
  }
  const x = inst.exports;
  globalThis.__set_frame = x.luna_set_frame;
  globalThis.__echo = x.luna_echo;
  return { stats, calls: (n) => x.luna_calls(n), bytes: module };
}

onmessage = async ({ data }) => {
  try {
    const wasm = await init();
    const s = await setup(data.path, wasm);
    if (data.scen === "calls") {
      const N = 1_000_000;
      const echo = [], back = [];
      for (let k = 0; k < 7; k++) {
        echo.push(eng.bench_echo(N));
        const t = performance.now();
        const r = s.calls(N);
        back.push((performance.now() - t) * 1e6 / N);
        if (r !== N) throw new Error(`luna_calls returned ${r}`);
      }
      postMessage({ rec: { path: data.path, bench: "calls", echo_ns: median(echo), host_call_ns: median(back) } });
      return;
    }
    const rec = JSON.parse(eng.run(data.path, data.scen, data.n));
    rec.wasm_bytes = wasm.memory.buffer.byteLength;
    rec.copy_ms_per_frame = s.stats.copy_ms / (rec.frames || 1);
    rec.copied_bytes_per_frame = s.stats.copied_bytes / (rec.frames || 1);
    postMessage({ rec });
  } catch (e) {
    postMessage({ error: String((e && e.stack) || e) });
  }
};
