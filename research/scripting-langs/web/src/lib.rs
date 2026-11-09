//! The browser side: a wasm32 engine module (wasm-bindgen, as luna's web build) holding luna-ecs
//! and the World, running one scenario at one scale on
//!
//! - `web-rust`: the Rust systems compiled into the engine module (the web floor),
//! - any other path: a script outside the engine module, called once per chunk through the plain
//!   numeric import `js_chunk` with the columns' addresses in the engine's memory. The worker
//!   decides what runs there: the JavaScript systems on views of the engine's memory, or a
//!   language's wasm module that shares the engine's memory or gets the columns copied in and out.

use ecs_host::{Col, Mode, Script};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/www/link.js")]
extern "C" {
    fn js_chunk(sys: u32, n: u32, p0: u32, p1: u32, p2: u32) -> f64;
    fn js_set_frame(frame: u32, every: u32);
    fn js_echo(x: f64) -> f64;
}

struct Bridge {
    reserved: bool,
}

impl Script for Bridge {
    fn set_frame(&mut self, frame: u32, every: u32) {
        if !self.reserved {
            // Memory growth detaches the views a running script holds; allocating and freeing
            // a reserve once the World is built lets command buffers grow without growing the
            // memory mid-chunk.
            drop(std::hint::black_box(Vec::<u8>::with_capacity(256 << 20)));
            self.reserved = true;
        }
        js_set_frame(frame, every);
    }

    fn chunk(&mut self, sys: u32, n: usize, cols: &[Col]) -> f64 {
        let p = |k: usize| cols.get(k).map_or(0, |c| c.ptr as u32);
        js_chunk(sys, n as u32, p(0), p(1), p(2))
    }
}

/// `get(entity, Pos)` for the JS systems: the Pos's index in a Float32Array over the engine's
/// memory, or -1.
#[wasm_bindgen]
pub fn host_get(lo: u32, hi: u32) -> i32 {
    ecs_host::host_get(lo, hi).map_or(-1, |p| (p as u32 >> 2) as i32)
}

/// `get(entity, Pos)` for wasm scripts: the Pos's byte address in the engine's memory, or 0.
#[wasm_bindgen]
pub fn host_get_addr(lo: u32, hi: u32) -> u32 {
    ecs_host::host_get(lo, hi).map_or(0, |p| p as u32)
}

#[wasm_bindgen]
pub fn host_send(lo: u32, hi: u32, amount: f32) {
    ecs_host::host_send(lo, hi, amount);
}

#[wasm_bindgen]
pub fn host_add(a: f64, b: f64) -> f64 {
    a + b
}

#[wasm_bindgen]
pub fn host_despawn(lo: u32, hi: u32) {
    ecs_host::host_despawn(lo, hi);
}

#[wasm_bindgen]
pub fn host_spawn(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
    ecs_host::host_spawn([a, b, c], [d, e, f]);
}

/// The engine calling the script `n` times through the `js_echo` import; returns ns per call.
#[wasm_bindgen]
pub fn bench_echo(n: u32) -> f64 {
    let t = ecs_host::now_ms();
    let mut x = 0.0;
    for _ in 0..n {
        x = js_echo(std::hint::black_box(x));
    }
    assert_eq!(x, n as f64, "the script's echo returned a wrong sum");
    (ecs_host::now_ms() - t) * 1e6 / n as f64
}

/// Runs `path` on `scenario` at `n` entities and returns the record as JSON.
#[wasm_bindgen]
pub fn run(path: &str, scenario: &str, n: u32) -> String {
    let n = n as usize;
    if path == "web-rust" {
        ecs_host::measure(path, scenario, n, &mut Mode::Rust { par: false })
    } else {
        ecs_host::measure(path, scenario, n, &mut Mode::Script(&mut Bridge { reserved: false }))
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|info| console_error(&info.to_string())));
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = error)]
    fn console_error(s: &str);
}
