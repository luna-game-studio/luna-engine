//! The browser side of the large-scale ECS bench: a wasm32 engine module (wasm-bindgen, as
//! luna's web build) holding luna-ecs and the World, running one scenario at one scale on
//!
//! - `web-rust`: the Rust systems compiled into the engine module (the web floor, and the
//!   path of source modules linked statically into the engine),
//! - `web-js`: the JavaScript systems on the browser's JS engine; each chunk is one call of
//!   the plain numeric import `js_chunk` with the columns' addresses, and the script reads and
//!   writes the engine's memory in place through typed arrays over it,
//! - `web-quickjs`: the JavaScript systems on QuickJS-NG compiled into the engine module.

use ecs_host::{Col, Mode, Script};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/www/link.js")]
extern "C" {
    fn js_chunk(sys: u32, n: u32, p0: u32, p1: u32, p2: u32) -> f64;
    fn js_set_frame(frame: u32, every: u32);
}

struct Js {
    reserved: bool,
}

impl Script for Js {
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

/// `get(entity, Pos)` for JS: the Pos's index in a Float32Array over the engine's memory, or -1.
#[wasm_bindgen]
pub fn host_get(lo: u32, hi: u32) -> i32 {
    ecs_host::host_get(lo, hi).map_or(-1, |p| (p as u32 >> 2) as i32)
}

#[wasm_bindgen]
pub fn host_send(lo: u32, hi: u32, amount: f32) {
    ecs_host::host_send(lo, hi, amount);
}

#[wasm_bindgen]
pub fn host_despawn(lo: u32, hi: u32) {
    ecs_host::host_despawn(lo, hi);
}

#[wasm_bindgen]
pub fn host_spawn(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
    ecs_host::host_spawn([a, b, c], [d, e, f]);
}

/// Runs `path` on `scenario` at `n` entities and returns the record as JSON.
#[wasm_bindgen]
pub fn run(path: &str, scenario: &str, n: u32) -> String {
    let n = n as usize;
    match path {
        "web-rust" => ecs_host::measure(path, scenario, n, &mut Mode::Rust { par: false }),
        "web-js" => {
            let mut js = Js { reserved: false };
            ecs_host::measure(path, scenario, n, &mut Mode::Script(&mut js))
        }
        "web-quickjs" => {
            let mut q = ecs_rt_quickjs::Qjs::new();
            ecs_host::measure(path, scenario, n, &mut Mode::Script(&mut q))
        }
        _ => panic!("unknown path {path}"),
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
