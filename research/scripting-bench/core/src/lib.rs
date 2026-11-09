//! The benchmark suite every runtime runs, and the data it runs on.
//!
//! A runtime implements [`Runtime`] by calling into its script (or wasm guest) for each
//! operation. [`run`] owns the data, the timing and the result checks, so every runtime is timed
//! the same way.
//!
//! - `integrate`: a World-like table of 100k rows with two POD columns, `Position` and
//!   `Velocity` (three `f32` each), cut into chunks of 4096 rows. Each chunk is one call into the
//!   runtime, which must update the positions in place (or copy them in and out of its own memory
//!   the way the runtime allows). One sample is one frame over all chunks.
//! - `mandel`: a float-heavy loop inside the script, no host calls.
//! - `host_call`: the script calls a host function `host_add(a, b) = a + b` one million times.
//! - `callback`: the host calls a script function `cb(x) = x + 1` 100k times.
//! - `gc`: each frame the script allocates 20k small records into a ring of 50k live slots, so
//!   older records become garbage; every frame is timed and reported as p50/p99/max.

use std::fmt::Write;

pub const ENTITIES: usize = 100_000;
pub const CHUNK: usize = 4096;
pub const DT: f32 = 1.0 / 60.0;
pub const MANDEL: (i32, i32, i32) = (128, 128, 100);
pub const HOST_CALLS: i32 = 1_000_000;
pub const CALLBACKS: i32 = 100_000;
pub const GC_PER_FRAME: i32 = 20_000;
pub const GC_LIVE: i32 = 50_000;
pub const GC_WARM: usize = 30;
pub const GC_FRAMES: usize = 300;

/// What a runtime must do for each benchmark.
pub trait Runtime {
    /// Updates `n` rows: `pos[3i+k] += vel[3i+k] * dt` for k in 0..3. Each slice holds `3n` floats.
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32);
    /// The Mandelbrot iteration count summed over a `w` x `h` grid, `maxit` iterations at most.
    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64;
    /// The script calls `host_add(s, 1)` `n` times and returns the final `s` (= n).
    fn host_loop(&mut self, n: i32) -> i64;
    /// The host calls the script's `cb(i)` for i in 0..n and returns the sum of the results.
    fn callbacks(&mut self, n: i32) -> i64;
    /// One allocation frame (see the module doc); returns the frame's checksum.
    fn gc_frame(&mut self, frame: i32) -> f64;
    /// Turns the copies of chunk columns into and out of the runtime off (`false`) or on, for
    /// runtimes that copy. With copies off `integrate` runs the script on stale data, which
    /// times the call and the script without the copies. Returns whether the runtime copies.
    fn set_copy(&mut self, _copy: bool) -> bool {
        false
    }
}

/// Reference implementations, used by the native baseline and to check every runtime.
pub mod reference {
    pub fn integrate(pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        for i in 0..3 * n {
            pos[i] += vel[i] * dt;
        }
    }

    pub fn mandel(w: i32, h: i32, maxit: i32) -> i64 {
        let mut count = 0i64;
        for py in 0..h {
            let y0 = py as f64 / h as f64 * 3.0 - 1.5;
            for px in 0..w {
                let x0 = px as f64 / w as f64 * 3.5 - 2.5;
                let (mut x, mut y, mut i) = (0.0f64, 0.0f64, 0);
                while i < maxit && x * x + y * y <= 4.0 {
                    let xt = x * x - y * y + x0;
                    y = 2.0 * x * y + y0;
                    x = xt;
                    i += 1;
                }
                count += i as i64;
            }
        }
        count
    }

    pub struct Rec {
        pub x: f64,
        pub y: f64,
        pub z: f64,
    }

    /// The allocation benchmark with boxed records, as a Rust module would write it.
    pub struct Gc {
        live: Vec<Option<Box<Rec>>>,
    }

    impl Default for Gc {
        fn default() -> Self {
            Gc {
                live: (0..super::GC_LIVE).map(|_| None).collect(),
            }
        }
    }

    impl Gc {
        pub fn frame(&mut self, f: i32) -> f64 {
            let (k, live) = (super::GC_PER_FRAME, super::GC_LIVE);
            for i in 0..k {
                let r = Box::new(Rec {
                    x: i as f64,
                    y: f as f64,
                    z: i as f64 * 0.5,
                });
                let slot = ((f as i64 * k as i64 + i as i64) % live as i64) as usize;
                self.live[slot] = Some(r);
            }
            let mut sum = 0.0;
            for j in 0..1000 {
                if let Some(r) = &self.live[j * 50] {
                    sum += r.x + r.y;
                }
            }
            sum
        }
    }

    pub fn host_add(a: i32, b: i32) -> i32 {
        a.wrapping_add(b)
    }
}

/// Deterministic initial columns: positions and velocities of `ENTITIES` rows.
pub fn world() -> (Vec<f32>, Vec<f32>) {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        ((seed >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    };
    let pos = (0..3 * ENTITIES).map(|_| next() * 100.0).collect();
    let vel = (0..3 * ENTITIES).map(|_| next() * 10.0).collect();
    (pos, vel)
}

/// Milliseconds since an arbitrary start.
#[cfg(not(feature = "web-clock"))]
pub fn now_ms() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
}

/// Milliseconds since an arbitrary start (`performance.now()` in the browser).
#[cfg(feature = "web-clock")]
pub fn now_ms() -> f64 {
    let perf = js_sys::Reflect::get(&js_sys::global(), &"performance".into()).unwrap();
    let now = js_sys::Reflect::get(&perf, &"now".into()).unwrap();
    let now: js_sys::Function = now.into();
    now.call0(&perf).unwrap().as_f64().unwrap()
}

/// One benchmark's samples from one runtime.
pub struct Record {
    pub runtime: String,
    pub bench: &'static str,
    /// What one sample measures.
    pub unit: &'static str,
    pub samples: Vec<f64>,
    pub ok: bool,
    pub note: String,
}

impl Record {
    pub fn json(&self) -> String {
        let mut s = String::new();
        write!(
            s,
            "{{\"runtime\":\"{}\",\"bench\":\"{}\",\"unit\":\"{}\",\"ok\":{},\"note\":\"{}\",\"samples\":[",
            self.runtime,
            self.bench,
            self.unit,
            self.ok,
            self.note.replace('"', "'")
        )
        .unwrap();
        for (i, v) in self.samples.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            write!(s, "{v:.6}").unwrap();
        }
        s.push_str("]}");
        s
    }
}

/// Times `f` until `max` samples or `budget_ms` are spent (at least `min` samples), after `warm`
/// untimed runs.
fn sample(warm: usize, min: usize, max: usize, budget_ms: f64, mut f: impl FnMut()) -> Vec<f64> {
    for _ in 0..warm {
        f();
    }
    let start = now_ms();
    let mut out = Vec::new();
    while out.len() < max && (out.len() < min || now_ms() - start < budget_ms) {
        let t = now_ms();
        f();
        out.push(now_ms() - t);
    }
    out
}

/// Which benchmarks to run: all, or those named in a comma-separated filter.
pub fn wanted(filter: Option<&str>, bench: &str) -> bool {
    filter.is_none_or(|f| f.split(',').any(|b| b == bench))
}

/// Runs the suite on `rt`, checking each result against the reference.
pub fn run(name: &str, rt: &mut dyn Runtime, filter: Option<&str>) -> Vec<Record> {
    let mut out = Vec::new();
    let rec = |bench, unit, samples, ok: bool, note: String| Record {
        runtime: name.to_string(),
        bench,
        unit,
        samples,
        ok,
        note,
    };

    if wanted(filter, "integrate") {
        let (mut pos, vel) = world();
        let (mut want, _) = world();
        let mut frames = 0usize;
        let samples = sample(3, 5, 25, 3000.0, || {
            frames += 1;
            let mut at = 0;
            while at < ENTITIES {
                let n = CHUNK.min(ENTITIES - at);
                rt.integrate(&mut pos[3 * at..3 * (at + n)], &vel[3 * at..3 * (at + n)], n, DT);
                at += n;
            }
        });
        for _ in 0..frames {
            reference::integrate(&mut want, &vel, ENTITIES, DT);
        }
        let err = pos
            .iter()
            .zip(&want)
            .map(|(a, b)| ((a - b) / b.abs().max(1.0)).abs())
            .fold(0.0f32, f32::max);
        out.push(rec(
            "integrate",
            "ms/frame (100k rows)",
            samples,
            err < 1e-4,
            format!("max rel err {err:e} after {frames} frames"),
        ));
    }

    if wanted(filter, "integrate_nocopy") && rt.set_copy(false) {
        let (mut pos, vel) = world();
        let samples = sample(3, 5, 25, 3000.0, || {
            let mut at = 0;
            while at < ENTITIES {
                let n = CHUNK.min(ENTITIES - at);
                rt.integrate(&mut pos[3 * at..3 * (at + n)], &vel[3 * at..3 * (at + n)], n, DT);
                at += n;
            }
        });
        rt.set_copy(true);
        out.push(rec(
            "integrate_nocopy",
            "ms/frame (100k rows)",
            samples,
            true,
            "the script on its staging copy, without copying columns in or out".into(),
        ));
    }

    if wanted(filter, "mandel") {
        let (w, h, m) = MANDEL;
        let want = reference::mandel(w, h, m);
        let mut got = 0;
        let samples = sample(1, 5, 15, 3000.0, || got = rt.mandel(w, h, m));
        out.push(rec(
            "mandel",
            "ms/run",
            samples,
            got == want,
            format!("{got} iterations"),
        ));
    }

    if wanted(filter, "host_call") {
        let mut got = 0;
        let samples = sample(1, 5, 15, 3000.0, || got = rt.host_loop(HOST_CALLS));
        let ns = samples.iter().map(|ms| ms * 1e6 / HOST_CALLS as f64).collect();
        out.push(rec(
            "host_call",
            "ns/call",
            ns,
            got == HOST_CALLS as i64,
            format!("{got}"),
        ));
    }

    if wanted(filter, "callback") {
        let want = CALLBACKS as i64 * (CALLBACKS as i64 + 1) / 2;
        let mut got = 0;
        let samples = sample(1, 5, 15, 3000.0, || got = rt.callbacks(CALLBACKS));
        let ns = samples.iter().map(|ms| ms * 1e6 / CALLBACKS as f64).collect();
        out.push(rec("callback", "ns/call", ns, got == want, format!("{got}")));
    }

    if wanted(filter, "gc") {
        let mut want = reference::Gc::default();
        let mut ok = true;
        let mut times = Vec::with_capacity(GC_FRAMES);
        for f in 0..(GC_WARM + GC_FRAMES) as i32 {
            let t = now_ms();
            let got = rt.gc_frame(f);
            let dt = now_ms() - t;
            if f as usize >= GC_WARM {
                times.push(dt);
            }
            ok &= got == want.frame(f);
        }
        out.push(rec(
            "gc",
            "ms/frame",
            times,
            ok,
            format!("{GC_PER_FRAME} records per frame, {GC_LIVE} live"),
        ));
    }
    out
}

/// Runs the suite and prints one JSON line per record, plus the startup time `startup_ms`.
/// The filter comes from `BENCH_ONLY` (comma-separated benchmark names).
#[cfg(not(target_arch = "wasm32"))]
pub fn main_for(name: &str, startup_ms: f64, rt: &mut dyn Runtime) {
    let filter = std::env::var("BENCH_ONLY").ok();
    let startup = Record {
        runtime: name.to_string(),
        bench: "startup",
        unit: "ms",
        samples: vec![startup_ms],
        ok: true,
        note: "create the VM and load the bench script".into(),
    };
    println!("{}", startup.json());
    for r in run(name, rt, filter.as_deref()) {
        println!("{}", r.json());
    }
}

/// Times `f` once, in milliseconds.
pub fn timed<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let t = now_ms();
    let v = f();
    (v, now_ms() - t)
}
