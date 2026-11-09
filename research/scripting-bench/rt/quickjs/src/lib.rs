//! QuickJS-NG through rquickjs. Chunk columns are copied into two ArrayBuffers the script views
//! as Float32Arrays, and the positions copied back. A library so the browser harness can run
//! the same binding inside wasm32.

use bench_core::Runtime;
use rquickjs::{ArrayBuffer, Context, Function, Object, Runtime as JsRuntime};

const SCRIPT: &str = include_str!("../../../scripts/bench.js");

/// The bit-agreement check (`scripts/mathbits.js`).
pub const MATHBITS: &str = include_str!("../../../scripts/mathbits.js");

/// Runs `scripts/mathbits.js` in a fresh context and returns its JSON text.
pub fn mathbits() -> String {
    let rt = JsRuntime::new().unwrap();
    rt.set_max_stack_size(512 * 1024);
    let ctx = Context::full(&rt).unwrap();
    ctx.with(|ctx| {
        ctx.eval::<(), _>(MATHBITS).unwrap();
        ctx.eval::<String, _>("mathbits()").unwrap()
    })
}

pub struct Qjs {
    _rt: JsRuntime,
    ctx: Context,
    copy: bool,
}

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

impl Qjs {
    pub fn new() -> rquickjs::Result<Qjs> {
        let rt = JsRuntime::new()?;
        // Required on wasm32, where QuickJS cannot find the stack's end by itself.
        rt.set_max_stack_size(512 * 1024);
        let ctx = Context::full(&rt)?;
        ctx.with(|ctx| -> rquickjs::Result<()> {
            let g = ctx.globals();
            g.set(
                "host_add",
                Function::new(ctx.clone(), |a: i32, b: i32| a.wrapping_add(b))?,
            )?;
            ctx.eval::<(), _>(SCRIPT)?;
            let n = 12 * bench_core::CHUNK;
            let p = ArrayBuffer::new(ctx.clone(), vec![0u8; n])?;
            let v = ArrayBuffer::new(ctx.clone(), vec![0u8; n])?;
            g.get::<_, Function>("set_cols")?
                .call::<_, ()>((p.clone(), v.clone()))?;
            g.set("__pos", p)?;
            g.set("__vel", v)?;
            Ok(())
        })?;
        Ok(Qjs {
            _rt: rt,
            ctx,
            copy: true,
        })
    }

    fn func<'js>(g: &Object<'js>, name: &str) -> Function<'js> {
        g.get(name).unwrap()
    }
}

impl Runtime for Qjs {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        let copy = self.copy;
        self.ctx.with(|ctx| {
            let g = ctx.globals();
            let p: ArrayBuffer = g.get("__pos").unwrap();
            let v: ArrayBuffer = g.get("__vel").unwrap();
            let (pr, vr) = (p.as_raw().unwrap(), v.as_raw().unwrap());
            let len = std::mem::size_of_val(pos);
            if copy {
                // SAFETY: both buffers hold 12 * CHUNK bytes and nothing else touches them now.
                unsafe {
                    std::ptr::copy_nonoverlapping(pos.as_ptr() as *const u8, pr.as_ptr() as *mut u8, len);
                    std::ptr::copy_nonoverlapping(bytes(vel).as_ptr(), vr.as_ptr() as *mut u8, len);
                }
            }
            Self::func(&g, "integrate")
                .call::<_, ()>((n as i32, dt as f64, 0, 0))
                .unwrap();
            if copy {
                // SAFETY: as above.
                unsafe {
                    std::ptr::copy_nonoverlapping(pr.as_ptr() as *const u8, pos.as_mut_ptr() as *mut u8, len)
                };
            }
        });
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        self.ctx.with(|ctx| {
            Self::func(&ctx.globals(), "mandel")
                .call::<_, f64>((w, h, maxit))
                .unwrap() as i64
        })
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        self.ctx.with(|ctx| {
            Self::func(&ctx.globals(), "host_loop")
                .call::<_, f64>((n,))
                .unwrap() as i64
        })
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        self.ctx.with(|ctx| {
            let f = Self::func(&ctx.globals(), "cb");
            let mut sum = 0i64;
            for i in 0..n {
                sum += f.call::<_, f64>((i,)).unwrap() as i64;
            }
            sum
        })
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.ctx.with(|ctx| {
            Self::func(&ctx.globals(), "gc_frame")
                .call::<_, f64>((frame,))
                .unwrap()
        })
    }

    fn set_copy(&mut self, copy: bool) -> bool {
        self.copy = copy;
        true
    }
}
