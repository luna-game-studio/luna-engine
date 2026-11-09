//! Rhai. Chunk columns become arrays of floats (positions bound as `this`, velocities passed as
//! an argument) and the positions are read back. A library so the browser harness can run the
//! same binding inside wasm32.

use bench_core::Runtime;
use rhai::{AST, Array, CallFnOptions, Dynamic, Engine, Scope};

const SCRIPT: &str = include_str!("../../../scripts/bench.rhai");

pub struct Rhai {
    engine: Engine,
    ast: AST,
    scope: Scope<'static>,
    pos: Dynamic,
    live: Dynamic,
}

impl Rhai {
    pub fn new() -> Rhai {
        let mut engine = Engine::new();
        engine.register_fn("host_add", |a: i64, b: i64| a + b);
        let ast = engine.compile(SCRIPT).unwrap();
        Rhai {
            engine,
            ast,
            scope: Scope::new(),
            pos: Dynamic::from_array(Array::new()),
            live: Dynamic::from_array(vec![Dynamic::UNIT; bench_core::GC_LIVE as usize]),
        }
    }

    fn call<T: rhai::Variant + Clone>(
        &mut self,
        this: Option<bool>,
        name: &str,
        args: impl rhai::FuncArgs,
    ) -> T {
        let opts = CallFnOptions::new().eval_ast(false);
        let opts = match this {
            Some(true) => opts.bind_this_ptr(&mut self.pos),
            Some(false) => opts.bind_this_ptr(&mut self.live),
            None => opts,
        };
        self.engine
            .call_fn_with_options(opts, &mut self.scope, &self.ast, name, args)
            .unwrap()
    }
}

impl Default for Rhai {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime for Rhai {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        {
            let mut p = self.pos.write_lock::<Array>().unwrap();
            p.clear();
            p.extend(pos.iter().map(|&x| Dynamic::from_float(x as f64)));
        }
        let v: Array = vel.iter().map(|&x| Dynamic::from_float(x as f64)).collect();
        self.call::<()>(Some(true), "integrate", (v, n as i64, dt as f64));
        let p = self.pos.read_lock::<Array>().unwrap();
        for (x, d) in pos.iter_mut().zip(p.iter()) {
            *x = d.as_float().unwrap() as f32;
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        self.call(None, "mandel", (w as i64, h as i64, maxit as i64))
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        self.call(None, "host_loop", (n as i64,))
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        let mut sum = 0i64;
        for i in 0..n {
            sum += self.call::<i64>(None, "cb", (i as i64,));
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.call(Some(false), "gc_frame", (frame as i64,))
    }
}
