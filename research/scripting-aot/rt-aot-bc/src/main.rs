//! Prototype A's output: the bench script module on QuickJS-NG with the systems `bc2rs`
//! translated from their bytecode (`gen.rs`) linked to the live closures and run as Rust. A
//! system that did not translate or link, or a call whose entry check fails, runs interpreted
//! through luna's runtime as before. `FUEL=1` counts QuickJS-NG's checkpoints in compiled code.

use rt_aot_bc::{generated, rt};

use bench::{Bench, Chunk, Mode, Scenario, Script, SysDesc};
use rt::{Cx, Exit};
use rt_quickjs::Qjs;

struct Aot<const FUEL: bool> {
    q: Qjs,
    cxs: Vec<Option<Cx<FUEL>>>,
    /// Calls whose entry check sent them to the interpreter.
    fallbacks: u64,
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
                    assert_eq!(
                        sys.name, s.name,
                        "the generated module is for another script"
                    );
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
        Aot {
            q,
            cxs,
            fallbacks: 0,
        }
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
                Err(Exit::Fallback) => self.fallbacks += 1,
                Err(e) => panic!("the module faults: {e:?}"),
            }
        }
        self.q.run_chunk(sys, c)
    }
}

/// Runs `frames` frames of `scen` at `n` entities on `script` (made inside the World's load
/// scope); returns the state hash.
fn frames<S: Script>(
    scen: Scenario,
    n: usize,
    frames: usize,
    make: impl FnOnce() -> S,
) -> (u64, S) {
    let mut b = Bench::new(scen, n);
    let mut s = bench::with_world(b.world(), make);
    let systems = bench::with_world(b.world(), || s.systems());
    b.attach(&systems);
    for _ in 0..frames {
        b.frame(&mut Mode::Script(&mut s));
    }
    (b.hash(), s)
}

/// `aot-bc fuel <scenario> <n>`: QuickJS-NG's checkpoints over 20 frames, interpreted (from its
/// interrupt handler, in units of 10,000) and compiled (counted by the generated code).
fn fuel(js: &str, scen: Scenario, n: usize) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    let calls = Arc::new(AtomicU64::new(0));
    let c = calls.clone();
    let (h1, _) = frames(scen, n, 20, || {
        let q = Qjs::new(js);
        let c = c.clone();
        q.rt.set_interrupt_handler(Some(Box::new(move || {
            c.fetch_add(1, Ordering::Relaxed);
            false
        })));
        q
    });
    let mut compiled = 0;
    let (h2, aot) = frames(scen, n, 20, || Aot::<true>::new(js));
    for cx in aot.cxs.iter().flatten() {
        compiled += cx.checkpoints();
    }
    println!(
        "{{\"scenario\":\"{scen:?}\",\"n\":{n},\"interpreted_checkpoints\":{},\"compiled_checkpoints\":{compiled},\"same_state\":{}}}",
        calls.load(Ordering::Relaxed) * 10_000,
        h1 == h2
    );
}

fn main() {
    let js = tsjs::bench_js();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("fuel") {
        return fuel(
            &js,
            Scenario::parse(&args[2]).unwrap(),
            args[3].parse().unwrap(),
        );
    }
    if std::env::var("FUEL").as_deref() == Ok("1") {
        bench::main_for("aot-bc-fuel", &mut |_| {
            Some(Box::new(Aot::<true>::new(&js)))
        });
    } else {
        bench::main_for("aot-bc", &mut |_| Some(Box::new(Aot::<false>::new(&js))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interpreted(js: &str, scen: Scenario) -> u64 {
        frames(scen, 3000, 4, || Qjs::new(js)).0
    }

    fn compiled(js: &str, scen: Scenario) -> (u64, Aot<false>) {
        frames(scen, 3000, 4, || Aot::<false>::new(js))
    }

    fn index(aot: &Aot<false>, name: &str) -> usize {
        aot.q.systems().iter().position(|s| s.name == name).unwrap()
    }

    #[test]
    fn compiled_systems_leave_the_world_bit_for_bit_as_the_interpreter_does() {
        let js = tsjs::bench_js();
        for scen in [Scenario::Frame, Scenario::Random, Scenario::Events] {
            let (h, aot) = compiled(&js, scen);
            assert!(aot.cxs.iter().all(Option::is_some), "every system links");
            assert_eq!(aot.fallbacks, 0);
            assert_eq!(h, interpreted(&js, scen), "{scen:?}");
        }
    }

    #[test]
    fn a_changed_constant_keeps_its_system_interpreted() {
        let js = tsjs::bench_js();
        assert!(js.contains("const STEER_GAIN = 2;"));
        let js = js.replace("const STEER_GAIN = 2;", "const STEER_GAIN = 3;");
        let (h, aot) = compiled(&js, Scenario::Frame);
        assert!(aot.cxs[index(&aot, "bench.steer")].is_none());
        assert!(aot.cxs[index(&aot, "bench.flock")].is_some());
        assert_eq!(h, interpreted(&js, Scenario::Frame));
    }

    #[test]
    fn a_changed_body_keeps_its_system_interpreted() {
        let js = tsjs::bench_js();
        let from = "p.setX(i, p.x(i) + v.x(i) * dt);";
        assert!(js.contains(from));
        let js = js.replace(from, "p.setX(i, p.x(i) + v.x(i) * dt * 2);");
        let (h, aot) = compiled(&js, Scenario::Frame);
        assert!(aot.cxs[index(&aot, "bench.integrate")].is_none());
        assert_eq!(h, interpreted(&js, Scenario::Frame));
    }

    #[test]
    fn replacing_math_sqrt_sends_each_call_to_the_interpreter() {
        let js = tsjs::bench_js();
        let patch = |q: &Qjs| {
            q.ctx.with(|ctx| {
                ctx.eval::<(), _>("Math.sqrt = (x) => x ** 0.5 + 1;")
                    .unwrap()
            })
        };
        let (h, aot) = frames(Scenario::Frame, 3000, 4, || {
            let a = Aot::<false>::new(&js);
            patch(&a.q);
            a
        });
        assert!(aot.fallbacks > 0);
        let reference = frames(Scenario::Frame, 3000, 4, || {
            let q = Qjs::new(&js);
            patch(&q);
            q
        });
        assert_eq!(h, reference.0);
        assert_ne!(
            h,
            interpreted(&js, Scenario::Frame),
            "the patched sqrt changes the result"
        );
    }
}
