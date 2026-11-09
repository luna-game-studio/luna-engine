//! V8 through the `v8` crate (rusty_v8, as used by deno_core). Chunk columns are copied into two
//! ArrayBuffers the script views as Float32Arrays, and the positions copied back. `V8_JITLESS=1`
//! runs V8 with `--jitless` (the Ignition interpreter only, as on platforms without JIT).

use bench_core::Runtime;

const SCRIPT: &str = include_str!("../../../scripts/bench.js");

struct V8 {
    isolate: v8::OwnedIsolate,
    context: v8::Global<v8::Context>,
    funcs: [v8::Global<v8::Function>; 5],
    _bufs: [v8::Global<v8::ArrayBuffer>; 2],
    data: [*mut u8; 2],
    copy: bool,
}

const INTEGRATE: usize = 0;
const MANDEL: usize = 1;
const HOST_LOOP: usize = 2;
const CB: usize = 3;
const GC: usize = 4;

fn host_add(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let a = args.get(0).int32_value(scope).unwrap_or(0);
    let b = args.get(1).int32_value(scope).unwrap_or(0);
    rv.set_int32(a.wrapping_add(b));
}

fn jitless() -> bool {
    std::env::var("V8_JITLESS").as_deref() == Ok("1")
}

impl V8 {
    fn new() -> V8 {
        if jitless() {
            v8::V8::set_flags_from_string("--jitless");
        }
        let platform = v8::new_default_platform(0, false).make_shared();
        v8::V8::initialize_platform(platform);
        v8::V8::initialize();
        let mut isolate = v8::Isolate::new(v8::CreateParams::default());
        let (context, funcs, bufs, data) = {
            v8::scope!(let hs, &mut isolate);
            let context = v8::Context::new(hs, Default::default());
            let scope = &mut v8::ContextScope::new(hs, context);
            let global = context.global(scope);
            let name = v8::String::new(scope, "host_add").unwrap();
            let f = v8::Function::new(scope, host_add).unwrap();
            global.set(scope, name.into(), f.into());
            let code = v8::String::new(scope, SCRIPT).unwrap();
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
            let n = 12 * bench_core::CHUNK;
            let p = v8::ArrayBuffer::new(scope, n);
            let v = v8::ArrayBuffer::new(scope, n);
            let data = [
                p.data().unwrap().as_ptr() as *mut u8,
                v.data().unwrap().as_ptr() as *mut u8,
            ];
            let set_cols = get(scope, "set_cols");
            let set_cols = v8::Local::new(scope, &set_cols);
            let undef = v8::undefined(scope).into();
            set_cols.call(scope, undef, &[p.into(), v.into()]).unwrap();
            let funcs = [
                get(scope, "integrate"),
                get(scope, "mandel"),
                get(scope, "host_loop"),
                get(scope, "cb"),
                get(scope, "gc_frame"),
            ];
            let bufs = [v8::Global::new(scope, p), v8::Global::new(scope, v)];
            (v8::Global::new(scope, context), funcs, bufs, data)
        };
        V8 {
            isolate,
            context,
            funcs,
            _bufs: bufs,
            data,
            copy: true,
        }
    }

    /// Calls function `f` with numeric arguments and returns its result as a number.
    fn call(&mut self, f: usize, args: &[f64]) -> f64 {
        v8::scope_with_context!(let scope, &mut self.isolate, &self.context);
        let func = v8::Local::new(scope, &self.funcs[f]);
        let args: Vec<v8::Local<v8::Value>> = args
            .iter()
            .map(|&a| v8::Number::new(scope, a).into())
            .collect();
        let undef = v8::undefined(scope).into();
        let r = func.call(scope, undef, &args).unwrap();
        r.number_value(scope).unwrap_or(0.0)
    }
}

impl Runtime for V8 {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        let len = std::mem::size_of_val(pos);
        if self.copy {
            // SAFETY: both buffers hold 12 * CHUNK bytes and stay alive through `_bufs`.
            unsafe {
                std::ptr::copy_nonoverlapping(pos.as_ptr() as *const u8, self.data[0], len);
                std::ptr::copy_nonoverlapping(vel.as_ptr() as *const u8, self.data[1], len);
            }
        }
        self.call(INTEGRATE, &[n as f64, dt as f64, 0.0, 0.0]);
        if self.copy {
            // SAFETY: as above.
            unsafe { std::ptr::copy_nonoverlapping(self.data[0], pos.as_mut_ptr() as *mut u8, len) };
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        self.call(MANDEL, &[w as f64, h as f64, maxit as f64]) as i64
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        self.call(HOST_LOOP, &[n as f64]) as i64
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        // One scope for all calls, as a host calling a script per chunk would keep.
        v8::scope_with_context!(let scope, &mut self.isolate, &self.context);
        let func = v8::Local::new(scope, &self.funcs[CB]);
        let mut sum = 0i64;
        for i in 0..n {
            let undef = v8::undefined(scope).into();
            let arg = v8::Integer::new(scope, i).into();
            let r = func.call(scope, undef, &[arg]).unwrap();
            sum += r.int32_value(scope).unwrap_or(0) as i64;
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.call(GC, &[frame as f64])
    }

    fn set_copy(&mut self, copy: bool) -> bool {
        self.copy = copy;
        true
    }
}

fn main() {
    let (mut rt, ms) = bench_core::timed(V8::new);
    let name = if jitless() { "v8-jitless" } else { "v8" };
    bench_core::main_for(name, ms, &mut rt);
}
