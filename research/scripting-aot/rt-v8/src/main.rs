//! The bench script module on V8 (the `v8` crate, JIT) with luna's own `luna` runtime: the
//! runtime's `run_chunk` gets the entity column and one external `ArrayBuffer` per term column,
//! detached after the call, as on QuickJS-NG.

use std::cell::RefCell;
use std::ffi::c_void;

use bench::{Chunk, Script, SysDesc};

thread_local! {
    /// The evaluated `luna` module of the isolate being set up, for the bench script's import.
    static LUNA: RefCell<Option<v8::Global<v8::Module>>> = const { RefCell::new(None) };
}

unsafe extern "C" fn keep(_: *mut c_void, _: usize, _: *mut c_void) {}

fn buffer<'s>(scope: &mut v8::PinScope<'s, '_>, bytes: Vec<u8>) -> v8::Local<'s, v8::ArrayBuffer> {
    let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
    v8::ArrayBuffer::with_backing_store(scope, &store)
}

fn as_bytes<T: Copy>(v: &[T]) -> Vec<u8> {
    // SAFETY: plain numbers.
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) }
        .to_vec()
}

/// An external `ArrayBuffer` over `bytes` bytes at `p`.
fn external<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    p: *const u8,
    bytes: usize,
) -> v8::Local<'s, v8::ArrayBuffer> {
    // SAFETY: the bytes stay valid for the call; the buffer is detached after it and never frees
    // them.
    let store = unsafe {
        v8::ArrayBuffer::new_backing_store_from_ptr(
            p as *mut c_void,
            bytes,
            keep,
            std::ptr::null_mut(),
        )
    }
    .make_shared();
    v8::ArrayBuffer::with_backing_store(scope, &store)
}

fn host_id(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let name = args.get(0).to_rust_string_lossy(scope);
    rv.set_int32(bench::host_id(&name));
}

fn host_get(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let e = args.get(0).number_value(scope).unwrap_or(0.0);
    let id = args.get(1).uint32_value(scope).unwrap_or(0);
    match bench::host_get(e, id) {
        Some(b) => {
            let ab = buffer(scope, b.to_vec());
            rv.set(ab.into());
        }
        None => rv.set_int32(-2),
    }
}

fn host_events(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let ch = args.get(0).uint32_value(scope).unwrap_or(0);
    let since = args.get(1).number_value(scope).unwrap_or(0.0);
    let ev = bench::host_events(ch, since);
    let items: [v8::Local<v8::Value>; 6] = [
        v8::Number::new(scope, ev.next).into(),
        v8::Integer::new_from_unsigned(scope, ev.size).into(),
        buffer(scope, as_bytes(&ev.headers)).into(),
        buffer(scope, ev.records).into(),
        buffer(scope, ev.payloads).into(),
        buffer(scope, as_bytes(&ev.offsets)).into(),
    ];
    rv.set(v8::Array::new_with_elements(scope, &items).into());
}

fn host_send(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let ch = args.get(0).uint32_value(scope).unwrap_or(0);
    let ab: v8::Local<v8::ArrayBuffer> = args.get(1).try_into().unwrap();
    let len = ab.byte_length();
    let bytes = match ab.data() {
        // SAFETY: the record's bytes, alive for the call.
        Some(p) => unsafe { std::slice::from_raw_parts(p.as_ptr() as *const u8, len) },
        None => &[],
    };
    bench::host_send(ch, bytes);
    rv.set_int32(0);
}

fn resolve<'s>(
    context: v8::Local<'s, v8::Context>,
    specifier: v8::Local<'s, v8::String>,
    _: v8::Local<'s, v8::FixedArray>,
    _: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Module>> {
    v8::callback_scope!(unsafe scope, context);
    assert_eq!(specifier.to_rust_string_lossy(scope), "luna");
    LUNA.with(|m| m.borrow().as_ref().map(|m| v8::Local::new(scope, m)))
}

fn compile<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
    text: &str,
) -> Option<v8::Local<'s, v8::Module>> {
    let resource = v8::String::new(scope, name).unwrap();
    let origin = v8::ScriptOrigin::new(
        scope,
        resource.into(),
        0,
        0,
        false,
        0,
        None,
        false,
        false,
        true,
        None,
    );
    let code = v8::String::new(scope, text).unwrap();
    let mut source = v8::script_compiler::Source::new(code, Some(&origin));
    v8::script_compiler::compile_module(scope, &mut source)
}

struct V8 {
    isolate: v8::OwnedIsolate,
    context: v8::Global<v8::Context>,
    run_chunk: v8::Global<v8::Function>,
    systems: String,
}

fn get<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    o: v8::Local<'s, v8::Object>,
    name: &str,
) -> v8::Local<'s, v8::Value> {
    let key = v8::String::new(scope, name).unwrap();
    o.get(scope, key.into()).unwrap()
}

fn call<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    o: v8::Local<'s, v8::Object>,
    name: &str,
    args: &[v8::Local<'s, v8::Value>],
) {
    let f: v8::Local<v8::Function> = get(scope, o, name).try_into().unwrap();
    f.call(scope, o.into(), args).expect("the call returns");
}

impl V8 {
    fn new(js: &str) -> V8 {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let platform = v8::new_default_platform(0, false).make_shared();
            v8::V8::initialize_platform(platform);
            v8::V8::initialize();
        });
        let mut isolate = v8::Isolate::new(v8::CreateParams::default());
        let (context, run_chunk, systems) = {
            v8::scope!(let hs, &mut isolate);
            let context = v8::Context::new(hs, Default::default());
            let scope = &mut v8::ContextScope::new(hs, context);
            let global = context.global(scope);
            for (name, f) in [
                ("__host_id", v8::Function::new(scope, host_id).unwrap()),
                ("__host_get", v8::Function::new(scope, host_get).unwrap()),
                (
                    "__host_events",
                    v8::Function::new(scope, host_events).unwrap(),
                ),
                ("__host_send", v8::Function::new(scope, host_send).unwrap()),
            ] {
                let key = v8::String::new(scope, name).unwrap();
                global.set(scope, key.into(), f.into());
            }
            let code = v8::String::new(scope, tsjs::RAW_JS).unwrap();
            v8::Script::compile(scope, code, None)
                .unwrap()
                .run(scope)
                .unwrap();
            let raw: v8::Local<v8::Object> = get(scope, global, "__luna_raw").try_into().unwrap();
            let luna = compile(scope, "luna", &tsjs::luna_js()).expect("luna.js compiles");
            luna.instantiate_module(scope, resolve)
                .expect("luna.js links");
            luna.evaluate(scope).expect("luna.js runs");
            LUNA.with(|m| *m.borrow_mut() = Some(v8::Global::new(scope, luna)));
            let module = compile(scope, tsjs_entry(), js).expect("the bench script compiles");
            module
                .instantiate_module(scope, resolve)
                .expect("the bench script links");
            call(scope, raw, "begin_eval", &[]);
            module.evaluate(scope).expect("the bench script runs");
            scope.perform_microtask_checkpoint();
            assert_eq!(
                module.get_status(),
                v8::ModuleStatus::Evaluated,
                "the bench script evaluates"
            );
            call(scope, raw, "end_eval", &[]);
            let ns = module.get_module_namespace();
            call(scope, raw, "load", &[ns]);
            let run: v8::Local<v8::Function> = get(scope, raw, "run_chunk").try_into().unwrap();
            let list = get(scope, global, "__systems");
            let systems = v8::json::stringify(scope, list)
                .unwrap()
                .to_rust_string_lossy(scope);
            (
                v8::Global::new(scope, context),
                v8::Global::new(scope, run),
                systems,
            )
        };
        V8 {
            isolate,
            context,
            run_chunk,
            systems,
        }
    }
}

fn tsjs_entry() -> &'static str {
    "bench.js"
}

impl Script for V8 {
    fn systems(&mut self) -> Vec<SysDesc> {
        bench::parse_systems(&self.systems)
    }

    fn chunk(&mut self, sys: usize, c: &Chunk) -> f64 {
        v8::scope_with_context!(let scope, &mut self.isolate, &self.context);
        let run = v8::Local::new(scope, &self.run_chunk);
        let mut bufs = Vec::with_capacity(c.cols.len() + 1);
        let ents = external(scope, c.entities, c.len * 8);
        bufs.push(ents);
        let mut cols: Vec<v8::Local<v8::Value>> = Vec::with_capacity(c.cols.len());
        for (&p, &size) in c.cols.iter().zip(c.sizes) {
            let b = external(scope, p, c.len * size);
            bufs.push(b);
            cols.push(b.into());
        }
        let cols = v8::Array::new_with_elements(scope, &cols);
        let args: [v8::Local<v8::Value>; 7] = [
            v8::Integer::new_from_unsigned(scope, sys as u32).into(),
            v8::Integer::new_from_unsigned(scope, c.len as u32).into(),
            ents.into(),
            cols.into(),
            v8::null(scope).into(),
            v8::Number::new(scope, c.dt).into(),
            v8::Number::new(scope, c.step).into(),
        ];
        let undef = v8::undefined(scope).into();
        let r = run.call(scope, undef, &args).expect("the system runs");
        for b in bufs {
            b.detach(None);
        }
        r.number_value(scope).unwrap_or(0.0)
    }
}

fn main() {
    let js = tsjs::bench_js();
    bench::main_for("v8", &mut |_| Some(Box::new(V8::new(&js))));
}
