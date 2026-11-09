//! The browser harness's engine side: a wasm32 module (built with wasm-bindgen, like luna's web
//! build) that owns the columns and runs the suite against
//!
//! - compiled Rust inside the engine module (the floor),
//! - the Rust guest in wasmi inside the engine module (luna's wasm host today),
//! - QuickJS-NG, Rhai and Boa compiled into the engine module (interpreters in wasm),
//! - the Rust guest as its own WebAssembly instance, compiled by the browser's JIT, reached
//!   through JS glue (chunks, frames, and callbacks either through `js_sys::Function` or through
//!   a plain numeric import, `www/link.js`), with its `host_add` import bound straight to the
//!   engine's export,
//! - JavaScript run by the browser's engine, reading and writing the columns in the engine's
//!   memory through Float32Array views, without copies.
//!
//! Each `run_*` returns the records as JSON lines.

use bench_core::{Runtime, reference};
use js_sys::Function;
use wasm_bindgen::prelude::*;

fn lines(records: Vec<bench_core::Record>) -> String {
    records
        .iter()
        .map(|r| r.json())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The function every guest and script calls `host_add`; JS and the guest import it directly.
#[wasm_bindgen]
pub fn host_add(a: i32, b: i32) -> i32 {
    reference::host_add(a, b)
}

extern "C" fn host_add_ptr(a: i32, b: i32) -> i32 {
    reference::host_add(a, b)
}

extern "C" fn cb_ptr(x: i32) -> i32 {
    x + 1
}

struct EngineRust {
    gc: reference::Gc,
}

impl Runtime for EngineRust {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        reference::integrate(pos, vel, n, dt);
    }
    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        reference::mandel(std::hint::black_box(w), h, maxit)
    }
    fn host_loop(&mut self, n: i32) -> i64 {
        let f: extern "C" fn(i32, i32) -> i32 = std::hint::black_box(host_add_ptr);
        let mut s = 0;
        for _ in 0..n {
            s = f(s, 1);
        }
        s as i64
    }
    fn callbacks(&mut self, n: i32) -> i64 {
        let f: extern "C" fn(i32) -> i32 = std::hint::black_box(cb_ptr);
        (0..n).map(|i| f(i) as i64).sum()
    }
    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.gc.frame(frame)
    }
}

#[wasm_bindgen]
pub fn run_engine_rust(only: Option<String>) -> String {
    let mut rt = EngineRust {
        gc: Default::default(),
    };
    lines(bench_core::run("web-engine-rust", &mut rt, only.as_deref()))
}

#[cfg(feature = "wasmi")]
#[wasm_bindgen]
pub fn run_wasmi(guest: &[u8], fuel: bool, only: Option<String>) -> String {
    let (mut rt, ms) = bench_core::timed(|| rt_wasmi::Wasmi::new(guest, fuel));
    let name = match (fuel, cfg!(target_feature = "tail-call")) {
        (true, false) => "web-wasmi-fuel",
        (false, false) => "web-wasmi-none",
        (true, true) => "web-wasmi-fuel-tailcall",
        (false, true) => "web-wasmi-none-tailcall",
    };
    with_startup(name, ms, bench_core::run(name, &mut rt, only.as_deref()))
}

#[cfg(feature = "rhai")]
#[wasm_bindgen]
pub fn run_rhai(only: Option<String>) -> String {
    let (mut rt, ms) = bench_core::timed(rt_rhai::Rhai::new);
    with_startup("web-rhai", ms, bench_core::run("web-rhai", &mut rt, only.as_deref()))
}

#[cfg(feature = "boa")]
#[wasm_bindgen]
pub fn run_boa(only: Option<String>) -> String {
    let (mut rt, ms) = bench_core::timed(rt_boa::Boa::new);
    with_startup("web-boa", ms, bench_core::run("web-boa", &mut rt, only.as_deref()))
}

#[cfg(feature = "quickjs")]
#[wasm_bindgen]
pub fn run_quickjs(only: Option<String>) -> String {
    let (rt, ms) = bench_core::timed(rt_quickjs::Qjs::new);
    let mut rt = rt.unwrap();
    with_startup("web-quickjs", ms, bench_core::run("web-quickjs", &mut rt, only.as_deref()))
}

/// Times each TypeScript stripper compiled into the module on `src`, `reps` times after 5
/// warm-up runs.
#[cfg(any(feature = "ts-oxc", feature = "ts-swc"))]
#[wasm_bindgen]
pub fn run_ts(src: String, reps: u32) -> String {
    let mut out = Vec::new();
    for (name, f) in bench_ts::strippers() {
        let _ = bench_ts::time(f, &src, 5, bench_core::now_ms);
        let line = match bench_ts::time(f, &src, reps as usize, bench_core::now_ms) {
            Ok((samples, js)) => {
                let ok = bench_ts::check(&js);
                let note = format!(
                    "{} bytes -> {} bytes; {}",
                    src.len(),
                    js.len(),
                    ok.as_ref().err().map_or("checked", |e| e.as_str())
                );
                bench_ts::record(&format!("web-{name}"), &samples, ok.is_ok(), &note)
            }
            Err(e) => bench_ts::record(&format!("web-{name}"), &[], false, &e),
        };
        out.push(line);
    }
    out.join("\n")
}

/// The guest rewritten to meter itself (an exported `luna_fuel` global), as the engine module
/// would rewrite a wasm module before handing it to the browser. Returns the bytes; the time the
/// rewrite took (best of `reps`) is in `last_instrument_ms`.
#[cfg(feature = "fuel")]
#[wasm_bindgen]
pub fn instrument(guest: &[u8], reps: u32) -> Result<Vec<u8>, String> {
    let mut best = f64::MAX;
    let mut out = Vec::new();
    for _ in 0..reps.max(1) {
        let t = bench_core::now_ms();
        out = bench_fuel::instrument(guest)?;
        best = best.min(bench_core::now_ms() - t);
    }
    LAST_INSTRUMENT_MS.with(|c| c.set(best));
    Ok(out)
}

#[cfg(feature = "fuel")]
thread_local! {
    static LAST_INSTRUMENT_MS: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

#[cfg(feature = "fuel")]
#[wasm_bindgen]
pub fn last_instrument_ms() -> f64 {
    LAST_INSTRUMENT_MS.with(|c| c.get())
}

/// `scripts/mathbits.js` run by QuickJS-NG compiled into the engine module.
#[cfg(feature = "quickjs")]
#[wasm_bindgen]
pub fn quickjs_mathbits() -> String {
    rt_quickjs::mathbits()
}

fn with_startup(name: &str, ms: f64, mut records: Vec<bench_core::Record>) -> String {
    records.insert(
        0,
        bench_core::Record {
            runtime: name.into(),
            bench: "startup",
            unit: "ms",
            samples: vec![ms],
            ok: true,
            note: "create the VM and load the bench code".into(),
        },
    );
    lines(records)
}

/// A runtime whose operations are JS functions: either the bench script itself (the JS path)
/// or glue that drives the guest's own WebAssembly instance (the browser-JIT wasm path).
struct JsRt {
    /// `(n, dt, pos_ptr, vel_ptr)`: byte offsets of the chunk's columns in engine memory.
    integrate: Function,
    mandel: Function,
    host_loop: Function,
    /// Calls the script or guest `cb` once: `(x) -> x + 1`.
    cb: Function,
    gc: Function,
    /// Callbacks through the plain import `guest_cb` (numbers only, no `JsValue`s) instead of
    /// `js_sys::Function::call1`.
    direct: bool,
}

fn num(v: Result<JsValue, JsValue>) -> f64 {
    v.unwrap().as_f64().unwrap()
}

impl Runtime for JsRt {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        let args = js_sys::Array::of4(
            &(n as u32).into(),
            &dt.into(),
            &(pos.as_mut_ptr() as u32).into(),
            &(vel.as_ptr() as u32).into(),
        );
        self.integrate.apply(&JsValue::NULL, &args).unwrap();
    }
    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        num(self
            .mandel
            .call3(&JsValue::NULL, &w.into(), &h.into(), &maxit.into())) as i64
    }
    fn host_loop(&mut self, n: i32) -> i64 {
        num(self.host_loop.call1(&JsValue::NULL, &n.into())) as i64
    }
    fn callbacks(&mut self, n: i32) -> i64 {
        if self.direct {
            // SAFETY: a plain import of numbers.
            return (0..n).map(|i| unsafe { guest_cb(i) } as i64).sum();
        }
        let mut sum = 0i64;
        for i in 0..n {
            sum += num(self.cb.call1(&JsValue::NULL, &i.into())) as i64;
        }
        sum
    }
    fn gc_frame(&mut self, frame: i32) -> f64 {
        num(self.gc.call1(&JsValue::NULL, &frame.into()))
    }
}

/// Runs the suite through JS functions in `ops` (`integrate`, `mandel`, `host_loop`, `cb`,
/// `gc_frame`). With `direct`, callbacks go through the import `guest_cb`, which calls
/// `globalThis.__guest_cb`.
#[wasm_bindgen]
pub fn run_js(name: String, ops: JsValue, direct: bool, only: Option<String>) -> String {
    let get = |k: &str| -> Function {
        js_sys::Reflect::get(&ops, &k.into())
            .unwrap()
            .dyn_into()
            .unwrap_or_else(|_| panic!("ops.{k} is not a function"))
    };
    let mut rt = JsRt {
        integrate: get("integrate"),
        mandel: get("mandel"),
        host_loop: get("host_loop"),
        cb: get("cb"),
        gc: get("gc_frame"),
        direct,
    };
    lines(bench_core::run(&name, &mut rt, only.as_deref()))
}

#[wasm_bindgen(module = "/www/link.js")]
extern "C" {
    /// `globalThis.__guest_cb(x)`: the script's or guest's `cb`.
    fn guest_cb(x: i32) -> i32;
}

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook_set();
}

fn console_error_panic_hook_set() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info.to_string();
        web_sys_console_error(&msg);
    }));
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn web_sys_console_error(s: &str);
}
