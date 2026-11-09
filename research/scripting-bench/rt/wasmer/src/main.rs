//! Wasmer running the Rust guest, with the same per-chunk copies as the other wasm hosts.
//! `WASMER=cranelift|singlepass` picks the compiler. No metering (Wasmer meters through a
//! compiler middleware, not measured here).

use bench_core::Runtime;
use wasmer::{Function, Instance, Memory, Module, Store, TypedFunction, imports};

struct Wm {
    store: Store,
    memory: Memory,
    alloc: TypedFunction<i32, i32>,
    integrate: TypedFunction<(i32, i32, i32, f32), ()>,
    mandel: TypedFunction<(i32, i32, i32), i64>,
    host_loop: TypedFunction<i32, i64>,
    cb: TypedFunction<i32, i32>,
    gc: TypedFunction<i32, f64>,
    copy: bool,
}

fn compiler() -> String {
    std::env::var("WASMER").unwrap_or_else(|_| "cranelift".into())
}

fn guest() -> Vec<u8> {
    let path = std::env::var("GUEST_WASM").unwrap_or_else(|_| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../target/wasm32-unknown-unknown/release/bench_guest.wasm"
        )
        .into()
    });
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn bytes_mut(v: &mut [f32]) -> &mut [u8] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, std::mem::size_of_val(v)) }
}

impl Wm {
    fn new() -> Wm {
        let mut store = match compiler().as_str() {
            "cranelift" => Store::default(),
            "singlepass" => Store::new(wasmer::sys::EngineBuilder::new(
                wasmer::sys::Singlepass::default(),
            )),
            other => panic!("unknown WASMER={other}"),
        };
        let module = Module::new(&store, guest()).unwrap();
        let host_add = Function::new_typed(&mut store, |a: i32, b: i32| -> i32 { a.wrapping_add(b) });
        let imports = imports! { "env" => { "host_add" => host_add } };
        let instance = Instance::new(&mut store, &module, &imports).unwrap();
        let memory = instance.exports.get_memory("memory").unwrap().clone();
        macro_rules! f {
            ($name:literal) => {
                instance
                    .exports
                    .get_typed_function(&store, $name)
                    .unwrap()
            };
        }
        Wm {
            memory,
            alloc: f!("alloc"),
            integrate: f!("integrate"),
            mandel: f!("mandel"),
            host_loop: f!("host_loop"),
            cb: f!("cb"),
            gc: f!("gc_frame"),
            copy: true,
            store,
        }
    }
}

impl Runtime for Wm {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        let len = std::mem::size_of_val(pos);
        let base = self.alloc.call(&mut self.store, 2 * len as i32).unwrap() as u64;
        if self.copy {
            let view = self.memory.view(&self.store);
            view.write(base, bytes(pos)).unwrap();
            view.write(base + len as u64, bytes(vel)).unwrap();
        }
        self.integrate
            .call(
                &mut self.store,
                n as i32,
                base as i32,
                (base + len as u64) as i32,
                dt,
            )
            .unwrap();
        if self.copy {
            self.memory
                .view(&self.store)
                .read(base, bytes_mut(pos))
                .unwrap();
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        self.mandel.call(&mut self.store, w, h, maxit).unwrap()
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        self.host_loop.call(&mut self.store, n).unwrap()
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        let mut sum = 0i64;
        for i in 0..n {
            sum += self.cb.call(&mut self.store, i).unwrap() as i64;
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.gc.call(&mut self.store, frame).unwrap()
    }

    fn set_copy(&mut self, copy: bool) -> bool {
        self.copy = copy;
        true
    }
}

fn main() {
    let (mut rt, ms) = bench_core::timed(Wm::new);
    bench_core::main_for(&format!("wasmer-{}", compiler()), ms, &mut rt);
}
