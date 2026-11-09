//! Boa, a JavaScript engine in Rust. Chunk columns are copied into two ArrayBuffers the script
//! views as Float32Arrays, and the positions copied back. A library so the browser harness can
//! run the same binding inside wasm32.

use bench_core::Runtime;
use boa_engine::object::builtins::JsArrayBuffer;
use boa_engine::{Context, JsArgs, JsObject, JsValue, NativeFunction, Source, js_string};

const SCRIPT: &str = include_str!("../../../scripts/bench.js");

pub struct Boa {
    ctx: Context,
    integrate: JsObject,
    mandel: JsObject,
    host_loop: JsObject,
    cb: JsObject,
    gc: JsObject,
    cols: (JsArrayBuffer, JsArrayBuffer),
    copy: bool,
}

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
}

fn bytes_mut(v: &mut [f32]) -> &mut [u8] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, std::mem::size_of_val(v)) }
}

impl Boa {
    pub fn new() -> Boa {
        let mut ctx = Context::default();
        ctx.register_global_callable(
            js_string!("host_add"),
            2,
            NativeFunction::from_fn_ptr(|_, args, _| {
                let a = args.get_or_undefined(0).as_number().unwrap_or(0.0);
                let b = args.get_or_undefined(1).as_number().unwrap_or(0.0);
                Ok(JsValue::from(a + b))
            }),
        )
        .unwrap();
        ctx.eval(Source::from_bytes(SCRIPT)).unwrap();
        let get = |ctx: &mut Context, name: &str| {
            ctx.global_object()
                .get(js_string!(name), ctx)
                .unwrap()
                .as_callable()
                .unwrap()
        };
        let n = 12 * bench_core::CHUNK;
        let p = JsArrayBuffer::new(n, &mut ctx).unwrap();
        let v = JsArrayBuffer::new(n, &mut ctx).unwrap();
        get(&mut ctx, "set_cols")
            .call(
                &JsValue::undefined(),
                &[p.clone().into(), v.clone().into()],
                &mut ctx,
            )
            .unwrap();
        Boa {
            integrate: get(&mut ctx, "integrate"),
            mandel: get(&mut ctx, "mandel"),
            host_loop: get(&mut ctx, "host_loop"),
            cb: get(&mut ctx, "cb"),
            gc: get(&mut ctx, "gc_frame"),
            cols: (p, v),
            copy: true,
            ctx,
        }
    }

    fn call(&mut self, f: &JsObject, args: &[JsValue]) -> f64 {
        f.call(&JsValue::undefined(), args, &mut self.ctx)
            .unwrap()
            .as_number()
            .unwrap_or(0.0)
    }
}

impl Default for Boa {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime for Boa {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        let len = std::mem::size_of_val(pos);
        if self.copy {
            self.cols.0.data_mut().unwrap()[..len].copy_from_slice(bytes(pos));
            self.cols.1.data_mut().unwrap()[..len].copy_from_slice(bytes(vel));
        }
        let f = self.integrate.clone();
        let args = [
            JsValue::from(n as i32),
            JsValue::from(dt as f64),
            JsValue::from(0),
            JsValue::from(0),
        ];
        self.call(&f, &args);
        if self.copy {
            bytes_mut(pos).copy_from_slice(&self.cols.0.data().unwrap()[..len]);
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        let f = self.mandel.clone();
        self.call(&f, &[w.into(), h.into(), maxit.into()]) as i64
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        let f = self.host_loop.clone();
        self.call(&f, &[n.into()]) as i64
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        let f = self.cb.clone();
        let mut sum = 0i64;
        for i in 0..n {
            sum += self.call(&f, &[i.into()]) as i64;
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        let f = self.gc.clone();
        self.call(&f, &[frame.into()])
    }

    fn set_copy(&mut self, copy: bool) -> bool {
        self.copy = copy;
        true
    }
}
