//! The time trusted script modules spend in interpreted code, timed by the host's clock: each
//! call into a module's engine counts, less what it spends in compiled or typed-tier code,
//! plus what a trampoline from compiled code back into the engine spends. Per module, the
//! sums of the last [`FRAMES`] frames; `script.list` shows their median. Nothing of it is
//! visible to scripts.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};

use luna_ecs::Registry;

/// The frames the median is over.
pub(crate) const FRAMES: usize = 120;

/// Milliseconds on a monotonic clock: the page's on the web.
#[cfg(not(target_arch = "wasm32"))]
fn now() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn now() -> f64;
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Outside,
    Interpreted,
    Compiled,
}

thread_local! {
    /// What this thread runs now and since when, and the interpreted milliseconds it ran.
    static CLOCK: Cell<(Mode, f64, f64)> = const { Cell::new((Mode::Outside, 0.0, 0.0)) };
    /// The interpreted milliseconds the calls into modules that ended counted already.
    static COUNTED: Cell<f64> = const { Cell::new(0.0) };
    /// Set while a test measures what timing costs: calls into modules are not timed.
    pub(crate) static UNTIMED: Cell<bool> = const { Cell::new(false) };
}

/// The interpreted milliseconds this thread ran, up to now.
fn interpreted_so_far() -> f64 {
    let (mode, since, total) = CLOCK.get();
    match mode {
        Mode::Interpreted => total + (now() - since),
        _ => total,
    }
}

/// Runs `f` in `mode`, then goes back to the mode before.
fn run_in<R>(mode: Mode, f: impl FnOnce() -> R) -> R {
    let switch = |to: Mode| {
        let at = now();
        let (from, since, total) = CLOCK.get();
        let total = match from {
            Mode::Interpreted => total + (at - since),
            _ => total,
        };
        CLOCK.set((to, at, total));
        from
    };
    let before = switch(mode);
    let r = f();
    switch(before);
    r
}

/// Runs compiled or typed-tier code: its time is not interpreted.
pub(crate) fn compiled<R>(f: impl FnOnce() -> R) -> R {
    run_in(Mode::Compiled, f)
}

/// Runs a trampoline from compiled code into the engine: its time is interpreted.
pub(crate) fn trampoline<R>(f: impl FnOnce() -> R) -> R {
    run_in(Mode::Interpreted, f)
}

/// A module's interpreted time: the sum of the frame running, and of the frames before.
#[derive(Default)]
pub(crate) struct Timing {
    frames: Mutex<(f64, VecDeque<f64>)>,
}

impl Timing {
    /// Runs `f`, a call into the module's engine, and counts the interpreted time it took
    /// that no call it made into another module counted.
    pub(crate) fn call<R>(&self, f: impl FnOnce() -> R) -> R {
        if UNTIMED.get() {
            return f();
        }
        let (start, counted) = (interpreted_so_far(), COUNTED.get());
        let r = run_in(Mode::Interpreted, f);
        let own = (interpreted_so_far() - start) - (COUNTED.get() - counted);
        COUNTED.set(COUNTED.get() + own);
        self.frames.lock().unwrap().0 += own;
        r
    }

    /// Ends a frame: its sum joins the last [`FRAMES`].
    fn end_frame(&self) {
        let (sum, frames) = &mut *self.frames.lock().unwrap();
        frames.push_back(std::mem::take(sum));
        if frames.len() > FRAMES {
            frames.pop_front();
        }
    }

    /// The median of the frames' sums, in milliseconds; 0 before a frame ended.
    pub(crate) fn median(&self) -> f64 {
        let (_, frames) = &*self.frames.lock().unwrap();
        let mut sums: Vec<f64> = frames.iter().copied().collect();
        sums.sort_by(f64::total_cmp);
        sums.get(sums.len() / 2).copied().unwrap_or(0.0)
    }
}

/// The trusted script modules of an App and their timings.
pub(crate) type Timings = Mutex<Vec<(String, Weak<Timing>)>>;

static TIMINGS: luna_app::ModuleCache<Timings> = luna_app::ModuleCache::new();

/// Makes the timings of `registry`'s App's modules known to its host.
pub(crate) fn serve(registry: &Registry, timings: &Arc<Timings>) {
    TIMINGS.set(registry, timings);
}

/// Times trusted module `module` of `registry`'s App with `timing` from now on, in place of
/// the timing of its code before.
pub(crate) fn watch(registry: &Registry, module: &str, timing: &Arc<Timing>) {
    let Some(timings) = TIMINGS.get(registry) else {
        return;
    };
    let mut timings = timings.lock().unwrap();
    timings.retain(|(name, t)| name != module && t.strong_count() > 0);
    timings.push((module.to_string(), Arc::downgrade(timing)));
}

/// Ends the frame of each module `timings` holds.
pub(crate) fn end_frame(timings: &Timings) {
    let timings = timings.lock().unwrap();
    timings
        .iter()
        .filter_map(|(_, t)| t.upgrade())
        .for_each(|t| t.end_frame());
}

/// The median interpreted milliseconds a frame of trusted module `module` of `registry`'s
/// App; `None` for a module that is not timed (sandboxed, or not loaded).
pub(crate) fn median(registry: &Registry, module: &str) -> Option<f64> {
    let timings = TIMINGS.get(registry)?;
    let timings = timings.lock().unwrap();
    let timing = timings
        .iter()
        .find(|(name, _)| name == module)?
        .1
        .upgrade()?;
    Some(timing.median())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// Takes `ms` milliseconds of the clock.
    fn spin(ms: f64) {
        let until = now() + ms;
        while now() < until {}
    }

    #[test]
    fn a_trampoline_from_compiled_code_counts_its_interpreted_time() {
        let timing = Timing::default();
        // A call into the engine that runs compiled code for 20 ms, which calls back into the
        // engine for 10 ms.
        timing.call(|| {
            compiled(|| {
                spin(10.0);
                trampoline(|| spin(10.0));
                spin(10.0);
            })
        });
        timing.end_frame();
        let ms = timing.median();
        assert!((10.0..12.0).contains(&ms), "{ms} ms");
    }

    #[test]
    fn a_call_into_another_module_counts_for_that_module_only() {
        let (outer, inner) = (Timing::default(), Timing::default());
        outer.call(|| {
            spin(5.0);
            inner.call(|| spin(10.0));
        });
        outer.end_frame();
        inner.end_frame();
        let (outer, inner) = (outer.median(), inner.median());
        assert!((5.0..7.0).contains(&outer), "{outer} ms");
        assert!((10.0..12.0).contains(&inner), "{inner} ms");
    }
}
