//! The bench script module on QuickJS-NG (rquickjs) with luna's own `luna` runtime, as luna's
//! script host runs it: the runtime's `run_chunk` gets the entity column and one external
//! `ArrayBuffer` per term column (`JS_NewArrayBuffer` with no free function), detached after
//! the call; the views' accessors read and write them in place.

use bench::{Chunk, Script, SysDesc};
use rquickjs::loader::{Loader, Resolver};
use rquickjs::{
    Array, ArrayBuffer, Context, Ctx, Error, Function, Module, Object, Persistent, Runtime, Value,
    qjs,
};

/// The script's file name in QuickJS-NG.
pub const ENTRY: &str = "bench.js";

struct Files(String);

impl Resolver for Files {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<rquickjs::loader::ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        match name {
            "luna" | ENTRY => Ok(name.into()),
            _ => Err(Error::new_resolving(base, name)),
        }
    }
}

impl Loader for Files {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _: Option<rquickjs::loader::ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, rquickjs::module::Declared>> {
        match name {
            "luna" => Module::declare(ctx.clone(), name, tsjs::luna_js()),
            _ => Module::declare(ctx.clone(), name, self.0.clone()),
        }
    }
}

/// The host functions luna's raw object takes from the harness.
fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let g = ctx.globals();
    g.set(
        "__host_id",
        Function::new(ctx.clone(), |name: String| bench::host_id(&name))?,
    )?;
    let get = |ctx: Ctx<'js>, e: f64, id: u32| -> rquickjs::Result<Value<'js>> {
        match bench::host_get(e, id) {
            Some(b) => Ok(ArrayBuffer::new(ctx, b.to_vec())?.into_value()),
            None => Ok(Value::new_int(ctx, -2)),
        }
    };
    g.set("__host_get", Function::new(ctx.clone(), get)?)?;
    let events = |ctx: Ctx<'js>, ch: u32, since: f64| -> rquickjs::Result<Array<'js>> {
        let ev = bench::host_events(ch, since);
        let a = Array::new(ctx.clone())?;
        a.set(0, ev.next)?;
        a.set(1, ev.size)?;
        a.set(2, ArrayBuffer::new(ctx.clone(), ev.headers)?)?;
        a.set(3, ArrayBuffer::new(ctx.clone(), ev.records)?)?;
        a.set(4, ArrayBuffer::new(ctx.clone(), ev.payloads)?)?;
        a.set(5, ArrayBuffer::new(ctx.clone(), ev.offsets)?)?;
        Ok(a)
    };
    g.set("__host_events", Function::new(ctx.clone(), events)?)?;
    let send = |ch: u32, record: ArrayBuffer<'js>, _payload: ArrayBuffer<'js>| -> i32 {
        // SAFETY: the record buffer is not touched by JS during the call.
        bench::host_send(ch, unsafe { record.as_bytes() }.unwrap_or(&[]));
        0
    };
    g.set("__host_send", Function::new(ctx.clone(), send)?)?;
    Ok(())
}

/// An external `ArrayBuffer` over `len` bytes at `ptr`.
///
/// # Safety
/// The bytes must stay valid until the buffer is detached.
pub unsafe fn external<'js>(ctx: &Ctx<'js>, ptr: *const u8, len: usize) -> ArrayBuffer<'js> {
    unsafe {
        let ptr = if len == 0 {
            std::ptr::NonNull::dangling().as_ptr()
        } else {
            ptr as *mut u8
        };
        let v = qjs::JS_NewArrayBuffer(
            ctx.as_raw().as_ptr(),
            ptr,
            len as _,
            0,
            None,
            std::ptr::null_mut(),
            false,
        );
        ArrayBuffer::from_value(Value::from_raw(ctx.clone(), v)).expect("an ArrayBuffer")
    }
}

/// The text of the pending exception.
pub fn caught(ctx: &Ctx, e: Error) -> String {
    if !matches!(e, Error::Exception) {
        return e.to_string();
    }
    let v = ctx.catch();
    match v.as_object() {
        Some(o) => format!(
            "{}: {}\n{}",
            o.get::<_, String>("name").unwrap_or_default(),
            o.get::<_, String>("message").unwrap_or_default(),
            o.get::<_, String>("stack").unwrap_or_default()
        ),
        None => format!("{v:?}"),
    }
}

/// One QuickJS-NG runtime with the bench script loaded.
pub struct Qjs {
    pub raw: Persistent<Object<'static>>,
    /// The script's systems' `run` functions, by registration index.
    pub runs: Vec<Persistent<Function<'static>>>,
    pub ctx: Context,
    pub rt: Runtime,
}

impl Qjs {
    /// Loads the bench script; `js` is its JavaScript. Call inside [`bench::with_world`].
    pub fn new(js: &str) -> Qjs {
        let rt = Runtime::new().unwrap();
        // Required on wasm32, where QuickJS cannot find the stack's end by itself; luna sets it
        // everywhere.
        rt.set_max_stack_size(512 * 1024);
        rt.set_loader(Files(js.into()), Files(js.into()));
        let ctx = Context::full(&rt).unwrap();
        let (raw, runs) = ctx.with(|ctx| {
            let r = (|| -> rquickjs::Result<_> {
                install(&ctx)?;
                ctx.eval::<(), _>(tsjs::RAW_JS)?;
                let raw: Object = ctx.globals().get("__luna_raw")?;
                Module::import(&ctx, "luna")?.finish::<Object>()?;
                raw.get::<_, Function>("begin_eval")?.call::<_, ()>(())?;
                let ns = Module::import(&ctx, ENTRY)?.finish::<Object>()?;
                raw.get::<_, Function>("end_eval")?.call::<_, ()>(())?;
                raw.get::<_, Function>("load")?.call::<_, ()>((ns,))?;
                Ok(raw)
            })();
            let raw = r
                .map_err(|e| caught(&ctx, e))
                .expect("the bench script loads");
            let list: Array = ctx.globals().get("__runs").unwrap();
            let runs = list
                .iter::<Function>()
                .map(|f| Persistent::save(&ctx, f.unwrap()))
                .collect();
            (Persistent::save(&ctx, raw), runs)
        });
        Qjs { raw, runs, ctx, rt }
    }

    /// The systems the script registered.
    pub fn systems(&self) -> Vec<SysDesc> {
        self.ctx.with(|ctx| {
            let v: Value = ctx.globals().get("__systems").unwrap();
            let json = ctx.json_stringify(v).unwrap().unwrap().to_string().unwrap();
            bench::parse_systems(&json)
        })
    }

    /// Runs one call of system `sys` through the runtime's `run_chunk`.
    pub fn run_chunk(&self, sys: usize, c: &Chunk) -> f64 {
        self.ctx.with(|ctx| {
            let raw = self.raw.clone().restore(&ctx).unwrap();
            let run: Function = raw.get("run_chunk").unwrap();
            // SAFETY: the columns and entities outlive the call; every buffer is detached after it.
            let mut bufs = Vec::with_capacity(c.cols.len() + 1);
            let ents = unsafe { external(&ctx, c.entities, c.len * 8) };
            bufs.push(ents.clone());
            let cols = Array::new(ctx.clone()).unwrap();
            for (k, (&p, &size)) in c.cols.iter().zip(c.sizes).enumerate() {
                let b = unsafe { external(&ctx, p, c.len * size) };
                cols.set(k, b.clone()).unwrap();
                bufs.push(b);
            }
            let r = run.call::<_, Value>((
                sys as u32,
                c.len as u32,
                ents,
                cols,
                Value::new_null(ctx.clone()),
                c.dt,
                c.step,
            ));
            for mut b in bufs {
                b.detach();
            }
            match r {
                Ok(v) => v.as_number().unwrap_or(0.0),
                Err(e) => panic!("{}", caught(&ctx, e)),
            }
        })
    }
}

impl Script for Qjs {
    fn systems(&mut self) -> Vec<SysDesc> {
        Qjs::systems(self)
    }

    fn chunk(&mut self, sys: usize, c: &Chunk) -> f64 {
        self.run_chunk(sys, c)
    }
}
