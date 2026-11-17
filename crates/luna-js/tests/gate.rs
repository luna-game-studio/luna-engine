//! Timing gates, run in release, pinned and with no other test running:
//! `taskset -c 0-11 cargo test --release -p luna-js --test gate -- --ignored --nocapture --test-threads=1`.
//!
//! The template gate times a context copied from a template whose prelude is `luna.script`'s:
//! the runtime `luna.js` evaluated as a module over a stand-in for the host's raw functions.
//! The time of a fresh context that builds its realm and evaluates the same prelude is
//! printed beside it. Dropping the runtime after is not timed.

use std::sync::Arc;
use std::time::Instant;

use luna_js::Runtime;
use luna_js::embed::{Context, Error, Template};
use luna_js::limits::Limits;

/// The runtime every script module imports.
const LUNA: &str = include_str!("../../luna-script/src/runtime/luna.js");

/// The prelude: the raw functions' stand-in and the constructor of functions the runtime
/// takes, then the runtime.
fn prelude(cx: &mut Context<'_>) -> Result<(), Error> {
    let raw = "globalThis.__luna_raw = { statuses: { OK: 0, INVALID: -1, NOT_FOUND: -2 } };
               globalThis.__luna_function = Function;";
    cx.eval("raw.js", raw)?;
    cx.run_module("luna", LUNA)?;
    cx.run_jobs()
}

/// The median and the range of `n` runs of `f`, in milliseconds, after three to warm up;
/// what a run gives is dropped after it is timed.
fn times<R>(n: usize, mut f: impl FnMut() -> R) -> (f64, f64, f64) {
    for _ in 0..3 {
        f();
    }
    let mut all: Vec<f64> = (0..n)
        .map(|_| {
            let t = Instant::now();
            let made = f();
            let time = t.elapsed().as_secs_f64() * 1e3;
            drop(made);
            time
        })
        .collect();
    all.sort_by(f64::total_cmp);
    (all[n / 2], all[0], all[n - 1])
}

#[test]
#[ignore = "timing gate: release build, pinned"]
fn a_context_from_the_template_takes_at_most_0_3_ms() {
    let template = Arc::new(Template::build(Limits::default(), prelude).expect("a template"));
    let (copy, low, high) = times(201, || {
        let mut rt = Runtime::new();
        rt.set_template(template.clone());
        drop(rt.context());
        rt
    });
    let (fresh, fresh_low, fresh_high) = times(51, || {
        let mut rt = Runtime::new();
        prelude(&mut rt.context()).expect("the prelude runs");
        rt
    });
    println!(
        "a context from the template: median {copy:.3} ms ({low:.3} to {high:.3}); \
         a fresh one with the prelude: median {fresh:.3} ms ({fresh_low:.3} to {fresh_high:.3})"
    );
    // Intel Core i5-14490F.
    assert!(copy <= 0.3, "a context from the template took {copy:.3} ms");
}
