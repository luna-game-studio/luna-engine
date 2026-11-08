//! wasm hot modules run in wasmi. Host functions are imports from `luna_host_v2`; pointers are
//! offsets into the module's memory, so chunk columns are copied in before `run_chunk` and
//! written columns copied back after. Each module runs within the fuel per frame and the memory
//! cap of its manifest's limits, and wasmi's default stack limits (1000 nested calls, 1 MB of
//! values); running out traps, which the host reports as `LIMIT`.

use luna_abi::{HOST_IMPORT_MODULE as HOST, export, status};
use luna_ecs::RawChunk;

use wasmi::{
    AsContext, AsContextMut, Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TrapCode, TypedFunc,
};

use super::{Scope, Terms, resolve};
use crate::ModuleManifest;

type Error = wasmi::Error;

#[derive(Clone, Copy)]
struct Funcs {
    memory: Memory,
    alloc: TypedFunc<(i32, i32), i32>,
    load: TypedFunc<(i32, i64), i32>,
    unload: TypedFunc<(), i32>,
    run_chunk: TypedFunc<(i32, i64, i32, i32, i32, i32), i32>,
    invoke: TypedFunc<(i32, i64, i32, i32), i32>,
    /// Absent in modules that provide no API table.
    api_call: Option<ApiCallFunc>,
}

/// `luna_module_api_call(api, entry, run, input, input_len, output, output_cap)`.
type ApiCallFunc = TypedFunc<(i32, i32, i64, i32, i32, i32, i32), i32>;

struct State {
    /// The handle the module may use right now; host calls with any other handle are refused,
    /// so a module cannot make the host dereference a forged handle.
    scope: u64,
    funcs: Option<Funcs>,
    limits: StoreLimits,
}

pub(crate) struct Instance {
    store: Store<State>,
    funcs: Funcs,
    /// Fuel per frame, and per capability call.
    fuel: u64,
}

/// Host functions linked only for modules whose manifest uses an API table.
const API_IMPORTS: [&str; 2] = ["use_api", "api_call"];

/// Whether the trap is an exhausted limit (fuel, memory, stack): "hit a limit (LIMIT)" or
/// "trapped".
pub(crate) fn trapped(e: &Error) -> &'static str {
    if status(e) == status::LIMIT {
        "hit a limit (LIMIT)"
    } else {
        "trapped"
    }
}

/// `LIMIT` for an exhausted fuel, memory or stack limit, `PANIC` for any other trap.
pub(crate) fn status(e: &Error) -> i32 {
    match e.as_trap_code() {
        Some(TrapCode::OutOfFuel | TrapCode::StackOverflow | TrapCode::GrowthOperationLimited) => {
            status::LIMIT
        }
        _ => status::PANIC,
    }
}

impl Instance {
    /// Instantiates the module within `manifest`'s limits. A module importing host functions its
    /// manifest does not grant is refused.
    pub(crate) fn new(bytes: &[u8], manifest: &ModuleManifest) -> Result<Instance, String> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module =
            Module::new(&engine, bytes).map_err(|e| format!("invalid wasm module: {e}"))?;
        // A module built for another ABI imports another host module, so it could not link.
        let imported_abi = module.imports().find_map(|i| {
            let abi = i
                .module()
                .strip_prefix("luna_host_v")?
                .parse::<u32>()
                .ok()?;
            (abi != luna_abi::ABI_VERSION).then_some(abi)
        });
        if let Some(abi) = imported_abi {
            return Err(super::wrong_abi(abi));
        }
        if manifest.uses.apis.is_empty()
            && let Some(f) = module
                .imports()
                .filter(|i| i.module() == HOST)
                .find(|i| API_IMPORTS.contains(&i.name()))
        {
            return Err(format!(
                "it imports `{}`, which is linked only for a module whose manifest uses an API",
                f.name()
            ));
        }
        let mut linker = Linker::new(&engine);
        link(&mut linker).map_err(|e| e.to_string())?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(manifest.limits.memory_mb as usize * (1 << 20))
            .trap_on_grow_failure(true)
            .build();
        let state = State {
            scope: 0,
            funcs: None,
            limits,
        };
        let mut store = Store::new(&engine, state);
        store.limiter(|s| &mut s.limits);
        let fuel = manifest.limits.fuel_per_frame;
        store.set_fuel(fuel).map_err(|e| e.to_string())?;
        let inst = linker
            .instantiate_and_start(&mut store, &module)
            .map_err(|e| format!("cannot instantiate wasm module: {e}"))?;
        let missing = |name: &'static str| move |e: Error| format!("export `{name}`: {e}");
        let abi = inst
            .get_typed_func::<(), i32>(&store, export::ABI)
            .and_then(|f| f.call(&mut store, ()))
            .map_err(missing(export::ABI))? as u32;
        if abi != luna_abi::ABI_VERSION {
            return Err(super::wrong_abi(abi));
        }
        let funcs = Funcs {
            memory: inst
                .get_memory(&store, "memory")
                .ok_or("the wasm module exports no `memory`")?,
            alloc: inst
                .get_typed_func(&store, export::ALLOC)
                .map_err(missing(export::ALLOC))?,
            load: inst
                .get_typed_func(&store, export::LOAD)
                .map_err(missing(export::LOAD))?,
            unload: inst
                .get_typed_func(&store, export::UNLOAD)
                .map_err(missing(export::UNLOAD))?,
            run_chunk: inst
                .get_typed_func(&store, export::RUN_CHUNK)
                .map_err(missing(export::RUN_CHUNK))?,
            invoke: inst
                .get_typed_func(&store, export::INVOKE)
                .map_err(missing(export::INVOKE))?,
            api_call: inst.get_typed_func(&store, export::API_CALL).ok(),
        };
        store.data_mut().funcs = Some(funcs);
        Ok(Instance { store, funcs, fuel })
    }

    /// Gives the module its fuel per frame again.
    pub(crate) fn refuel(&mut self) {
        // Fuel metering is on, so this cannot fail.
        let _ = self.store.set_fuel(self.fuel);
    }

    /// Runs `luna_module_load` on fresh fuel.
    pub(crate) fn load(&mut self, ctx: u64) -> Result<i32, Error> {
        self.refuel();
        let f = self.funcs.load;
        in_scope(&mut self.store, ctx, |cx| f.call(cx, (0, ctx as i64)))
    }

    pub(crate) fn unload(&mut self) -> Result<i32, Error> {
        self.funcs.unload.call(&mut self.store, ())
    }

    pub(crate) fn run_chunk(
        &mut self,
        system: u32,
        run: u64,
        c: &RawChunk,
        terms: &Terms,
    ) -> Result<i32, Error> {
        let funcs = self.funcs;
        run_chunk(&mut self.store, &funcs, system, run, c, terms)
    }

    /// Runs a capability on fresh fuel.
    pub(crate) fn invoke(&mut self, capability: u32, run: u64, args: &[u8]) -> Result<i32, Error> {
        self.refuel();
        let f = self.funcs;
        let base = alloc(&mut self.store, &f, args.len())?;
        f.memory.write(&mut self.store, base, args)?;
        in_scope(&mut self.store, run, |cx| {
            f.invoke.call(
                cx,
                (
                    capability as i32,
                    run as i64,
                    base as i32,
                    args.len() as i32,
                ),
            )
        })
    }
}

impl Instance {
    /// Copies `input` into module memory, calls `luna_module_api_call` and copies the output
    /// back into `output`.
    pub(crate) fn api_call(
        &mut self,
        api: u32,
        entry: u32,
        run: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<i32, Error> {
        let f = self.funcs;
        let Some(call) = f.api_call else {
            return Ok(status::NOT_FOUND);
        };
        let base = alloc(&mut self.store, &f, input.len() + output.len())?;
        f.memory.write(&mut self.store, base, input)?;
        let out = base + input.len();
        let args = (
            api as i32,
            entry as i32,
            run as i64,
            base as i32,
            input.len() as i32,
            out as i32,
            output.len() as i32,
        );
        let s = in_scope(&mut self.store, run, |cx| call.call(cx, args))?;
        f.memory.read(&self.store, out, output)?;
        Ok(s)
    }
}

/// Runs `f` with `h` as the handle the module may use, then restores the previous one.
fn in_scope<C: AsContextMut<Data = State>, R>(
    cx: &mut C,
    h: u64,
    f: impl FnOnce(&mut C) -> R,
) -> R {
    let prev = std::mem::replace(&mut cx.as_context_mut().data_mut().scope, h);
    let r = f(cx);
    cx.as_context_mut().data_mut().scope = prev;
    r
}

/// A buffer of `size` bytes in module memory, valid until the next `alloc`.
fn alloc<C: AsContextMut<Data = State>>(
    cx: &mut C,
    f: &Funcs,
    size: usize,
) -> Result<usize, Error> {
    let size32 = i32::try_from(size).map_err(|_| Error::new("chunk too large for wasm memory"))?;
    let base = f.alloc.call(&mut *cx, (size32, 16))? as u32 as usize;
    if base == 0 || base + size > f.memory.data_size(cx.as_context()) {
        return Err(Error::new("luna_module_alloc returned an invalid buffer"));
    }
    Ok(base)
}

/// Copies the chunk into module memory as `[column pointers][entities][column 0][column 1]..`,
/// calls `run_chunk`, and copies written columns back.
fn run_chunk<C: AsContextMut<Data = State>>(
    cx: &mut C,
    f: &Funcs,
    system: u32,
    run: u64,
    c: &RawChunk,
    terms: &Terms,
) -> Result<i32, Error> {
    let n = c.len;
    let a16 = |x: usize| x.next_multiple_of(16);
    let ent = a16(4 * c.columns.len());
    let mut offs = Vec::with_capacity(c.columns.len());
    let mut end = a16(ent + 8 * n);
    for s in &terms.sizes {
        offs.push(end);
        end = a16(end + n * s);
    }
    let base = alloc(cx, f, end)?;
    let region = &mut f.memory.data_mut(cx.as_context_mut())[base..base + end];
    for (i, o) in offs.iter().enumerate() {
        region[4 * i..4 * i + 4].copy_from_slice(&((base + o) as u32).to_le_bytes());
    }
    // SAFETY: the chunk's entity list and columns hold `n` rows of the term sizes.
    unsafe {
        region[ent..ent + 8 * n].copy_from_slice(std::slice::from_raw_parts(
            c.entities.as_ptr() as *const u8,
            8 * n,
        ));
        for ((col, o), s) in c.columns.iter().zip(&offs).zip(&terms.sizes) {
            region[*o..o + n * s].copy_from_slice(std::slice::from_raw_parts(*col, n * s));
        }
    }
    let args = (
        system as i32,
        run as i64,
        n as i32,
        (base + ent) as i32,
        base as i32,
        c.columns.len() as i32,
    );
    let status = in_scope(cx, run, |cx| f.run_chunk.call(cx, args))?;
    let mem = f.memory.data(cx.as_context());
    for (i, s) in terms
        .sizes
        .iter()
        .enumerate()
        .filter(|(i, _)| terms.writes[*i])
    {
        let src = &mem[base + offs[i]..base + offs[i] + n * s];
        // SAFETY: write terms hand out their column for writing during the query run.
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), c.columns[i], n * s) };
    }
    Ok(status)
}

fn read(c: &Caller<State>, p: i32, len: i32) -> Option<Vec<u8>> {
    let mem = c.data().funcs?.memory.data(c.as_context());
    let (p, len) = (p as u32 as usize, len as u32 as usize);
    mem.get(p..p.checked_add(len)?).map(<[u8]>::to_vec)
}

fn write(c: &mut Caller<State>, p: i32, bytes: &[u8]) -> i32 {
    let Some(f) = c.data().funcs else {
        return status::FAILED;
    };
    match f.memory.write(c.as_context_mut(), p as u32 as usize, bytes) {
        Ok(()) => status::OK,
        Err(_) => status::INVALID,
    }
}

fn scope<'x>(c: &Caller<State>, h: i64) -> Option<&'x mut Scope<'x, 'x>> {
    if h as u64 != c.data().scope {
        return None;
    }
    // SAFETY: the handle is the one the host set for the call in progress.
    unsafe { resolve(h as u64) }
}

/// Reads `(p, len)` and resolves the handle, or returns the error status.
fn args<'x>(
    c: &Caller<State>,
    h: i64,
    p: i32,
    len: i32,
) -> Result<(&'x mut Scope<'x, 'x>, Vec<u8>), i32> {
    let bytes = read(c, p, len).ok_or(status::INVALID)?;
    Ok((scope(c, h).ok_or(status::WRONG_PHASE)?, bytes))
}

fn out_u32(c: &mut Caller<State>, r: Result<u32, i32>, out: i32) -> i32 {
    match r {
        Ok(v) => write(c, out, &v.to_le_bytes()),
        Err(s) => s,
    }
}

fn link(l: &mut Linker<State>) -> Result<(), wasmi::errors::LinkerError> {
    l.func_wrap(
        HOST,
        "log",
        |c: Caller<State>, level: i32, p: i32, len: i32| {
            if let Some(msg) = read(&c, p, len) {
                super::log(level as u32, &msg)
            }
        },
    )?;
    l.func_wrap(
        HOST,
        "register_component",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, out: i32| match args(&c, h, p, len) {
            Ok((s, json)) => out_u32(&mut c, s.register_component(&json), out),
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "register_system",
        |c: Caller<State>, h: i64, p: i32, len: i32, system: i32| {
            args(&c, h, p, len)
                .map_or_else(|e| e, |(s, json)| s.register_system(&json, system as u32))
        },
    )?;
    l.func_wrap(
        HOST,
        "register_capability",
        |c: Caller<State>, h: i64, p: i32, len: i32, cap: i32| {
            args(&c, h, p, len)
                .map_or_else(|e| e, |(s, json)| s.register_capability(&json, cap as u32))
        },
    )?;
    l.func_wrap(
        HOST,
        "spawn",
        |c: Caller<State>, h: i64, ids: i32, data: i32, count: i32| {
            let (s, ids) = match args(&c, h, ids, count.saturating_mul(4)) {
                Ok(a) => a,
                Err(e) => return e,
            };
            let ids: Vec<u32> = ids
                .as_chunks()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect();
            let mut total = 0usize;
            for &id in &ids {
                match s.component_size(id) {
                    Ok(n) => total += n,
                    Err(e) => return e,
                }
            }
            match read(&c, data, total as i32) {
                Some(data) => s.spawn(&ids, &data),
                None => status::INVALID,
            }
        },
    )?;
    l.func_wrap(HOST, "despawn", |c: Caller<State>, h: i64, entity: i64| {
        scope(&c, h).map_or(status::WRONG_PHASE, |s| s.despawn(entity as u64))
    })?;
    l.func_wrap(
        HOST,
        "attach",
        |c: Caller<State>, h: i64, child: i64, parent: i64, before: i64| {
            scope(&c, h).map_or(status::WRONG_PHASE, |s| {
                s.attach(child as u64, parent as u64, before as u64)
            })
        },
    )?;
    l.func_wrap(HOST, "detach", |c: Caller<State>, h: i64, entity: i64| {
        scope(&c, h).map_or(status::WRONG_PHASE, |s| s.detach(entity as u64))
    })?;
    l.func_wrap(
        HOST,
        "insert",
        |c: Caller<State>, h: i64, entity: i64, comp: i32, p: i32, len: i32| {
            args(&c, h, p, len)
                .map_or_else(|e| e, |(s, b)| s.insert(entity as u64, comp as u32, &b))
        },
    )?;
    l.func_wrap(
        HOST,
        "remove",
        |c: Caller<State>, h: i64, entity: i64, comp: i32| {
            scope(&c, h).map_or(status::WRONG_PHASE, |s| {
                s.remove(entity as u64, comp as u32)
            })
        },
    )?;
    l.func_wrap(
        HOST,
        "get",
        |mut c: Caller<State>, h: i64, entity: i64, comp: i32, dst: i32, len: i32| {
            let Some(s) = scope(&c, h) else {
                return status::WRONG_PHASE;
            };
            let r = s.get(entity as u64, comp as u32).map(<[u8]>::to_vec);
            write_exact(&mut c, r, dst, len)
        },
    )?;
    l.func_wrap(
        HOST,
        "read_component",
        |mut c: Caller<State>, h: i64, entity: i64, comp: i32, dst: i32, len: i32| {
            let Some(s) = scope(&c, h) else {
                return status::WRONG_PHASE;
            };
            let r = s
                .read_component(entity as u64, comp as u32)
                .map(<[u8]>::to_vec);
            write_exact(&mut c, r, dst, len)
        },
    )?;
    l.func_wrap(
        HOST,
        "component_id",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, out: i32| match args(&c, h, p, len) {
            Ok((s, name)) => out_u32(&mut c, s.component_id(&name), out),
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "set_result",
        |c: Caller<State>, h: i64, p: i32, len: i32| {
            args(&c, h, p, len).map_or_else(|e| e, |(s, json)| s.set_result(&json))
        },
    )?;
    l.func_wrap(
        HOST,
        "query",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, system: i32| -> Result<i32, Error> {
            let (s, json) = match args(&c, h, p, len) {
                Ok(a) => a,
                Err(e) => return Ok(e),
            };
            let funcs = c.data().funcs.expect("set at instantiation");
            s.query(&json, |run, chunk, terms| {
                run_chunk(&mut c, &funcs, system as u32, run, chunk, terms)
            })
        },
    )?;
    l.func_wrap(
        HOST,
        "register_channel",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, out: i32| match args(&c, h, p, len) {
            Ok((s, json)) => out_u32(&mut c, s.register_channel(&json), out),
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "channel_id",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, out: i32| match args(&c, h, p, len) {
            Ok((s, name)) => out_u32(&mut c, s.channel_id(&name), out),
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "events_send",
        |c: Caller<State>, h: i64, ch: i32, rp: i32, rlen: i32, pp: i32, plen: i32| {
            let (Some(record), Some(payload)) = (read(&c, rp, rlen), read(&c, pp, plen)) else {
                return status::INVALID;
            };
            scope(&c, h).map_or(status::WRONG_PHASE, |s| {
                s.events_send(ch as u32, &record, &payload)
            })
        },
    )?;
    l.func_wrap(
        HOST,
        "events_read",
        |mut c: Caller<State>, h: i64, ch: i32, since: i64, dst: i32, cap: i32, out: i32| {
            let Some(s) = scope(&c, h) else {
                return status::WRONG_PHASE;
            };
            let r = s.events_read(ch as u32, since as u64);
            events_out(&mut c, r, dst, cap, out)
        },
    )?;
    l.func_wrap(
        HOST,
        "read_events",
        |mut c: Caller<State>, h: i64, ch: i32, since: i64, dst: i32, cap: i32, out: i32| {
            let Some(s) = scope(&c, h) else {
                return status::WRONG_PHASE;
            };
            let r = s.read_events(ch as u32, since as u64);
            events_out(&mut c, r, dst, cap, out)
        },
    )?;
    l.func_wrap(
        HOST,
        "read_blob",
        |mut c: Caller<State>, h: i64, entity: i64, blob: i32, dst: i32, cap: i32| {
            let Some(s) = scope(&c, h) else {
                return status::WRONG_PHASE;
            };
            match s.read_blob(entity as u64, blob as u32).map(<[u8]>::to_vec) {
                Ok(b) => copy_out(&mut c, &b, dst, cap).unwrap_or_else(|e| e),
                Err(e) => e,
            }
        },
    )?;
    l.func_wrap(
        HOST,
        "find_singleton",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, out: i32| match args(&c, h, p, len) {
            Ok((s, name)) => match s.find_singleton(&name) {
                Ok(e) => write(&mut c, out, &e.to_le_bytes()),
                Err(e) => e,
            },
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "mark_changed",
        |c: Caller<State>, h: i64, row: i32| {
            scope(&c, h).map_or(status::WRONG_PHASE, |s| s.mark_changed(row as u32))
        },
    )?;
    l.func_wrap(
        HOST,
        "blob_id",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, out: i32| match args(&c, h, p, len) {
            Ok((s, name)) => out_u32(&mut c, s.blob_id(&name), out),
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "blob_get",
        |mut c: Caller<State>, h: i64, entity: i64, blob: i32, dst: i32, cap: i32| {
            let Some(s) = scope(&c, h) else {
                return status::WRONG_PHASE;
            };
            match s.blob_get(entity as u64, blob as u32).map(<[u8]>::to_vec) {
                Ok(b) => copy_out(&mut c, &b, dst, cap).unwrap_or_else(|e| e),
                Err(e) => e,
            }
        },
    )?;
    l.func_wrap(
        HOST,
        "singleton",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, out: i32| match args(&c, h, p, len) {
            Ok((s, name)) => match s.singleton(&name) {
                Ok(e) => write(&mut c, out, &e.to_le_bytes()),
                Err(e) => e,
            },
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "symbol_intern",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, out: i32| match args(&c, h, p, len) {
            Ok((s, name)) => out_u32(&mut c, s.symbol_intern(&name), out),
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "symbol_name",
        |mut c: Caller<State>, h: i64, id: i32, dst: i32, cap: i32| {
            let Some(s) = scope(&c, h) else {
                return status::WRONG_PHASE;
            };
            match s.symbol_name(id as u32).map(<[u8]>::to_vec) {
                Ok(b) => copy_out(&mut c, &b, dst, cap).unwrap_or_else(|e| e),
                Err(e) => e,
            }
        },
    )?;
    l.func_wrap(
        HOST,
        "blob_set",
        |c: Caller<State>, h: i64, entity: i64, blob: i32, p: i32, len: i32| {
            args(&c, h, p, len)
                .map_or_else(|e| e, |(s, b)| s.blob_set(entity as u64, blob as u32, &b))
        },
    )?;
    l.func_wrap(
        HOST,
        "provide_api",
        |c: Caller<State>, h: i64, p: i32, len: i32, api: i32| {
            args(&c, h, p, len).map_or_else(|e| e, |(s, json)| s.provide_api(&json, api as u32))
        },
    )?;
    l.func_wrap(
        HOST,
        "use_api",
        |mut c: Caller<State>, h: i64, p: i32, len: i32, minor: i32, out: i32| match args(
            &c, h, p, len,
        ) {
            Ok((s, name)) => out_u32(&mut c, s.use_api(&name, minor as u32), out),
            Err(e) => e,
        },
    )?;
    l.func_wrap(
        HOST,
        "api_call",
        |mut c: Caller<State>,
         h: i64,
         api: i32,
         entry: i32,
         ip: i32,
         ilen: i32,
         op: i32,
         ocap: i32| {
            let (s, input) = match args(&c, h, ip, ilen) {
                Ok(a) => a,
                Err(e) => return e,
            };
            let Some(mut output) = read(&c, op, ocap) else {
                return status::INVALID;
            };
            match s.api_call(api as u32, entry as u32, &input, &mut output) {
                st if st < 0 => st,
                st => match write(&mut c, op, &output) {
                    w if w < 0 => w,
                    _ => st,
                },
            }
        },
    )?;
    Ok(())
}

/// Copies a component's bytes to module memory at `dst`, which must hold exactly `len`.
fn write_exact(c: &mut Caller<State>, r: Result<Vec<u8>, i32>, dst: i32, len: i32) -> i32 {
    match r {
        Ok(b) if b.len() == len as u32 as usize => write(c, dst, &b),
        Ok(_) => status::INVALID,
        Err(e) => e,
    }
}

/// Copies packed events to `dst` and the next sequence number to `out` if they fit in `cap`;
/// returns their packed size either way.
fn events_out(
    c: &mut Caller<State>,
    r: Result<(Vec<u8>, u64), i32>,
    dst: i32,
    cap: i32,
    out: i32,
) -> i32 {
    let (packed, next) = match r {
        Ok(r) => r,
        Err(e) => return e,
    };
    let len = match copy_out(c, &packed, dst, cap) {
        Ok(len) => len,
        Err(e) => return e,
    };
    if packed.len() <= cap as u32 as usize {
        let s = write(c, out, &next.to_le_bytes());
        if s < 0 {
            return s;
        }
    }
    len
}

/// Copies `src` to module memory at `dst` if it fits in `cap`; returns its length either way.
fn copy_out(c: &mut Caller<State>, src: &[u8], dst: i32, cap: i32) -> Result<i32, i32> {
    let len = i32::try_from(src.len()).map_err(|_| status::LIMIT)?;
    if src.len() <= cap as u32 as usize {
        let s = write(c, dst, src);
        if s < 0 {
            return Err(s);
        }
    }
    Ok(len)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn leb(mut n: usize, out: &mut Vec<u8>) {
        loop {
            let byte = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(byte);
                return;
            }
            out.push(byte | 0x80);
        }
    }

    fn name(s: &str, out: &mut Vec<u8>) {
        leb(s.len(), out);
        out.extend_from_slice(s.as_bytes());
    }

    fn section(id: u8, body: Vec<u8>, out: &mut Vec<u8>) {
        out.push(id);
        leb(body.len(), out);
        out.extend(body);
    }

    /// The wasm value type of a C type in `abi.json`: 64-bit integers are i64, everything else
    /// (32-bit integers and pointers into module memory) is i32.
    fn val(c: &str) -> u8 {
        if c == "uint64_t" || c == "int64_t" {
            0x7e
        } else {
            0x7f
        }
    }

    /// A wasm module importing every host function of `abi.json` with its described signature.
    fn importer(abi: &Value) -> Vec<u8> {
        let host: Vec<&Value> = abi["functions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| {
                f["surfaces"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s == "host")
            })
            .collect();
        let (mut types, mut imports) = (Vec::new(), Vec::new());
        leb(host.len(), &mut types);
        leb(host.len(), &mut imports);
        for (i, f) in host.iter().enumerate() {
            let params = f["params"].as_array().unwrap();
            types.push(0x60);
            leb(params.len(), &mut types);
            types.extend(params.iter().map(|p| val(p["type"].as_str().unwrap())));
            match f["result"].as_str().unwrap() {
                "void" => types.push(0),
                r => types.extend([1, val(r)]),
            }
            name(HOST, &mut imports);
            name(f["name"].as_str().unwrap(), &mut imports);
            imports.push(0x00);
            leb(i, &mut imports);
        }
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        section(1, types, &mut wasm);
        section(2, imports, &mut wasm);
        wasm
    }

    #[test]
    fn the_linker_provides_every_host_function_of_the_abi_description_with_its_signature() {
        let abi: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../luna-abi/abi.json"
        )))
        .unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &importer(&abi)[..]).unwrap();
        let mut linker = Linker::new(&engine);
        link(&mut linker).unwrap();
        let state = State {
            scope: 0,
            funcs: None,
            limits: StoreLimits::default(),
        };
        let mut store = Store::new(&engine, state);
        linker.instantiate_and_start(&mut store, &module).unwrap();
    }
}
