//! Prototype A's output: the bench script module on QuickJS-NG with the systems `bc2rs`
//! translated from their bytecode (`gen.rs`) linked to the live closures and run as Rust. A
//! system that did not translate or link, or a call whose entry check fails, runs interpreted
//! through luna's runtime as before. `FUEL=1` counts QuickJS-NG's checkpoints in compiled code.

mod rt;

mod generated {
    include!("gen.rs");
}

use bench::{Chunk, Script, SysDesc};
use rt::{Cx, Exit};
use rt_quickjs::Qjs;

struct Aot<const FUEL: bool> {
    q: Qjs,
    cxs: Vec<Option<Cx<FUEL>>>,
}

impl<const FUEL: bool> Aot<FUEL> {
    fn new(js: &str) -> Aot<FUEL> {
        let q = Qjs::new(js);
        let systems = q.systems();
        let cxs = q.ctx.with(|ctx| {
            systems
                .iter()
                .enumerate()
                .map(|(k, s)| {
                    let sys = generated::SYSTEMS.get(k)?.as_ref()?;
                    assert_eq!(sys.name, s.name, "the generated module is for another script");
                    let run = q.runs[k].clone().restore(&ctx).unwrap();
                    match rt::link(&ctx, sys, &run) {
                        Ok(cx) => Some(cx),
                        Err(why) => {
                            eprintln!("{}: stays interpreted: {why}", s.name);
                            None
                        }
                    }
                })
                .collect()
        });
        Aot { q, cxs }
    }
}

impl<const FUEL: bool> Script for Aot<FUEL> {
    fn systems(&mut self) -> Vec<SysDesc> {
        self.q.systems()
    }

    fn chunk(&mut self, sys: usize, c: &Chunk) -> f64 {
        if let Some(cx) = &mut self.cxs[sys] {
            // Compiled code reads the runtime's objects: hold its lock as an interpreted call does.
            let r = self.q.ctx.with(|_| generated::run(sys, cx, c));
            match r {
                Ok(v) => return v,
                Err(Exit::Fallback) => {}
                Err(e) => panic!("the module faults: {e:?}"),
            }
        }
        self.q.run_chunk(sys, c)
    }
}

fn main() {
    let js = tsjs::bench_js();
    if std::env::var("FUEL").as_deref() == Ok("1") {
        bench::main_for("aot-bc-fuel", &mut |_| Some(Box::new(Aot::<true>::new(&js))));
    } else {
        bench::main_for("aot-bc", &mut |_| Some(Box::new(Aot::<false>::new(&js))));
    }
}
