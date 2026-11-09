// Runs the suite in the browser against every path the engine module offers; see
// `web/src/lib.rs`. `?rt=a,b` picks paths (engine-rust, js, wasm-jit, wasmi, quickjs, rhai, boa),
// `?only=a,b` picks benchmarks. Results land in `window.__results`; the title becomes `done`.

const params = new URLSearchParams(location.search);
// `?pkg=pkg-tc` loads the engine module built with wasm tail calls.
const eng = await import(`./${params.get("pkg") || "pkg"}/bench_web.js`);
const init = eng.default;
const only = params.get("only") || undefined;
const which = (params.get("rt") || "all").split(",");
const has = (k) => which.includes("all") || which.includes(k);
const out = [];
const log = (s) => { document.getElementById("log").textContent += s + "\n"; };
const push = (s) => {
  for (const l of s.split("\n")) if (l) out.push(JSON.parse(l));
  log(s);
};
const yieldToBrowser = () => new Promise((r) => setTimeout(r, 50));

async function main() {
  const wasm = await init();
  const guestBytes = new Uint8Array(await (await fetch("guest.wasm")).arrayBuffer());

  if (has("engine-rust")) { push(eng.run_engine_rust(only)); await yieldToBrowser(); }

  if (has("js")) {
    // The script reads and writes the engine's columns in place through views on its memory.
    globalThis.host_add = wasm.host_add;
    let bound = null;
    const ops = {
      integrate: (n, dt, pp, vp) => {
        if (bound !== wasm.memory.buffer) {
          bound = wasm.memory.buffer;
          set_cols(new Float32Array(bound), new Float32Array(bound));
        }
        integrate(n, dt, pp >>> 2, vp >>> 2);
      },
      mandel, host_loop, cb, gc_frame,
    };
    push(eng.run_js("web-js", ops, false, only));
    if (!only || only.split(",").includes("callback")) {
      globalThis.__guest_cb = cb;
      push(eng.run_js("web-js-import", ops, true, "callback"));
    }
    await yieldToBrowser();
  }

  // Glue that drives a guest instance: chunks are copied between the two memories.
  const guestOps = (g) => ({
    integrate: (n, dt, pp, vp) => {
      const len = 12 * n;
      const base = g.alloc(2 * len);
      const gm = new Uint8Array(g.memory.buffer);
      const em = new Uint8Array(wasm.memory.buffer);
      gm.set(em.subarray(pp, pp + len), base);
      gm.set(em.subarray(vp, vp + len), base + len);
      g.integrate(n, base, base + len, dt);
      new Uint8Array(wasm.memory.buffer).set(new Uint8Array(g.memory.buffer, base, len), pp);
    },
    mandel: (w, h, m) => Number(g.mandel(w, h, m)),
    host_loop: (n) => Number(g.host_loop(n)),
    cb: (x) => g.cb(x),
    gc_frame: (f) => g.gc_frame(f),
  });

  if (has("wasm-jit")) {
    // The guest as its own instance: the browser compiles it; its import is the engine's export.
    const t0 = performance.now();
    const { instance } = await WebAssembly.instantiate(guestBytes, { env: { host_add: wasm.host_add } });
    const startup = performance.now() - t0;
    const g = instance.exports;
    globalThis.__guest_cb = g.cb;
    out.push({ runtime: "web-wasm-jit", bench: "startup", unit: "ms", ok: true,
      note: "WebAssembly.instantiate of the guest bytes", samples: [startup] });
    push(eng.run_js("web-wasm-jit", guestOps(g), false, only));
    if (!only || only.split(",").includes("callback")) {
      push(eng.run_js("web-wasm-jit-import", guestOps(g), true, "callback"));
    }
    await yieldToBrowser();
  }

  if (has("wasm-jit-fuel")) {
    // The guest rewritten by the engine module to meter itself (`luna_fuel`), then compiled by
    // the browser like the plain guest.
    const metered = eng.instrument(guestBytes, 5);
    out.push({ runtime: "web-fuel-inject", bench: "instrument", unit: "ms", ok: true,
      note: `guest ${guestBytes.length} -> ${metered.length} bytes, best of 5`,
      samples: [eng.last_instrument_ms()] });
    const t0 = performance.now();
    const { instance } = await WebAssembly.instantiate(metered, { env: { host_add: wasm.host_add } });
    const startup = performance.now() - t0;
    const g = instance.exports;
    g.luna_fuel.value = 1000n;
    let limited = false;
    try { g.mandel(128, 128, 100); } catch (e) { limited = g.luna_fuel.value < 0n; }
    out.push({ runtime: "web-wasm-jit-fuel", bench: "fuel_trap", unit: "", ok: limited,
      note: "mandel with 1000 fuel traps with the counter below zero", samples: [limited ? 1 : 0] });
    g.luna_fuel.value = 1n << 62n;
    globalThis.__guest_cb = g.cb;
    out.push({ runtime: "web-wasm-jit-fuel", bench: "startup", unit: "ms", ok: true,
      note: "WebAssembly.instantiate of the metered guest bytes", samples: [startup] });
    push(eng.run_js("web-wasm-jit-fuel", guestOps(g), false, only));
    if (!only || only.split(",").includes("callback")) {
      push(eng.run_js("web-wasm-jit-fuel-import", guestOps(g), true, "callback"));
    }
    const left = g.luna_fuel.value;
    out.push({ runtime: "web-wasm-jit-fuel", bench: "fuel_spent", unit: "fuel", ok: true,
      note: "fuel the whole suite spent", samples: [Number((1n << 62n) - left)] });
    await yieldToBrowser();
  }

  if (has("ts")) {
    const src = await (await fetch("turret.ts")).text();
    push(eng.run_ts(src, 100));
    await yieldToBrowser();
  }

  if (has("mathbits")) {
    // The page's JS engine and QuickJS-NG in the engine module run the same check.
    out.push({ runtime: "web-js", bench: "mathbits", unit: "", ok: true, samples: [0],
      note: mathbits() });
    out.push({ runtime: "web-quickjs", bench: "mathbits", unit: "", ok: true, samples: [0],
      note: eng.quickjs_mathbits() });
    await yieldToBrowser();
  }

  if (has("wasmi")) {
    push(eng.run_wasmi(guestBytes, true, only));
    await yieldToBrowser();
    push(eng.run_wasmi(guestBytes, false, only));
    await yieldToBrowser();
  }
  if (has("luau-web")) {
    // The official Luau web build (Luau compiled to wasm by Emscripten, release 0.746). It has
    // no host bindings, so the script times itself and prints its records.
    const src = (await (await fetch("bench.luau")).text()) + "\n" +
      (await (await fetch("web_driver.luau")).text());
    const lines = [];
    const t0 = performance.now();
    await new Promise((resolve, reject) => {
      globalThis.Module = {
        print: (s) => lines.push(s),
        printErr: (s) => lines.push("ERR " + s),
        onRuntimeInitialized: resolve,
      };
      const s = document.createElement("script");
      s.src = "vendor/Luau.Web.js";
      s.onerror = reject;
      document.head.appendChild(s);
    });
    out.push({ runtime: "web-luau-official", bench: "startup", unit: "ms", ok: true,
      note: "load and instantiate Luau.Web.js (4.3 MB, wasm inlined)", samples: [performance.now() - t0] });
    const heap = globalThis.Module.HEAPU8 ? globalThis.Module.HEAPU8.length : -1;
    let err;
    try {
      err = globalThis.Module.ccall("executeScript", "string", ["string"], [src]);
    } catch (e) {
      err = String(e);
    } finally {
      for (const l of lines) {
        if (l.startsWith("{")) {
          const r = JSON.parse(l);
          r.runtime = "web-luau-official";
          r.ok = true;
          r.note += `; heap ${heap} bytes`;
          out.push(r);
        }
      }
    }
    log(`heap ${heap}\n` + lines.join("\n") + (err ? "\nluau error: " + err : ""));
    if (err) out.push({ runtime: "web-luau-official", bench: "error", unit: "", ok: false,
      note: `heap ${heap} bytes: ${err}`.slice(0, 300), samples: [0] });
    await yieldToBrowser();
  }
  if (has("quickjs")) { push(eng.run_quickjs(only)); await yieldToBrowser(); }
  if (has("rhai")) { push(eng.run_rhai(only)); await yieldToBrowser(); }
  if (has("boa")) { push(eng.run_boa(only)); await yieldToBrowser(); }

  globalThis.__results = out;
  document.title = "done";
}

main().catch((e) => {
  globalThis.__error = String((e && e.stack) || e);
  log(globalThis.__error);
  document.title = "error";
});
