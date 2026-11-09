//! The large-scale ECS systems in Rust behind the scripts' C ABI: what a native Rust module built
//! as its own shared library costs (natively), and Rust as a separate wasm module (in the
//! browser). Every language implements the same functions over the same raw columns:
//!
//! - `luna_chunk(sys, n, c0, c1, c2)` runs system `sys` over `n` rows; `c0..c2` are the
//!   columns of the system's terms (see the host's `terms`), POD rows of f32 or u32.
//! - Host functions: `get(lo, hi)` returns a pointer to an entity's `Pos` (3 × f32) or null,
//!   `send(lo, hi, amount)` sends a `Hit` event, `add(a, b)` is the call-cost probe. Natively
//!   they come in a table through `luna_init`; on wasm32 they are imports from `env`.

#![allow(clippy::missing_safety_doc)]

use std::slice::{from_raw_parts as rd, from_raw_parts_mut as wr};

const DT: f32 = 1.0 / 60.0;
const STEER_GAIN: f32 = 2.0;
const COHESION: f32 = 0.5;
const BOUND: f32 = 120.0;
const VIEW_R2: f32 = 3600.0;
const ANCHORS: usize = 8;

#[repr(C)]
pub struct Host {
    get: extern "C" fn(u32, u32) -> *const f32,
    send: extern "C" fn(u32, u32, f32),
    add: extern "C" fn(f64, f64) -> f64,
}

static mut HOST: *const Host = std::ptr::null();
static mut FRAME: u32 = 0;
static mut EVERY: u32 = 100;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn luna_host_get(lo: u32, hi: u32) -> *const f32;
    fn luna_host_send(lo: u32, hi: u32, amount: f32);
    fn luna_host_add(a: f64, b: f64) -> f64;
}

#[inline(always)]
unsafe fn get(lo: u32, hi: u32) -> *const f32 {
    #[cfg(target_arch = "wasm32")]
    return unsafe { luna_host_get(lo, hi) };
    #[cfg(not(target_arch = "wasm32"))]
    return unsafe { ((*HOST).get)(lo, hi) };
}

#[inline(always)]
unsafe fn send(lo: u32, hi: u32, amount: f32) {
    #[cfg(target_arch = "wasm32")]
    unsafe { luna_host_send(lo, hi, amount) };
    #[cfg(not(target_arch = "wasm32"))]
    unsafe { ((*HOST).send)(lo, hi, amount) };
}

#[inline(always)]
unsafe fn add(a: f64, b: f64) -> f64 {
    #[cfg(target_arch = "wasm32")]
    return unsafe { luna_host_add(a, b) };
    #[cfg(not(target_arch = "wasm32"))]
    return unsafe { ((*HOST).add)(a, b) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_init(host: *const Host) {
    unsafe { HOST = host };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_set_frame(frame: u32, every: u32) {
    unsafe {
        FRAME = frame;
        EVERY = every;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn luna_echo(x: f64) -> f64 {
    x + 1.0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_calls(n: u32) -> f64 {
    let mut acc = 0.0;
    for _ in 0..n {
        acc = unsafe { add(acc, 1.0) };
    }
    acc
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_chunk(sys: u32, n: u32, c0: *mut u8, c1: *mut u8, c2: *mut u8) -> f64 {
    let n = n as usize;
    let f = |c: *mut u8, k: usize| unsafe { wr(c as *mut f32, k * n) };
    let u = |c: *mut u8, k: usize| unsafe { wr(c as *mut u32, k * n) };
    match sys {
        0 => integrate(f(c0, 3), f(c1, 3)),
        1 => steer(u(c0, 2), f(c1, 3), f(c2, 3)),
        2 => flock(f(c0, 3), f(c1, 3)),
        3 => bounds(f(c0, 3), f(c1, 3)),
        4 => cull(f(c0, 3), u(c1, 2)),
        5 => regen(f(c0, 3)),
        6 => cooldown(f(c0, 2)),
        7 => return count(f(c0, 3), u(c1, 2)),
        8 => random(u(c0, 2), f(c1, 3)),
        9 => unsafe { send_sys(u(c0, 2), f(c1, 3), FRAME, EVERY) },
        10 => return read(f(c1, 4)),
        _ => return f64::NAN,
    }
    0.0
}

fn integrate(p: &mut [f32], v: &[f32]) {
    for (p, v) in p.iter_mut().zip(v) {
        *p += v * DT;
    }
}

fn steer(t: &[u32], p: &[f32], v: &mut [f32]) {
    for i in 0..p.len() / 3 {
        let o = unsafe { get(t[2 * i], t[2 * i + 1]) };
        if o.is_null() {
            continue;
        }
        let o = unsafe { rd(o, 3) };
        let (dx, dy, dz) = (o[0] - p[3 * i], o[1] - p[3 * i + 1], o[2] - p[3 * i + 2]);
        let s = STEER_GAIN * DT / (dx * dx + dy * dy + dz * dz + 1.0).sqrt();
        v[3 * i] += dx * s;
        v[3 * i + 1] += dy * s;
        v[3 * i + 2] += dz * s;
    }
}

fn flock(p: &[f32], v: &mut [f32]) {
    let mut a = [0f32; 3 * ANCHORS];
    for k in 0..ANCHORS {
        let o = unsafe { rd(get(k as u32, 1), 3) };
        a[3 * k..3 * k + 3].copy_from_slice(o);
    }
    let c = COHESION * DT;
    for i in 0..p.len() / 3 {
        let (x, y, z) = (p[3 * i], p[3 * i + 1], p[3 * i + 2]);
        let (mut best, mut bi) = (f32::INFINITY, 0);
        for k in 0..ANCHORS {
            let (dx, dy, dz) = (a[3 * k] - x, a[3 * k + 1] - y, a[3 * k + 2] - z);
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2 < best {
                best = d2;
                bi = k;
            }
        }
        v[3 * i] += (a[3 * bi] - x) * c;
        v[3 * i + 1] += (a[3 * bi + 1] - y) * c;
        v[3 * i + 2] += (a[3 * bi + 2] - z) * c;
    }
}

fn bounds(p: &mut [f32], v: &mut [f32]) {
    for (p, v) in p.iter_mut().zip(v) {
        if *p > BOUND {
            *p = BOUND;
            *v = -*v;
        } else if *p < -BOUND {
            *p = -BOUND;
            *v = -*v;
        }
    }
}

fn cull(p: &[f32], f: &mut [u32]) {
    for i in 0..p.len() / 3 {
        let (x, y, z) = (p[3 * i], p[3 * i + 1], p[3 * i + 2]);
        f[2 * i] = (x * x + y * y + z * z < VIEW_R2) as u32;
    }
}

fn regen(h: &mut [f32]) {
    for h in h.chunks_exact_mut(3) {
        h[0] = (h[0] + h[2] * DT).max(0.0).min(h[1]);
    }
}

fn cooldown(c: &mut [f32]) {
    for c in c.chunks_exact_mut(2) {
        let mut t = c[0] - DT;
        if t <= 0.0 {
            t += c[1];
        }
        c[0] = t;
    }
}

fn count(h: &[f32], f: &[u32]) -> f64 {
    let mut k = 0;
    for i in 0..f.len() / 2 {
        if f[2 * i] != 0 && h[3 * i] < 0.5 * h[3 * i + 1] {
            k += 1;
        }
    }
    k as f64
}

fn random(t: &[u32], a: &mut [f32]) {
    for i in 0..t.len() / 2 {
        let o = unsafe { get(t[2 * i], t[2 * i + 1]) };
        if o.is_null() {
            continue;
        }
        let o = unsafe { rd(o, 3) };
        a[3 * i] += o[0];
        a[3 * i + 1] += o[1];
        a[3 * i + 2] += o[2];
    }
}

fn send_sys(e: &[u32], h: &[f32], frame: u32, every: u32) {
    for i in 0..e.len() / 2 {
        let lo = e[2 * i];
        if (lo + frame) % every == 0 {
            unsafe { send(lo, e[2 * i + 1], h[3 * i]) };
        }
    }
}

/// Event records: entity (two u32s), amount (f32), padding.
fn read(r: &[f32]) -> f64 {
    r.chunks_exact(4).map(|r| r[2] as f64).sum()
}
