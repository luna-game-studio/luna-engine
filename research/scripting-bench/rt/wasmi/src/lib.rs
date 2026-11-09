//! wasmi running the Rust guest, configured as luna's wasm host configures it (features `std`,
//! `validate`, `stable`, `auto-dispatch`; fuel metering on). Per chunk the host asks the guest for
//! a scratch buffer, copies both columns in, calls `integrate` and copies the positions back. A
//! library so the browser harness runs the same code inside wasm32.

use bench_core::Runtime;
use wasmi::{Config, Engine, Linker, Memory, Module, Store, TypedFunc};

pub struct Wasmi {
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

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn bytes_mut(v: &mut [f32]) -> &mut [u8] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, std::mem::size_of_val(v)) }
}

impl Wasmi {
    /// Instantiates `guest`, with fuel metering when `fuel` is set (luna's configuration).
    pub fn new(guest: &[u8], fuel: bool) -> Wasmi {
        let mut config = Config::default();
        config.consume_fuel(fuel);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, guest).unwrap();
        let mut linker = Linker::new(&engine);
        linker
            .func_wrap("env", "host_add", |a: i32, b: i32| a.wrapping_add(b))
            .unwrap();
        let mut store = Store::new(&engine, ());
        if fuel {
            store.set_fuel(u64::MAX / 2).unwrap();
        }
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        macro_rules! f {
            ($name:literal) => {
                instance.get_typed_func(&store, $name).unwrap()
            };
        }
        Wasmi {
            memory,
            alloc: f!("alloc"),
            integrate: f!("integrate"),
            mandel: f!("mandel"),
            host_loop: f!("host_loop"),
            cb: f!("cb"),
            gc: f!("gc_frame"),
            fuel,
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

impl Runtime for Wasmi {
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
