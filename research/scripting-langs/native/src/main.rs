//! Runs the large-scale ECS scenarios on a script shared library loaded at run time, the way a
//! native luna module is loaded: `dlopen`, an init call that hands over the host table, then one
//! C call per chunk with the columns' pointers.
//!
//! The library's C ABI (every language implements it):
//!
//! ```c
//! typedef struct {
//!     const float *(*get)(uint32_t lo, uint32_t hi);   // an entity's Pos, or NULL
//!     void (*send)(uint32_t lo, uint32_t hi, float amount);
//!     double (*add)(double a, double b);               // for the call-cost measurement
//! } LunaHost;
//! void   luna_init(const LunaHost *host);
//! void   luna_set_frame(uint32_t frame, uint32_t every);
//! double luna_chunk(uint32_t sys, uint32_t n, void *c0, void *c1, void *c2);
//! double luna_echo(double x);          // returns x + 1
//! double luna_calls(uint32_t n);       // calls host->add(acc, 1) n times, returns acc
//! ```
//!
//! Usage:
//! - `langs run <path> <lib.so | rust> <scenario> <scales>`: one JSON record per scale; `rust` is
//!   the Rust systems compiled into this binary (the floor).
//! - `langs calls <path> <lib.so>`: host → script and script → host call cost.
//! - `langs reload <path> <lib.so> <count>`: unload and load fresh copies of the library.

use std::hint::black_box;
use std::ptr::null_mut;

use ecs_host::{Bench, Col, Mode, Scenario, Script, measure, now_ms, rss_kib};
use libloading::Library;

#[repr(C)]
struct Host {
    get: extern "C" fn(u32, u32) -> *const f32,
    send: extern "C" fn(u32, u32, f32),
    add: extern "C" fn(f64, f64) -> f64,
}

extern "C" fn host_get(lo: u32, hi: u32) -> *const f32 {
    ecs_host::host_get(lo, hi).unwrap_or(std::ptr::null())
}

extern "C" fn host_send(lo: u32, hi: u32, amount: f32) {
    ecs_host::host_send(lo, hi, amount);
}

extern "C" fn host_add(a: f64, b: f64) -> f64 {
    a + b
}

static HOST: Host = Host { get: host_get, send: host_send, add: host_add };

type Init = unsafe extern "C" fn(*const Host);
type SetFrame = unsafe extern "C" fn(u32, u32);
type Chunk = unsafe extern "C" fn(u32, u32, *mut u8, *mut u8, *mut u8) -> f64;
type Echo = unsafe extern "C" fn(f64) -> f64;
type Calls = unsafe extern "C" fn(u32) -> f64;

/// A loaded script library.
struct Lib {
    set_frame: SetFrame,
    chunk: Chunk,
    echo: Echo,
    calls: Calls,
    lib: Library,
}

impl Lib {
    fn load(path: &str) -> Lib {
        // SAFETY: the library implements the C ABI above; its symbols live as long as `lib`.
        unsafe {
            let lib = Library::new(path).unwrap_or_else(|e| panic!("loading {path}: {e}"));
            let init = *lib.get::<Init>(b"luna_init\0").expect("luna_init");
            init(&HOST);
            Lib {
                set_frame: *lib.get::<SetFrame>(b"luna_set_frame\0").expect("luna_set_frame"),
                chunk: *lib.get::<Chunk>(b"luna_chunk\0").expect("luna_chunk"),
                echo: *lib.get::<Echo>(b"luna_echo\0").expect("luna_echo"),
                calls: *lib.get::<Calls>(b"luna_calls\0").expect("luna_calls"),
                lib,
            }
        }
    }
}

impl Script for Lib {
    fn set_frame(&mut self, frame: u32, every: u32) {
        // SAFETY: see `Lib::load`.
        unsafe { (self.set_frame)(frame, every) }
    }

    fn chunk(&mut self, sys: u32, n: usize, cols: &[Col]) -> f64 {
        let p = |k: usize| cols.get(k).map_or(null_mut(), |c| c.ptr);
        // SAFETY: the columns stay valid and unaliased for the call.
        unsafe { (self.chunk)(sys, n as u32, p(0), p(1), p(2)) }
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Nanoseconds per call, host → script (`luna_echo`) and script → host (`luna_calls`).
fn calls(path: &str, lib: &str) {
    let l = Lib::load(lib);
    const N: u32 = 10_000_000;
    let (mut echo, mut back) = (Vec::new(), Vec::new());
    for _ in 0..7 {
        let t = now_ms();
        let mut x = 0.0;
        for _ in 0..N {
            // SAFETY: see `Lib::load`.
            x = unsafe { (l.echo)(black_box(x)) };
        }
        echo.push((now_ms() - t) * 1e6 / N as f64);
        assert_eq!(x, N as f64, "luna_echo returned a wrong sum");
        let t = now_ms();
        // SAFETY: see `Lib::load`.
        let r = unsafe { (l.calls)(black_box(N)) };
        back.push((now_ms() - t) * 1e6 / N as f64);
        assert_eq!(r, N as f64, "luna_calls returned a wrong sum");
    }
    println!(
        "{{\"path\":\"{path}\",\"bench\":\"calls\",\"echo_ns\":{:.3},\"host_call_ns\":{:.3}}}",
        median(echo),
        median(back)
    );
}

/// Loads fresh copies of the library `count` times, runs one integrate frame on each and unloads
/// it; reports load and unload times, whether the unloaded copy stays mapped, and memory growth.
fn reload(path: &str, lib: &str, count: usize) {
    let dir = std::env::temp_dir().join(format!("langs-reload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut bench = Bench::new(Scenario::Integrate, 10_000);
    let (mut load, mut unload, mut mapped) = (Vec::new(), Vec::new(), 0);
    let rss0 = rss_kib().0;
    for i in 0..count {
        let copy = dir.join(format!("copy{i}.so"));
        std::fs::copy(lib, &copy).unwrap();
        let copy = copy.to_str().unwrap().to_string();
        let t = now_ms();
        let mut l = Lib::load(&copy);
        load.push(now_ms() - t);
        bench.frame(&mut Mode::Script(&mut l));
        let t = now_ms();
        l.lib.close().unwrap();
        unload.push(now_ms() - t);
        let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
        if maps.contains(&copy) {
            mapped += 1;
        }
        std::fs::remove_file(&copy).ok();
    }
    let rss1 = rss_kib().0;
    std::fs::remove_dir_all(&dir).ok();
    println!(
        "{{\"path\":\"{path}\",\"bench\":\"reload\",\"count\":{count},\"load_ms\":{:.4},\"unload_ms\":{:.4},\
         \"still_mapped\":{mapped},\"rss_growth_kib\":{}}}",
        median(load),
        median(unload),
        rss1 as i64 - rss0 as i64
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |k: usize| args.get(k).map(String::as_str).unwrap_or_else(|| panic!("missing argument {k}"));
    match arg(1) {
        "run" => {
            let (path, lib, scen, scales) = (arg(2), arg(3), arg(4), arg(5));
            let mut loaded = (lib != "rust").then(|| Lib::load(lib));
            for n in scales.split(',') {
                let n = n.parse().unwrap();
                let rec = match &mut loaded {
                    Some(l) => measure(path, scen, n, &mut Mode::Script(l)),
                    None => measure(path, scen, n, &mut Mode::Rust { par: false }),
                };
                println!("{rec}");
            }
        }
        "calls" => calls(arg(2), arg(3)),
        "reload" => reload(arg(2), arg(3), arg(4).parse().unwrap()),
        c => panic!("unknown command {c}"),
    }
}
