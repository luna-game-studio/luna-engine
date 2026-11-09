//! Rhai. Chunk columns become arrays of floats (positions bound as `this`, velocities passed as
//! an argument) and the positions are read back. A library so the browser harness can run the
//! same binding inside wasm32. With the `grain` feature the script is lowered to Rhai Grain
//! bytecode and functions are called through its VM.

use bench_core::Runtime;
use rhai::{AST, Array, CallFnOptions, Dynamic, Engine, Scope};

const SCRIPT: &str = include_str!("../../../scripts/bench.rhai");

pub struct Rhai {
    engine: &'static Engine,
    ast: AST,
    #[cfg(feature = "grain")]
    program: rhai::grain::Program<'static>,
    #[cfg(feature = "grain")]
    vm: rhai::grain::Vm<'static>,
    scope: Scope<'static>,
    pos: Dynamic,
    live: Dynamic,
}

impl Rhai {
    pub fn new() -> Rhai {
        let mut engine = Engine::new();
        engine.register_fn("host_add", |a: i64, b: i64| a + b);
        // Leaked so the Grain VM, which borrows the engine, can live beside it.
        let engine: &'static Engine = Box::leak(Box::new(engine));
        let ast = engine.compile(SCRIPT).unwrap();
        Rhai {
            #[cfg(feature = "grain")]
            program: {
                let p = rhai::grain::Compiler::new().compile(&ast);
                assert_eq!(p.residual_count(), 0, "parts of the script stay AST-interpreted");
                p
            },
            #[cfg(feature = "grain")]
            vm: rhai::grain::Vm::new(engine),
            engine,
            ast,
            scope: Scope::new(),
            pos: Dynamic::from_array(Array::new()),
            live: Dynamic::from_array(vec![Dynamic::UNIT; bench_core::GC_LIVE as usize]),
        }
    }

    fn call(&mut self, this: Option<bool>, name: &str, args: impl rhai::FuncArgs) -> Dynamic {
        let opts = CallFnOptions::new().eval_ast(false);
        let opts = match this {
            Some(true) => opts.bind_this_ptr(&mut self.pos),
            Some(false) => opts.bind_this_ptr(&mut self.live),
            None => opts,
        };
        #[cfg(feature = "grain")]
        return self
            .vm
            .call_fn_with_options::<Dynamic>(opts, &mut self.scope, &self.program, name, args)
            .unwrap();
        #[cfg(not(feature = "grain"))]
        self.engine
            .call_fn_with_options::<Dynamic>(opts, &mut self.scope, &self.ast, name, args)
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
        self.call(Some(true), "integrate", (v, n as i64, dt as f64));
        let p = self.pos.read_lock::<Array>().unwrap();
        for (x, d) in pos.iter_mut().zip(p.iter()) {
            *x = d.as_float().unwrap() as f32;
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        self.call(None, "mandel", (w as i64, h as i64, maxit as i64))
            .as_int()
            .unwrap()
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        self.call(None, "host_loop", (n as i64,)).as_int().unwrap()
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        let mut sum = 0i64;
        for i in 0..n {
            sum += self.call(None, "cb", (i as i64,)).as_int().unwrap();
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.call(Some(false), "gc_frame", (frame as i64,))
            .as_float()
            .unwrap()
    }
}
