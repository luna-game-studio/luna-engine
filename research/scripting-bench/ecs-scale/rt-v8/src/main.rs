//! The systems in JavaScript on V8 (the `v8` crate), reading and writing the chunk's columns in
//! place: per chunk, one external ArrayBuffer per term over the column's bytes and a typed array
//! on it, detached after the call. `PAR=1` runs chunks on 12 threads, one isolate per thread.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::Once;

use ecs_host::{Col, Mode, Script, View};

const SRC: &str = include_str!("../../scripts/systems.js");

thread_local! {
    /// The isolate's scratch floats `host_get` writes into.
    static SCRATCH: Cell<*mut f32> = const { Cell::new(std::ptr::null_mut()) };
}

struct V8 {
    isolate: v8::OwnedIsolate,
    context: v8::Global<v8::Context>,
    run: v8::Global<v8::Function>,
    set_frame: v8::Global<v8::Function>,
    _scratch: v8::Global<v8::ArrayBuffer>,
}

fn u32_arg(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32) -> u32 {
    args.get(i).uint32_value(scope).unwrap_or(0)
}

fn f32_arg(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32) -> f32 {
    args.get(i).number_value(scope).unwrap_or(0.0) as f32
}

fn host_get(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let (lo, hi) = (u32_arg(scope, &args, 0), u32_arg(scope, &args, 1));
    match ecs_host::host_get(lo, hi) {
        Some(p) => {
            // SAFETY: `p` points at a Pos (3 floats); the scratch holds 3 floats.
            SCRATCH.with(|s| unsafe { std::ptr::copy_nonoverlapping(p, s.get(), 3) });
            rv.set_int32(0);
        }
        None => rv.set_int32(-1),
    }
}

fn host_send(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let (lo, hi) = (u32_arg(scope, &args, 0), u32_arg(scope, &args, 1));
    ecs_host::host_send(lo, hi, f32_arg(scope, &args, 2));
}

fn host_despawn(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let (lo, hi) = (u32_arg(scope, &args, 0), u32_arg(scope, &args, 1));
    ecs_host::host_despawn(lo, hi);
}

fn host_spawn(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let f: [f32; 6] = std::array::from_fn(|i| f32_arg(scope, &args, i as i32));
    ecs_host::host_spawn([f[0], f[1], f[2]], [f[3], f[4], f[5]]);
}

unsafe extern "C" fn keep(_: *mut c_void, _: usize, _: *mut c_void) {}

impl V8 {
    fn new() -> V8 {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            let platform = v8::new_default_platform(0, false).make_shared();
            v8::V8::initialize_platform(platform);
            v8::V8::initialize();
        });
        let mut isolate = v8::Isolate::new(v8::CreateParams::default());
        let (context, run, set_frame, scratch) = {
            v8::scope!(let hs, &mut isolate);
            let context = v8::Context::new(hs, Default::default());
            let scope = &mut v8::ContextScope::new(hs, context);
            let global = context.global(scope);
            for (name, f) in [
                ("host_get", v8::Function::new(scope, host_get).unwrap()),
                ("host_send", v8::Function::new(scope, host_send).unwrap()),
                (
                    "host_despawn",
                    v8::Function::new(scope, host_despawn).unwrap(),
                ),
                ("host_spawn", v8::Function::new(scope, host_spawn).unwrap()),
            ] {
                let key = v8::String::new(scope, name).unwrap();
                global.set(scope, key.into(), f.into());
            }
            let code = v8::String::new(scope, SRC).unwrap();
            v8::Script::compile(scope, code, None)
                .unwrap()
                .run(scope)
                .unwrap();
            let get = |scope: &mut v8::ContextScope<v8::HandleScope>, name: &str| {
                let key = v8::String::new(scope, name).unwrap();
                let f: v8::Local<v8::Function> =
                    global.get(scope, key.into()).unwrap().try_into().unwrap();
                v8::Global::new(scope, f)
            };
            let scratch = v8::ArrayBuffer::new(scope, 12);
            SCRATCH.with(|s| s.set(scratch.data().unwrap().as_ptr() as *mut f32));
            let view = v8::Float32Array::new(scope, scratch, 0, 3).unwrap();
            let set_scratch = get(scope, "set_scratch");
            let set_scratch = v8::Local::new(scope, &set_scratch);
            let undef = v8::undefined(scope).into();
            set_scratch.call(scope, undef, &[view.into()]).unwrap();
            let (run, set_frame) = (get(scope, "run"), get(scope, "set_frame"));
            (
                v8::Global::new(scope, context),
                run,
                set_frame,
                v8::Global::new(scope, scratch),
            )
        };
        V8 {
            isolate,
            context,
            run,
            set_frame,
            _scratch: scratch,
        }
    }
}

impl Script for V8 {
    fn set_frame(&mut self, frame: u32, every: u32) {
        v8::scope_with_context!(let scope, &mut self.isolate, &self.context);
        let f = v8::Local::new(scope, &self.set_frame);
        let args = [
            v8::Integer::new_from_unsigned(scope, frame).into(),
            v8::Integer::new_from_unsigned(scope, every).into(),
        ];
        let undef = v8::undefined(scope).into();
        f.call(scope, undef, &args).unwrap();
    }

    fn chunk(&mut self, sys: u32, n: usize, cols: &[Col]) -> f64 {
        v8::scope_with_context!(let scope, &mut self.isolate, &self.context);
        let run = v8::Local::new(scope, &self.run);
        let zero: v8::Local<v8::Value> = v8::Integer::new(scope, 0).into();
        let mut args: Vec<v8::Local<v8::Value>> = Vec::with_capacity(8);
        args.push(v8::Integer::new_from_unsigned(scope, sys).into());
        args.push(v8::Number::new(scope, n as f64).into());
        let mut bufs = [None; 3];
        for (k, c) in cols.iter().enumerate() {
            // SAFETY: the column bytes stay valid for the call; the buffer is detached after it
            // and never frees them.
            let store = unsafe {
                v8::ArrayBuffer::new_backing_store_from_ptr(
                    c.ptr as *mut c_void,
                    c.bytes,
                    keep,
                    std::ptr::null_mut(),
                )
            }
            .make_shared();
            let ab = v8::ArrayBuffer::with_backing_store(scope, &store);
            let view: v8::Local<v8::Value> = match c.view {
                View::F32 => v8::Float32Array::new(scope, ab, 0, c.bytes / 4)
                    .unwrap()
                    .into(),
                View::U32 => v8::Uint32Array::new(scope, ab, 0, c.bytes / 4)
                    .unwrap()
                    .into(),
            };
            args.push(view);
            args.push(zero);
            bufs[k] = Some(ab);
        }
        let undef = v8::undefined(scope).into();
        let r = run.call(scope, undef, &args).unwrap();
        for ab in bufs.into_iter().flatten() {
            ab.detach(None);
        }
        r.number_value(scope).unwrap_or(0.0)
    }
}

fn make() -> Box<dyn Script> {
    Box::new(V8::new())
}

fn main() {
    if std::env::var("PAR").as_deref() == Ok("1") {
        ecs_host::main_for("v8-par", Mode::ScriptPar(make));
    } else {
        ecs_host::main_for("v8", Mode::Script(Box::leak(make())));
    }
}
