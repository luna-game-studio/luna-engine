//! The systems in JavaScript on QuickJS-NG (rquickjs), reading and writing the chunk's columns
//! in place: per chunk, one ArrayBuffer per term over the column's bytes (`JS_NewArrayBuffer`
//! with no free function) and a typed array on it, detached after the call. A library so the
//! browser harness runs the same binding compiled into the engine module.

use std::cell::Cell;

use ecs_host::{Col, Script, View};
use rquickjs::function::Args;
use rquickjs::{ArrayBuffer, Context, Ctx, Function, Runtime, TypedArray, Value, qjs};

const SRC: &str = include_str!("../../scripts/systems.js");

thread_local! {
    static SCRATCH: Cell<*mut f32> = const { Cell::new(std::ptr::null_mut()) };
}

pub struct Qjs {
    _rt: Runtime,
    ctx: Context,
}

impl Qjs {
    pub fn new() -> Qjs {
        let rt = Runtime::new().unwrap();
        // Required on wasm32, where QuickJS cannot find the stack's end by itself.
        rt.set_max_stack_size(512 * 1024);
        let ctx = Context::full(&rt).unwrap();
        ctx.with(|ctx| -> rquickjs::Result<()> {
            let g = ctx.globals();
            let get = |lo: u32, hi: u32| -> i32 {
                match ecs_host::host_get(lo, hi) {
                    Some(p) => {
                        // SAFETY: `p` points at a Pos (3 floats); the scratch holds 3 floats.
                        SCRATCH.with(|s| unsafe { std::ptr::copy_nonoverlapping(p, s.get(), 3) });
                        0
                    }
                    None => -1,
                }
            };
            g.set("host_get", Function::new(ctx.clone(), get)?)?;
            let send = |lo: u32, hi: u32, a: f64| ecs_host::host_send(lo, hi, a as f32);
            g.set("host_send", Function::new(ctx.clone(), send)?)?;
            g.set(
                "host_despawn",
                Function::new(ctx.clone(), ecs_host::host_despawn)?,
            )?;
            let spawn = |a: f64, b: f64, c: f64, d: f64, e: f64, f: f64| {
                ecs_host::host_spawn(
                    [a as f32, b as f32, c as f32],
                    [d as f32, e as f32, f as f32],
                )
            };
            g.set("host_spawn", Function::new(ctx.clone(), spawn)?)?;
            ctx.eval::<(), _>(SRC)?;
            let buf = ArrayBuffer::new(ctx.clone(), vec![0u8; 12])?;
            SCRATCH.with(|s| s.set(buf.as_raw().unwrap().as_ptr() as *mut f32));
            let scratch = TypedArray::<f32>::from_arraybuffer(buf)?;
            g.get::<_, Function>("set_scratch")?
                .call::<_, ()>((scratch.clone(),))?;
            g.set("__scratch", scratch)?;
            Ok(())
        })
        .unwrap();
        Qjs { _rt: rt, ctx }
    }
}

impl Default for Qjs {
    fn default() -> Self {
        Self::new()
    }
}

/// An ArrayBuffer over `c`'s bytes and a typed array on it.
fn view<'js>(ctx: &Ctx<'js>, c: &Col) -> (ArrayBuffer<'js>, Value<'js>) {
    // SAFETY: the bytes outlive the call; the buffer has no free function and is detached after
    // the call.
    let ab = unsafe {
        let raw = qjs::JS_NewArrayBuffer(
            ctx.as_raw().as_ptr(),
            c.ptr,
            c.bytes as _,
            0,
            None,
            std::ptr::null_mut(),
            false,
        );
        ArrayBuffer::from_value(Value::from_raw(ctx.clone(), raw)).unwrap()
    };
    let v = match c.view {
        View::F32 => TypedArray::<f32>::from_arraybuffer(ab.clone())
            .unwrap()
            .into_value(),
        View::U32 => TypedArray::<u32>::from_arraybuffer(ab.clone())
            .unwrap()
            .into_value(),
    };
    (ab, v)
}

impl Script for Qjs {
    fn set_frame(&mut self, frame: u32, every: u32) {
        self.ctx.with(|ctx| {
            let f: Function = ctx.globals().get("set_frame").unwrap();
            f.call::<_, ()>((frame, every)).unwrap();
        });
    }

    fn chunk(&mut self, sys: u32, n: usize, cols: &[Col]) -> f64 {
        self.ctx.with(|ctx| {
            let run: Function = ctx.globals().get("run").unwrap();
            let mut bufs = Vec::with_capacity(3);
            let mut args = Args::new(ctx.clone(), 2 + 2 * cols.len());
            args.push_arg(sys).unwrap();
            args.push_arg(n as f64).unwrap();
            for c in cols {
                let (ab, v) = view(&ctx, c);
                bufs.push(ab);
                args.push_arg(v).unwrap();
                args.push_arg(0).unwrap();
            }
            let r: f64 = run.call_arg(args).unwrap();
            for mut ab in bufs {
                ab.detach();
            }
            r
        })
    }
}
