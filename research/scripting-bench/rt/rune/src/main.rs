//! Rune. Chunk columns become Rune vectors of floats, and the positions are read back from the
//! host's handle to the shared vector. The allocation ring starts with zero records, which add
//! nothing to the checksum, so the script needs no empty-slot check.

use std::sync::Arc;

use bench_core::Runtime;
use rune::runtime::Object;
use rune::{Context, Module, Source, Sources, Value, Vm};

const SCRIPT: &str = include_str!("../../../scripts/bench.rn");

struct Rune {
    vm: Vm,
    live: Value,
}

impl Rune {
    fn new() -> Rune {
        let mut m = Module::new();
        m.function("host_add", |a: i64, b: i64| a + b)
            .build()
            .unwrap();
        let mut context = Context::with_default_modules().unwrap();
        context.install(m).unwrap();
        let runtime = Arc::new(context.runtime().unwrap());
        let mut sources = Sources::new();
        sources.insert(Source::memory(SCRIPT).unwrap()).unwrap();
        let unit = rune::prepare(&mut sources)
            .with_context(&context)
            .build()
            .unwrap();
        let vm = Vm::new(runtime, Arc::new(unit));
        let mut live = Vec::with_capacity(bench_core::GC_LIVE as usize);
        for _ in 0..bench_core::GC_LIVE {
            let mut o = Object::new();
            for k in ["x", "y", "z"] {
                o.insert(rune::alloc::String::try_from(k).unwrap(), rune::to_value(0.0f64).unwrap())
                    .unwrap();
            }
            live.push(o);
        }
        Rune {
            vm,
            live: rune::to_value(live).unwrap(),
        }
    }
}

impl Runtime for Rune {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        let p = rune::to_value(pos.iter().map(|&x| x as f64).collect::<Vec<f64>>()).unwrap();
        let v = rune::to_value(vel.iter().map(|&x| x as f64).collect::<Vec<f64>>()).unwrap();
        self.vm
            .call(["integrate"], (p.clone(), v, n as i64, dt as f64))
            .unwrap();
        let out: Vec<f64> = rune::from_value(p).unwrap();
        for (x, y) in pos.iter_mut().zip(out) {
            *x = y as f32;
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        let v = self
            .vm
            .call(["mandel"], (w as i64, h as i64, maxit as i64))
            .unwrap();
        rune::from_value(v).unwrap()
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        let v = self.vm.call(["host_loop"], (n as i64,)).unwrap();
        rune::from_value(v).unwrap()
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        let mut sum = 0i64;
        for i in 0..n {
            let v = self.vm.call(["cb"], (i as i64,)).unwrap();
            sum += rune::from_value::<i64>(v).unwrap();
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        let v = self
            .vm
            .call(["gc_frame"], (self.live.clone(), frame as i64))
            .unwrap();
        rune::from_value(v).unwrap()
    }
}

fn main() {
    let (mut rt, ms) = bench_core::timed(Rune::new);
    bench_core::main_for("rune", ms, &mut rt);
}
