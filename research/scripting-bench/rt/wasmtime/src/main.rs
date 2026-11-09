//! wasmtime running the Rust guest. Per chunk the host asks the guest for a scratch buffer,
//! copies both columns in, calls `integrate` and copies the positions back, as luna's wasm host
//! does. `WASMTIME=cranelift|winch|pulley` picks the compiler (pulley is wasmtime's portable
//! interpreter); `WASM_LIMIT=fuel|epoch|none` picks how runaway guests are stopped.

use bench_core::Runtime;
use wasmtime::{Config, Engine, Instance, Linker, Memory, Module, Store, Strategy, TypedFunc};

struct Wt {
    store: Store<()>,
    memory: Memory,
    alloc: TypedFunc<i32, i32>,
    integrate: TypedFunc<(i32, i32, i32, f32), ()>,
    mandel: TypedFunc<(i32, i32, i32), i64>,
    host_loop: TypedFunc<i32, i64>,
    cb: TypedFunc<i32, i32>,
    gc: TypedFunc<i32, f64>,
    fuel: bool,
    copy: bool,
}

fn env(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.into())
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

impl Wt {
    fn new() -> Wt {
        let mut config = Config::new();
        match env("WASMTIME", "cranelift").as_str() {
            "cranelift" => {
                config.strategy(Strategy::Cranelift);
            }
            "winch" => {
                config.strategy(Strategy::Winch);
            }
            "pulley" => {
                config.target("pulley64").unwrap();
            }
            other => panic!("unknown WASMTIME={other}"),
        }
        let limit = env("WASM_LIMIT", "fuel");
        config.consume_fuel(limit == "fuel");
        config.epoch_interruption(limit == "epoch");
        let engine = Engine::new(&config).unwrap();
        let module = Module::new(&engine, guest()).unwrap();
        let mut linker = Linker::new(&engine);
        linker
            .func_wrap("env", "host_add", |a: i32, b: i32| a.wrapping_add(b))
            .unwrap();
        let mut store = Store::new(&engine, ());
        if limit == "fuel" {
            store.set_fuel(u64::MAX / 2).unwrap();
        }
        if limit == "epoch" {
            store.set_epoch_deadline(u64::MAX / 2);
        }
        let instance: Instance = linker.instantiate(&mut store, &module).unwrap();
        let memory = instance.get_memory(&mut store, "memory").unwrap();
        macro_rules! f {
            ($name:literal) => {
                instance.get_typed_func(&mut store, $name).unwrap()
            };
        }
        Wt {
            memory,
            alloc: f!("alloc"),
            integrate: f!("integrate"),
            mandel: f!("mandel"),
            host_loop: f!("host_loop"),
            cb: f!("cb"),
            gc: f!("gc_frame"),
            fuel: limit == "fuel",
            copy: true,
            store,
        }
    }

    fn refuel(&mut self) {
        if self.fuel {
            self.store.set_fuel(u64::MAX / 2).unwrap();
        }
    }
}

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn bytes_mut(v: &mut [f32]) -> &mut [u8] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, std::mem::size_of_val(v)) }
}

impl Runtime for Wt {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        let len = std::mem::size_of_val(pos);
        let base = self.alloc.call(&mut self.store, 2 * len as i32).unwrap() as usize;
        if self.copy {
            let mem = self.memory.data_mut(&mut self.store);
            mem[base..base + len].copy_from_slice(bytes(pos));
            mem[base + len..base + 2 * len].copy_from_slice(bytes(vel));
        }
        self.integrate
            .call(&mut self.store, (n as i32, base as i32, (base + len) as i32, dt))
            .unwrap();
        if self.copy {
            let mem = self.memory.data(&self.store);
            bytes_mut(pos).copy_from_slice(&mem[base..base + len]);
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        self.refuel();
        self.mandel.call(&mut self.store, (w, h, maxit)).unwrap()
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        self.refuel();
        self.host_loop.call(&mut self.store, n).unwrap()
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        self.refuel();
        let mut sum = 0i64;
        for i in 0..n {
            sum += self.cb.call(&mut self.store, i).unwrap() as i64;
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.refuel();
        self.gc.call(&mut self.store, frame).unwrap()
    }

    fn set_copy(&mut self, copy: bool) -> bool {
        self.copy = copy;
        true
    }
}

fn main() {
    let (mut rt, ms) = bench_core::timed(Wt::new);
    let name = format!(
        "wasmtime-{}-{}",
        env("WASMTIME", "cranelift"),
        env("WASM_LIMIT", "fuel")
    );
    bench_core::main_for(&name, ms, &mut rt);
}
