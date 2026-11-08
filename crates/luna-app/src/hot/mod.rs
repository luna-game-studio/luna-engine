//! Hot modules: native libraries and wasm files that speak the `luna-abi` C ABI.
//!
//! Every host call carries a handle (`ctx` or `run`) that is the address of a [`Scope`]: what
//! the call may touch (the module context during load, a command buffer during `run_chunk`,
//! the World during `invoke`).

#[cfg(not(target_arch = "wasm32"))]
mod native;
mod wasm;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use luna_abi::status;
use luna_ecs::{
    Access, BlobId, ChannelId, ComponentFlags, ComponentId, EcsError, Entity, EventCursor,
    QueryDesc, QueryState, RawChunk, Stage, Symbol, SystemDesc, World,
};
use serde_json::Value;

use crate::module::Foreign;
use crate::{
    Api, ApiCall, ApiDesc, ApiWorld, App, CapError, CapabilityDesc, Module, ModuleContext,
    ModuleError, ModuleManifest,
};

pub(crate) enum Source {
    /// A native library, or a wasm file if the extension is `.wasm`.
    Path(PathBuf),
    Wasm(Vec<u8>),
}

/// A hot module as the App's module list sees it. `load` opens the code (a fresh shadow copy
/// for native libraries) and `unload` closes it.
pub(crate) struct HotModule {
    /// From the sidecar, with `build` set by the host.
    manifest: ModuleManifest,
    source: Source,
    code: Option<Arc<Code>>,
    /// Components this module's registration created; its systems may write them even when
    /// they are output components. Kept across reloads.
    owned: Vec<ComponentId>,
}

impl HotModule {
    pub(crate) fn new(manifest: ModuleManifest, source: Source) -> Self {
        HotModule {
            manifest,
            source,
            code: None,
            owned: Vec::new(),
        }
    }
}

impl Module for HotModule {
    fn manifest(&self) -> ModuleManifest {
        self.manifest.clone()
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let name = &self.manifest.name;
        let failed = |why: String| ModuleError::Failed(format!("hot module `{name}`: {why}"));
        let code = Arc::new(Code::open(&self.manifest, &self.source).map_err(failed)?);
        let mut scope = Scope::Load {
            ctx,
            code: code.clone(),
            owned: &mut self.owned,
            error: None,
            apis: Vec::new(),
        };
        let h = handle(&mut scope);
        let status = match &code.kind {
            #[cfg(not(target_arch = "wasm32"))]
            Kind::Native(lib) => Ok(lib.load(h)),
            Kind::Wasm(m) => lock(m).load(h).map_err(|e| e.to_string()),
        };
        let Scope::Load {
            ctx,
            error,
            apis,
            owned,
            ..
        } = scope
        else {
            unreachable!()
        };
        match status {
            Ok(s) if s >= 0 => {
                let loaded = Loaded {
                    apis,
                    owned: owned.clone(),
                    foreign: ctx.foreign.clone(),
                };
                let _ = code.loaded.set(loaded);
                self.code = Some(code);
                Ok(())
            }
            Ok(s) => {
                Err(failed(error.unwrap_or_else(|| {
                    format!("luna_module_load returned status {s}")
                })))
            }
            Err(trap) => Err(failed(format!("luna_module_load trapped: {trap}"))),
        }
    }

    fn unload(&mut self, _world: &mut World) {
        let Some(code) = self.code.take() else { return };
        if code.faulted() {
            return;
        }
        let status = match &code.kind {
            #[cfg(not(target_arch = "wasm32"))]
            Kind::Native(lib) => Ok(lib.unload()),
            Kind::Wasm(m) => lock(m).unload().map_err(|e| e.to_string()),
        };
        if !matches!(status, Ok(s) if s >= 0) {
            eprintln!(
                "hot module `{}`: luna_module_unload failed: {status:?}",
                self.manifest.name
            );
        }
    }

    fn faulted(&self) -> bool {
        self.code.as_ref().is_some_and(|c| c.faulted())
    }

    fn begin_frame(&mut self) {
        if let Some(Kind::Wasm(m)) = self.code.as_deref().map(|c| &c.kind) {
            lock(m).refuel();
        }
    }
}

/// What a successful load leaves for the module's calls.
struct Loaded {
    /// The API handles `use_api` gave out, by handle.
    apis: Vec<Api>,
    /// The components the module's registrations created.
    owned: Vec<ComponentId>,
    foreign: Foreign,
}

/// Why a module owning `owned` and kept from `foreign` may not write component `id`, as the
/// end of a sentence starting "writes".
fn write_denied(
    world: &World,
    id: ComponentId,
    owned: &[ComponentId],
    foreign: &Foreign,
) -> Option<String> {
    let d = world.component_desc(id)?;
    if d.flags.contains(ComponentFlags::MANAGED)
        || (d.flags.contains(ComponentFlags::OUTPUT) && !owned.contains(&id))
    {
        return Some(format!(
            "`{}`, which is written by its owner only (an output or managed component)",
            d.name
        ));
    }
    let (_, owner) = foreign.components.iter().find(|(c, _)| *c == id)?;
    Some(format!(
        "`{}` of module `{owner}`, which its manifest's grants.world_write does not list",
        d.name
    ))
}

/// Why a module kept from `foreign` may not send to `channel`, as the end of a sentence
/// starting "sends to".
fn send_denied(world: &World, channel: ChannelId, foreign: &Foreign) -> Option<String> {
    let (_, owner) = foreign.channels.iter().find(|(c, _)| *c == channel)?;
    let name = &world.channel_desc(channel)?.record.name;
    Some(format!(
        "`{name}` of module `{owner}`, which its manifest's grants.send does not list"
    ))
}

/// The loaded code of one hot module. Systems and capabilities hold it, so it stays open until
/// the last of them is removed.
pub(crate) struct Code {
    name: String,
    faulted: AtomicBool,
    kind: Kind,
    /// Set when `luna_module_load` succeeds, before any other call into the module.
    loaded: OnceLock<Loaded>,
}

// One per loaded module, behind an Arc, so the size difference costs nothing.
#[allow(clippy::large_enum_variant)]
enum Kind {
    #[cfg(not(target_arch = "wasm32"))]
    Native(native::Library),
    Wasm(Mutex<wasm::Instance>),
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Code {
    fn open(manifest: &ModuleManifest, source: &Source) -> Result<Code, String> {
        let wasm = |bytes: &[u8]| wasm::Instance::new(bytes, manifest).map(Mutex::new);
        let kind = match source {
            Source::Wasm(bytes) => Kind::Wasm(wasm(bytes)?),
            Source::Path(p) if p.extension().is_some_and(|e| e == "wasm") => {
                let bytes =
                    std::fs::read(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
                Kind::Wasm(wasm(&bytes)?)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Source::Path(p) => Kind::Native(native::Library::open(p)?),
            #[cfg(target_arch = "wasm32")]
            Source::Path(p) => {
                return Err(format!(
                    "{} is not a .wasm file; native hot modules cannot load on wasm32",
                    p.display()
                ));
            }
        };
        Ok(Code {
            name: manifest.name.clone(),
            faulted: AtomicBool::new(false),
            kind,
            loaded: OnceLock::new(),
        })
    }

    fn faulted(&self) -> bool {
        self.faulted.load(Ordering::Acquire)
    }

    fn loaded(&self) -> &Loaded {
        self.loaded
            .get()
            .expect("systems, capabilities and APIs run after load")
    }

    fn apis(&self) -> &[Api] {
        &self.loaded().apis
    }

    fn write_denied(&self, world: &World, id: ComponentId) -> Option<String> {
        let l = self.loaded();
        write_denied(world, id, &l.owned, &l.foreign)
    }

    /// Stops all calls into the module; the App unloads it after the current update or invoke.
    fn fault(&self, why: &str) {
        if !self.faulted.swap(true, Ordering::AcqRel) {
            eprintln!(
                "hot module `{}` faulted and will be unloaded: {why}",
                self.name
            );
        }
    }
}

/// A deferred structural change recorded during `run_chunk` or `invoke`.
pub(crate) enum Op {
    Spawn(Vec<(ComponentId, Vec<u8>)>),
    Despawn(Entity),
    Insert(Entity, ComponentId, Vec<u8>),
    Remove(Entity, ComponentId),
    SetBlob(Entity, BlobId, Vec<u8>),
    Send(ChannelId, Vec<u8>, Vec<u8>),
    Attach(Entity, Entity, Option<Entity>),
    Detach(Entity),
}

fn apply(world: &mut World, ops: Vec<Op>) -> Result<(), String> {
    for op in ops {
        match op {
            Op::Spawn(parts) => {
                let parts: Vec<_> = parts.iter().map(|(id, b)| (*id, b.as_slice())).collect();
                world.spawn_raw(&parts).map_err(|e| e.to_string())?;
            }
            Op::Despawn(e) => {
                world.despawn(e);
            }
            Op::Insert(e, id, bytes) => {
                world
                    .insert_raw(e, &[(id, &bytes)])
                    .map_err(|e| e.to_string())?;
            }
            Op::Remove(e, id) => {
                world.remove_raw(e, id);
            }
            Op::SetBlob(e, id, bytes) => {
                world.set_blob(e, id, bytes);
            }
            Op::Send(ch, record, payload) => {
                world
                    .send_event(ch, &record, &payload)
                    .map_err(|e| e.to_string())?;
            }
            // Like the other deferred edits, an entity despawned by now is skipped.
            Op::Attach(child, parent, before) => match world.attach(child, parent, before) {
                Ok(()) | Err(EcsError::DeadEntity(_)) => {}
                Err(e) => return Err(e.to_string()),
            },
            Op::Detach(e) => {
                let _ = world.detach(e);
            }
        }
    }
    Ok(())
}

/// What one host call may touch; its address is the call's `ctx`/`run` handle.
pub(crate) enum Scope<'a, 'c> {
    Load {
        ctx: &'a mut ModuleContext<'c>,
        code: Arc<Code>,
        owned: &'a mut Vec<ComponentId>,
        /// Why the last failing host call failed, reported if load fails.
        error: Option<String>,
        /// Handles from `use_api`, by handle.
        apis: Vec<Api>,
    },
    Chunk {
        layouts: &'a Layouts,
        /// Read-only while the query that hands out the chunk runs: no structural change
        /// happens, and chunk reads never touch a component the query writes.
        world: *const World,
        /// One byte per row for the query's `write_marked` terms; null without such terms.
        marks: *mut u8,
        rows: usize,
        ops: Vec<Op>,
        /// The module's API handles.
        apis: &'a [Api],
    },
    /// A `chunk` API entry served by a hot module: reads only, and of components only those
    /// its module created, since the caller's chunks may be writing any other column.
    Read {
        world: *const World,
        apis: &'a [Api],
        owned: &'a [ComponentId],
    },
    Invoke {
        world: *mut World,
        /// For native `query`, which calls back into the library, the module's API handles and
        /// what it may write.
        code: Arc<Code>,
        ops: Vec<Op>,
        result: Option<String>,
        /// Why the last refused host call was refused, the message if the call fails without a
        /// result.
        error: Option<String>,
        /// A `query` is running; the World is borrowed by it.
        busy: bool,
    },
}

fn handle(scope: &mut Scope) -> u64 {
    scope as *mut Scope as u64
}

/// # Safety
/// `h` must be 0 or the handle of a scope that is alive and not otherwise borrowed.
unsafe fn resolve<'x>(h: u64) -> Option<&'x mut Scope<'x, 'x>> {
    unsafe { (h as *mut Scope<'x, 'x>).as_mut() }
}

fn wrong_abi(abi: u32) -> String {
    format!(
        "built for hot module ABI {abi}, the engine speaks {}",
        luna_abi::ABI_VERSION
    )
}

/// A failing host call: its status and, during load, the reason reported if load fails.
type Failure = (i32, String);

fn invalid(why: impl Into<String>) -> Failure {
    (status::INVALID, why.into())
}

fn ecs(e: EcsError) -> Failure {
    let e = CapError::from(e);
    (e.status(), e.message())
}

fn module(e: ModuleError) -> Failure {
    let e = CapError::from(e);
    (e.status(), e.message())
}

fn parse(json: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(json).map_err(|e| format!("invalid JSON: {e}"))
}

fn component_by_name(world: &World, name: &str) -> Result<ComponentId, String> {
    world
        .component_id_by_name(name)
        .ok_or_else(|| format!("no component named `{name}`"))
}

/// The strings of list `key` of `v` (missing is empty).
fn strings<'v>(v: &'v Value, key: &str) -> impl Iterator<Item = &'v str> {
    let items = v.get(key).and_then(Value::as_array).into_iter().flatten();
    items.map(|n| n.as_str().unwrap_or(""))
}

/// The components named in list `key` of `v`.
fn components(world: &World, v: &Value, key: &str) -> Result<Vec<ComponentId>, String> {
    strings(v, key)
        .map(|n| component_by_name(world, n))
        .collect()
}

/// `{terms: [{access, component}], with, without, changed}` with components by name.
fn parse_query(world: &World, v: &Value) -> Result<QueryDesc, String> {
    let names = |key: &str| components(world, v, key);
    let mut terms = Vec::new();
    for t in v
        .get("terms")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let component = || {
            component_by_name(
                world,
                t.get("component").and_then(Value::as_str).unwrap_or(""),
            )
        };
        terms.push(match t.get("access").and_then(Value::as_str) {
            Some("entity") => Access::Entity,
            Some("read") => Access::Read(component()?),
            Some("write") => Access::Write(component()?),
            Some("write_marked") => Access::WriteMarked(component()?),
            other => {
                return Err(format!(
                    "unknown term access {other:?}; use entity, read, write or write_marked"
                ));
            }
        });
    }
    Ok(QueryDesc {
        terms,
        with: names("with")?,
        without: names("without")?,
        changed: names("changed")?,
    })
}

/// The `SystemDesc` of a system declared as JSON (a hot module's `register_system`, C's
/// `luna_system_register`): `{name, stage, labels, before, after, terms,
/// with, without, changed, reads, writes, blob_reads, blob_writes, sends, reads_events,
/// parallel}`, with components, blobs and channels (by record name) named. Blob names are
/// registered if new.
pub fn parse_system(world: &mut World, v: &Value) -> Result<SystemDesc, String> {
    let name = v
        .get("name")
        .and_then(Value::as_str)
        .ok_or("system needs a string `name`")?;
    let r = (|| {
        let stage = v.get("stage").and_then(Value::as_str).unwrap_or("update");
        let stage = parse_stage(stage).ok_or_else(|| format!("unknown stage `{stage}`"))?;
        let texts = |key| strings(v, key).map(String::from).collect();
        let channels = |key| {
            strings(v, key)
                .map(|n| {
                    world
                        .channel_id(n)
                        .ok_or_else(|| format!("no channel named `{n}`"))
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let (sends, reads_events) = (channels("sends")?, channels("reads_events")?);
        let desc = SystemDesc {
            labels: texts("labels"),
            before: texts("before"),
            after: texts("after"),
            query: parse_query(world, v)?,
            reads: components(world, v, "reads")?,
            writes: components(world, v, "writes")?,
            sends,
            reads_events,
            parallel: v.get("parallel").and_then(Value::as_bool).unwrap_or(false),
            ..SystemDesc::new(name, stage)
        };
        let mut blobs = |key| strings(v, key).map(|n| world.register_blob(n)).collect();
        Ok(SystemDesc {
            blob_reads: blobs("blob_reads"),
            blob_writes: blobs("blob_writes"),
            ..desc
        })
    })();
    r.map_err(|e: String| format!("system `{name}`: {e}"))
}

/// Why the module loading in `ctx`, having created `owned`, may not register `desc`: the first
/// write or send its grants do not allow, as the end of a sentence starting with the system.
fn denied(ctx: &ModuleContext, desc: &SystemDesc, owned: &[ComponentId]) -> Option<String> {
    let query_writes = desc.query.terms.iter().filter_map(|t| match *t {
        Access::Write(id) | Access::WriteMarked(id) => Some(id),
        _ => None,
    });
    let (world, foreign) = (&*ctx.world, &ctx.foreign);
    let mut writes = query_writes.chain(desc.writes.iter().copied());
    let write = writes.find_map(|id| write_denied(world, id, owned, foreign));
    let send = || {
        desc.sends
            .iter()
            .find_map(|&ch| send_denied(world, ch, foreign))
    };
    write
        .map(|why| format!("writes {why}"))
        .or_else(|| send().map(|why| format!("sends to {why}")))
}

fn parse_stage(s: &str) -> Option<Stage> {
    Stage::ALL.into_iter().find(|stage| stage.name() == s)
}

/// Per query term: bytes per row and whether the term is written; the `write_marked` terms'
/// components.
pub(crate) struct Terms {
    sizes: Vec<usize>,
    writes: Vec<bool>,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    marked: Vec<ComponentId>,
}

impl Terms {
    fn new(world: &World, desc: &QueryDesc) -> Terms {
        let size = |id: ComponentId| world.component_desc(id).map_or(0, |d| d.size as usize);
        Terms {
            sizes: desc
                .terms
                .iter()
                .map(|t| match *t {
                    Access::Entity => size_of::<Entity>(),
                    Access::Read(id) | Access::Write(id) | Access::WriteMarked(id) => size(id),
                })
                .collect(),
            writes: desc
                .terms
                .iter()
                .map(|t| matches!(t, Access::Write(_) | Access::WriteMarked(_)))
                .collect(),
            marked: desc
                .terms
                .iter()
                .filter_map(|t| match *t {
                    Access::WriteMarked(id) => Some(id),
                    _ => None,
                })
                .collect(),
        }
    }
}

const READ: u8 = 1;
const WRITE: u8 = 2;

/// Applies `f` to the entries of `table` at `ids` (ids beyond it are not registered).
fn grant<T>(table: &mut [T], ids: impl IntoIterator<Item = u32>, f: impl Fn(&mut T)) {
    for i in ids {
        if let Some(e) = table.get_mut(i as usize) {
            f(e);
        }
    }
}

/// What `run_chunk` host calls check their arguments and access against, built once per
/// system from the World's registrations and the system's declaration.
pub(crate) struct Layouts {
    /// Size and access bits of every registered component, by id.
    components: Vec<(u32, u8)>,
    /// Record size, payload bound and access bits (`WRITE` is sending) of every channel, by id.
    channels: Vec<(u32, u32, u8)>,
    /// Access bits of every blob name, by id.
    blobs: Vec<u8>,
}

impl Layouts {
    /// Grants what `desc` declares, or everything if `all`. A component the query writes is
    /// never readable from a chunk: other rows of it may be written meanwhile.
    pub(crate) fn new(world: &World, desc: &SystemDesc, all: bool) -> Layouts {
        let base = if all { READ | WRITE } else { 0 };
        let mut l = Layouts {
            components: world.components().map(|(_, d)| (d.size, base)).collect(),
            channels: (0..)
                .map_while(|i| world.channel_desc(ChannelId(i)))
                .map(|d| (d.record.size, d.payload_bytes, base))
                .collect(),
            blobs: vec![base; world.blob_names().count()],
        };
        let terms = &desc.query.terms;
        let query_reads = terms.iter().filter_map(|t| match *t {
            Access::Read(id) => Some(id.0),
            _ => None,
        });
        let query_writes = terms.iter().filter_map(|t| match *t {
            Access::Write(id) | Access::WriteMarked(id) => Some(id.0),
            _ => None,
        });
        let c = &mut l.components;
        let reads = desc.reads.iter().map(|id| id.0);
        grant(c, query_reads.chain(reads), |c| c.1 |= READ);
        grant(c, desc.writes.iter().map(|id| id.0), |c| {
            c.1 |= READ | WRITE
        });
        grant(c, query_writes, |c| c.1 = (c.1 & !READ) | WRITE);
        let b = &mut l.blobs;
        grant(b, desc.blob_reads.iter().map(|id| id.0), |b| *b |= READ);
        grant(b, desc.blob_writes.iter().map(|id| id.0), |b| {
            *b |= READ | WRITE
        });
        let ch = &mut l.channels;
        grant(ch, desc.reads_events.iter().map(|id| id.0), |c| c.2 |= READ);
        grant(ch, desc.sends.iter().map(|id| id.0), |c| c.2 |= WRITE);
        l
    }

    /// `NOT_FOUND` for an unregistered id, `DENIED` without the access `need`.
    fn allow<T: Copy>(entry: Option<T>, bits: impl Fn(T) -> u8, need: u8) -> Result<T, i32> {
        let e = entry.ok_or(status::NOT_FOUND)?;
        if bits(e) & need == need {
            Ok(e)
        } else {
            Err(status::DENIED)
        }
    }

    fn component(&self, id: u32, need: u8) -> Result<usize, i32> {
        Self::allow(self.components.get(id as usize).copied(), |c| c.1, need).map(|c| c.0 as usize)
    }

    fn channel(&self, id: u32, need: u8) -> Result<(u32, u32), i32> {
        Self::allow(self.channels.get(id as usize).copied(), |c| c.2, need).map(|c| (c.0, c.1))
    }

    fn blob(&self, id: u32, need: u8) -> Result<(), i32> {
        Self::allow(self.blobs.get(id as usize).copied(), |b| b, need).map(|_| ())
    }
}

/// Calls `call(handle, chunk)` for each chunk with a fresh chunk scope, one after another, and
/// returns the chunks' commands in chunk order plus the first negative status (which stops it).
fn serial_chunks<E>(
    query: &mut QueryState,
    world: &mut World,
    layouts: &Layouts,
    apis: &[Api],
    mut call: impl FnMut(u64, &RawChunk) -> Result<i32, E>,
) -> Result<(Vec<Op>, i32), E> {
    let reader: *const World = world;
    let (mut ops, mut status, mut err) = (Vec::new(), status::OK, None);
    query.for_each_chunk_raw(world, |chunk| {
        if status < 0 || err.is_some() {
            return;
        }
        let mut scope = Scope::Chunk {
            layouts,
            world: reader,
            marks: chunk.marks,
            rows: chunk.len,
            ops: Vec::new(),
            apis,
        };
        match call(handle(&mut scope), &chunk) {
            Ok(s) if s < 0 => status = s,
            Ok(_) => {}
            Err(e) => err = Some(e),
        }
        if let Scope::Chunk { ops: o, .. } = scope {
            ops.extend(o);
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok((ops, status)),
    }
}

/// The host functions, shared by the native table and the wasm imports. Errors are statuses.
impl Scope<'_, '_> {
    fn fail(&mut self, (status, why): Failure) -> i32 {
        if let Scope::Load { error, .. } | Scope::Invoke { error, .. } = self {
            *error = Some(why);
        }
        status
    }

    pub(crate) fn register_component(&mut self, json: &[u8]) -> Result<u32, i32> {
        let Scope::Load { ctx, owned, .. } = self else {
            return Err(status::WRONG_PHASE);
        };
        // shortcut: a module owns the components named `<module>::*`; use the registry of
        // first registrations once modules record what they own.
        let owner = format!("{}::", ctx.module_name());
        let r = parse(json)
            .and_then(|v| crate::reflect::parse_descriptor(&v).map_err(|e| e.0))
            .map_err(invalid)
            .and_then(|d| {
                let world = ctx.world();
                let new = world.component_id_by_name(&d.name).is_none();
                // The owner may change a layout; its rows migrate by field name.
                let id = if d.name.starts_with(&owner) {
                    world.migrate_component(d)
                } else {
                    world.register_dynamic(d)
                }
                .map_err(ecs)?;
                if new {
                    owned.push(id);
                }
                Ok(id)
            });
        r.map(|id| id.0).map_err(|e| self.fail(e))
    }

    pub(crate) fn register_system(&mut self, json: &[u8], system: u32) -> i32 {
        let Scope::Load {
            ctx, code, owned, ..
        } = self
        else {
            return status::WRONG_PHASE;
        };
        let code = code.clone();
        let r = (|| {
            let v = parse(json).map_err(invalid)?;
            let desc = parse_system(ctx.world(), &v).map_err(invalid)?;
            if let Some(why) = denied(ctx, &desc, owned) {
                return Err((status::DENIED, format!("system `{}` {why}", desc.name)));
            }
            let world = ctx.world();
            let mut sys = HotSystem {
                terms: Terms::new(world, &desc.query),
                layouts: Layouts::new(world, &desc, false),
                code,
                system,
                parallel: desc.parallel,
            };
            ctx.system(desc, move |w, q: &mut QueryState| sys.run(w, q))
                .map_err(module)?;
            Ok::<_, Failure>(())
        })();
        r.map_or_else(|e| self.fail(e), |()| status::OK)
    }

    pub(crate) fn register_capability(&mut self, json: &[u8], capability: u32) -> i32 {
        let Scope::Load { ctx, code, .. } = self else {
            return status::WRONG_PHASE;
        };
        let code = code.clone();
        let r = parse(json)
            .and_then(|v| CapabilityDesc::from_json(&v))
            .map_err(invalid)
            .and_then(|desc| {
                ctx.capability(desc, move |app, args| invoke(&code, capability, app, args))
                    .map_err(module)
            });
        r.map_or_else(|e| self.fail(e), |()| status::OK)
    }

    pub(crate) fn provide_api(&mut self, json: &[u8], api: u32) -> i32 {
        let Scope::Load { ctx, code, .. } = self else {
            return status::WRONG_PHASE;
        };
        let code = code.clone();
        let r = std::str::from_utf8(json)
            .map_err(|_| "the API description is not UTF-8".to_string())
            .and_then(ApiDesc::parse)
            .map_err(invalid)
            .and_then(|desc| {
                let serve = move |call: &mut ApiCall| serve(&code, api, call);
                ctx.provide(desc, Box::new(serve)).map_err(module)
            });
        r.map_or_else(|e| self.fail(e), |()| status::OK)
    }

    /// A handle to an API the manifest's `uses` lists (`DENIED` otherwise).
    pub(crate) fn use_api(&mut self, name: &[u8], minor: u32) -> Result<u32, i32> {
        let Scope::Load { ctx, apis, .. } = self else {
            return Err(status::WRONG_PHASE);
        };
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        match ctx.use_api(name, minor) {
            Ok(api) => {
                apis.push(api);
                Ok(apis.len() as u32 - 1)
            }
            Err(e @ ModuleError::MissingApi { .. }) => {
                Err(self.fail((status::NOT_FOUND, e.to_string())))
            }
            Err(e) => Err(self.fail(module(e))),
        }
    }

    /// Calls an API entry with the World of a chunk (shared) or an invoke (exclusive).
    pub(crate) fn api_call(
        &mut self,
        api: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
    ) -> i32 {
        let (apis, world) = match self {
            // SAFETY: see `Scope::Chunk::world`; a read scope's World is shared the same way.
            Scope::Chunk { apis, world, .. } | Scope::Read { apis, world, .. } => {
                (*apis, ApiWorld::Chunk(unsafe { &**world }))
            }
            // SAFETY: the invoke owns the World exclusively while no query runs.
            Scope::Invoke {
                code,
                world,
                busy: false,
                ..
            } => (code.apis(), ApiWorld::Exclusive(unsafe { &mut **world })),
            _ => return status::WRONG_PHASE,
        };
        match apis.get(api as usize) {
            Some(a) => a.call_raw(entry, world, input, output),
            None => status::NOT_FOUND,
        }
    }

    /// Checks `need` in the chunk's layouts, or the invoke's World and module with `in_world`,
    /// which says why it refuses.
    fn lookup<T>(
        &mut self,
        in_chunk: impl FnOnce(&Layouts) -> Result<T, i32>,
        in_world: impl FnOnce(&World, &Code) -> Result<T, Failure>,
    ) -> Result<T, i32> {
        let r = match self {
            Scope::Chunk { layouts, .. } => return in_chunk(layouts),
            // SAFETY: the invoke owns the World exclusively while no query runs.
            Scope::Invoke {
                world,
                code,
                busy: false,
                ..
            } => in_world(unsafe { &**world }, code),
            _ => return Err(status::WRONG_PHASE),
        };
        r.map_err(|e| self.fail(e))
    }

    /// Size of component `id`, for checking the data of a write the module may make.
    pub(crate) fn component_size(&mut self, id: u32) -> Result<usize, i32> {
        self.lookup(
            |l| l.component(id, WRITE),
            |w, code| {
                let id = ComponentId(id);
                let d = w
                    .component_desc(id)
                    .ok_or((status::NOT_FOUND, String::new()))?;
                match code.write_denied(w, id) {
                    Some(why) => Err((status::DENIED, format!("writes {why}"))),
                    None => Ok(d.size as usize),
                }
            },
        )
    }

    /// The World a chunk or an invoke outside a query may read.
    fn reader(&self) -> Result<&World, i32> {
        match self {
            // SAFETY: see `Scope::Chunk::world`.
            Scope::Chunk { world, .. } | Scope::Read { world, .. } => Ok(unsafe { &**world }),
            // SAFETY: the invoke owns the World exclusively while no query runs.
            Scope::Invoke {
                world, busy: false, ..
            } => Ok(unsafe { &**world }),
            _ => Err(status::WRONG_PHASE),
        }
    }

    fn ops(&mut self) -> Result<&mut Vec<Op>, i32> {
        match self {
            Scope::Chunk { ops, .. }
            | Scope::Invoke {
                ops, busy: false, ..
            } => Ok(ops),
            _ => Err(status::WRONG_PHASE),
        }
    }

    /// `data` holds the components' bytes back to back in `ids` order.
    pub(crate) fn spawn(&mut self, ids: &[u32], data: &[u8]) -> i32 {
        let mut parts = Vec::with_capacity(ids.len());
        let mut at = 0;
        for &id in ids {
            let size = match self.component_size(id) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let Some(bytes) = data.get(at..at + size) else {
                return status::INVALID;
            };
            parts.push((ComponentId(id), bytes.to_vec()));
            at += size;
        }
        self.push(Op::Spawn(parts))
    }

    fn push(&mut self, op: Op) -> i32 {
        match self.ops() {
            Ok(ops) => {
                ops.push(op);
                status::OK
            }
            Err(s) => s,
        }
    }

    pub(crate) fn despawn(&mut self, entity: u64) -> i32 {
        match Entity::from_bits(entity) {
            Some(e) => self.push(Op::Despawn(e)),
            None => status::INVALID,
        }
    }

    pub(crate) fn attach(&mut self, child: u64, parent: u64, before: u64) -> i32 {
        let before = match before {
            0 => None,
            b => match Entity::from_bits(b) {
                Some(b) => Some(b),
                None => return status::INVALID,
            },
        };
        match (Entity::from_bits(child), Entity::from_bits(parent)) {
            (Some(c), Some(p)) => self.push(Op::Attach(c, p, before)),
            _ => status::INVALID,
        }
    }

    pub(crate) fn detach(&mut self, entity: u64) -> i32 {
        match Entity::from_bits(entity) {
            Some(e) => self.push(Op::Detach(e)),
            None => status::INVALID,
        }
    }

    pub(crate) fn insert(&mut self, entity: u64, component: u32, bytes: &[u8]) -> i32 {
        let Some(e) = Entity::from_bits(entity) else {
            return status::INVALID;
        };
        match self.component_size(component) {
            Ok(size) if size == bytes.len() => {
                self.push(Op::Insert(e, ComponentId(component), bytes.to_vec()))
            }
            Ok(_) => status::INVALID,
            Err(s) => s,
        }
    }

    pub(crate) fn remove(&mut self, entity: u64, component: u32) -> i32 {
        let Some(e) = Entity::from_bits(entity) else {
            return status::INVALID;
        };
        match self.component_size(component) {
            Ok(_) => self.push(Op::Remove(e, ComponentId(component))),
            Err(s) => s,
        }
    }

    /// The component's bytes, in an invoke only; the caller copies them out right away.
    pub(crate) fn get(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        if !matches!(self, Scope::Invoke { .. }) {
            return Err(status::WRONG_PHASE);
        }
        self.read_component(entity, component)
    }

    /// The component's bytes, in a chunk if the system may read it; the caller copies them
    /// out right away.
    pub(crate) fn read_component(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        match self {
            Scope::Chunk { layouts, .. } => {
                layouts.component(component, READ)?;
            }
            Scope::Read { owned, .. } if !owned.contains(&ComponentId(component)) => {
                return Err(status::DENIED);
            }
            _ => {}
        }
        let world = self.reader()?;
        let e = Entity::from_bits(entity).ok_or(status::INVALID)?;
        let id = ComponentId(component);
        let size = world.component_desc(id).ok_or(status::NOT_FOUND)?.size as usize;
        let p = world.get_raw(e, id).ok_or(status::NOT_FOUND)?;
        // SAFETY: the entity has the component, whose column row holds `size` bytes.
        Ok(unsafe { std::slice::from_raw_parts(p, size) })
    }

    pub(crate) fn component_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        let world: &World = match self {
            Scope::Load { ctx, .. } => ctx.world(),
            // SAFETY: as in `get`.
            Scope::Invoke {
                world, busy: false, ..
            } => unsafe { &**world },
            _ => return Err(status::WRONG_PHASE),
        };
        world
            .component_id_by_name(name)
            .map(|id| id.0)
            .ok_or(status::NOT_FOUND)
    }

    /// The World of a load or of an invoke outside a query.
    fn world(&mut self) -> Result<&mut World, i32> {
        match self {
            Scope::Load { ctx, .. } => Ok(ctx.world()),
            // SAFETY: the invoke owns the World exclusively while no query runs.
            Scope::Invoke {
                world, busy: false, ..
            } => Ok(unsafe { &mut **world }),
            _ => Err(status::WRONG_PHASE),
        }
    }

    pub(crate) fn register_channel(&mut self, json: &[u8]) -> Result<u32, i32> {
        let Scope::Load { ctx, .. } = self else {
            return Err(status::WRONG_PHASE);
        };
        let r = parse(json)
            .and_then(|v| crate::reflect::parse_channel(&v).map_err(|e| e.0))
            .map_err(invalid)
            .and_then(|d| ctx.world().register_channel(d).map_err(ecs));
        r.map(|id| id.0).map_err(|e| self.fail(e))
    }

    pub(crate) fn channel_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        let id = self.world()?.channel_id(name).ok_or(status::NOT_FOUND)?;
        Ok(id.0)
    }

    pub(crate) fn events_send(&mut self, channel: u32, record: &[u8], payload: &[u8]) -> i32 {
        let bounds = self.lookup(
            |l| l.channel(channel, WRITE),
            |w, code| {
                let ch = ChannelId(channel);
                let d = w
                    .channel_desc(ch)
                    .ok_or((status::NOT_FOUND, String::new()))?;
                match send_denied(w, ch, &code.loaded().foreign) {
                    Some(why) => Err((status::DENIED, format!("sends to {why}"))),
                    None => Ok((d.record.size, d.payload_bytes)),
                }
            },
        );
        match bounds {
            Ok((size, max)) if size as usize == record.len() && payload.len() <= max as usize => {
                self.push(Op::Send(
                    ChannelId(channel),
                    record.to_vec(),
                    payload.to_vec(),
                ))
            }
            Ok(_) => status::INVALID,
            Err(s) => s,
        }
    }

    /// The events from `since` on, packed with the 16-byte header, in an invoke only, and the
    /// next unread sequence number.
    pub(crate) fn events_read(&mut self, channel: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        if !matches!(self, Scope::Invoke { .. }) {
            return Err(status::WRONG_PHASE);
        }
        self.events(channel, since, |events| {
            luna_abi::pack_events(events.map(|e| (e.seq, e.record, e.payload)))
        })
    }

    /// The events from `since` on, packed with the step header, in a chunk if the system reads
    /// the channel, and the next unread sequence number.
    pub(crate) fn read_events(&mut self, channel: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        if let Scope::Chunk { layouts, .. } = self {
            layouts.channel(channel, READ)?;
        }
        self.events(channel, since, |events| {
            luna_abi::pack_read_events(
                events.map(|e| (e.seq, e.step, e.resimulating, e.record, e.payload)),
            )
        })
    }

    fn events(
        &self,
        channel: u32,
        since: u64,
        pack: impl FnOnce(&mut dyn Iterator<Item = luna_ecs::Event<'_>>) -> Vec<u8>,
    ) -> Result<(Vec<u8>, u64), i32> {
        let world = self.reader()?;
        let channel = ChannelId(channel);
        world.channel_desc(channel).ok_or(status::NOT_FOUND)?;
        let mut cursor = EventCursor {
            channel,
            next: since,
        };
        let mut events = match world.read_events(&mut cursor) {
            Ok(events) => events,
            // The cursor moved to the oldest event kept; the module sees the gap in `seq`.
            Err(_) => world
                .read_events(&mut cursor)
                .expect("cursor is at the oldest event"),
        };
        Ok((pack(&mut events), cursor.next))
    }

    pub(crate) fn blob_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        Ok(self.world()?.register_blob(name).0)
    }

    /// The entity's blob, in an invoke only; the caller copies it out right away.
    pub(crate) fn blob_get(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        if !matches!(self, Scope::Invoke { .. }) {
            return Err(status::WRONG_PHASE);
        }
        self.read_blob(entity, blob)
    }

    /// The entity's blob, in a chunk if the system declares it; the caller copies it out right
    /// away.
    pub(crate) fn read_blob(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        if let Scope::Chunk { layouts, .. } = self {
            layouts.blob(blob, READ)?;
        }
        let e = Entity::from_bits(entity).ok_or(status::INVALID)?;
        let world = self.reader()?;
        world.blob(e, BlobId(blob)).ok_or(status::NOT_FOUND)
    }

    pub(crate) fn find_singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        let world: &World = match self {
            Scope::Load { ctx, .. } => ctx.world(),
            s => s.reader()?,
        };
        let e = world.find_singleton(name).ok_or(status::NOT_FOUND)?;
        Ok(e.to_bits())
    }

    pub(crate) fn mark_changed(&mut self, row: u32) -> i32 {
        let Scope::Chunk { marks, rows, .. } = self else {
            return status::WRONG_PHASE;
        };
        let row = row as usize;
        if row >= *rows {
            return status::INVALID;
        }
        if !marks.is_null() {
            // SAFETY: `marks` holds one byte per row of the chunk.
            unsafe { *marks.add(row) = 1 };
        }
        status::OK
    }

    pub(crate) fn blob_set(&mut self, entity: u64, blob: u32, bytes: &[u8]) -> i32 {
        let Some(e) = Entity::from_bits(entity) else {
            return status::INVALID;
        };
        let known = self.lookup(
            |l| l.blob(blob, WRITE),
            |w, _| {
                let name = w.blob_name(BlobId(blob));
                name.map(|_| ()).ok_or((status::NOT_FOUND, String::new()))
            },
        );
        match known {
            Ok(()) => self.push(Op::SetBlob(e, BlobId(blob), bytes.to_vec())),
            Err(s) => s,
        }
    }

    pub(crate) fn singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        Ok(self.world()?.singleton(name).to_bits())
    }

    pub(crate) fn symbol_intern(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        Ok(self.world()?.intern(name).0)
    }

    /// The symbol's name; the caller copies it out right away.
    pub(crate) fn symbol_name(&mut self, id: u32) -> Result<&[u8], i32> {
        let world: &World = self.world()?;
        let name = world.symbol_name(Symbol(id)).ok_or(status::NOT_FOUND)?;
        Ok(name.as_bytes())
    }

    pub(crate) fn set_result(&mut self, json: &[u8]) -> i32 {
        let Scope::Invoke {
            result,
            busy: false,
            ..
        } = self
        else {
            return status::WRONG_PHASE;
        };
        match std::str::from_utf8(json) {
            Ok(s) => {
                *result = Some(s.to_string());
                status::OK
            }
            Err(_) => status::INVALID,
        }
    }

    /// Runs the query in `json` and calls `call(handle, chunk, terms)` per chunk. Returns the
    /// status for the module; `E` is a wasm trap to pass through.
    pub(crate) fn query<E>(
        &mut self,
        json: &[u8],
        mut call: impl FnMut(u64, &RawChunk, &Terms) -> Result<i32, E>,
    ) -> Result<i32, E> {
        let Scope::Invoke {
            world,
            ops,
            code,
            error,
            busy: busy @ false,
            ..
        } = self
        else {
            return Ok(status::WRONG_PHASE);
        };
        // SAFETY: the invoke owns the World; `busy` keeps host calls on this scope away from it.
        let world = unsafe { &mut **world };
        let Ok(desc) = parse(json).and_then(|v| parse_query(world, &v)) else {
            return Ok(status::INVALID);
        };
        let written = desc.terms.iter().filter_map(|t| match *t {
            Access::Write(id) | Access::WriteMarked(id) => Some(id),
            _ => None,
        });
        if let Some(why) = written.clone().find_map(|id| code.write_denied(world, id)) {
            *error = Some(format!("query writes {why}"));
            return Ok(status::DENIED);
        }
        let terms = Terms::new(world, &desc);
        let all = SystemDesc {
            query: desc.clone(),
            ..SystemDesc::new("", Stage::Update)
        };
        let mut layouts = Layouts::new(world, &all, true);
        for (i, c) in layouts.components.iter_mut().enumerate() {
            if code.write_denied(world, ComponentId(i as u32)).is_some() {
                c.1 &= !WRITE;
            }
        }
        for (ch, _) in &code.loaded().foreign.channels {
            grant(&mut layouts.channels, [ch.0], |c| c.2 &= !WRITE);
        }
        let Ok(mut q) = world.query_dynamic(desc) else {
            return Ok(status::INVALID);
        };
        *busy = true;
        let r = serial_chunks(&mut q, world, &layouts, code.apis(), |h, c| {
            call(h, c, &terms)
        });
        *busy = false;
        let (chunk_ops, status) = r?;
        ops.extend(chunk_ops);
        Ok(status)
    }
}

pub(crate) fn log(level: u32, msg: &[u8]) {
    let level = ["error", "warn", "info", "debug"]
        .get(level as usize)
        .unwrap_or(&"trace");
    eprintln!("[hot module {level}] {}", String::from_utf8_lossy(msg));
}

/// A system registered by a hot module.
struct HotSystem {
    code: Arc<Code>,
    system: u32,
    terms: Terms,
    layouts: Layouts,
    /// Native modules run the chunks of a parallel system on several threads.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    parallel: bool,
}

impl HotSystem {
    fn run(&mut self, world: &mut World, query: &mut QueryState) {
        if self.code.faulted() {
            return;
        }
        let system = self.system;
        let layouts = &self.layouts;
        let apis = self.code.apis();
        let ran: Result<(Vec<Op>, i32), String> = match &self.code.kind {
            #[cfg(not(target_arch = "wasm32"))]
            Kind::Native(lib) if self.parallel => Ok(native::parallel_chunks(
                query,
                world,
                layouts,
                &self.terms,
                apis,
                |h, c| lib.run_chunk(system, h, c),
            )),
            #[cfg(not(target_arch = "wasm32"))]
            Kind::Native(lib) => serial_chunks(query, world, layouts, apis, |h, c| {
                Ok::<_, String>(lib.run_chunk(system, h, c))
            }),
            Kind::Wasm(m) => {
                let mut inst = lock(m);
                serial_chunks(query, world, layouts, apis, |h, c| {
                    inst.run_chunk(system, h, c, &self.terms)
                        .map_err(|e| format!("run_chunk {}: {e}", wasm::trapped(&e)))
                })
            }
        };
        let done = ran.and_then(|(ops, s)| match s {
            s if s < 0 => Err(format!("run_chunk of system {system} returned status {s}")),
            _ => apply(world, ops),
        });
        if let Err(why) = done {
            self.code.fault(&why);
        }
    }
}

/// Serves a call of an API entry the module provides with id `api`: a `chunk` call reads the
/// World only; an exclusive call's deferred writes apply when it returns.
fn serve(code: &Arc<Code>, api: u32, call: &mut ApiCall) -> i32 {
    if code.faulted() {
        return status::FAILED;
    }
    let mut scope = match &mut call.world {
        ApiWorld::Chunk(w) => Scope::Read {
            world: *w,
            apis: code.apis(),
            owned: &code.loaded().owned,
        },
        ApiWorld::Exclusive(w) => Scope::Invoke {
            world: &mut **w,
            code: code.clone(),
            ops: Vec::new(),
            result: None,
            error: None,
            busy: false,
        },
    };
    let h = handle(&mut scope);
    let (entry, input) = (call.entry, call.input);
    let ran = match &code.kind {
        #[cfg(not(target_arch = "wasm32"))]
        Kind::Native(lib) => Ok(lib.api_call(api, entry, h, input, call.output)),
        Kind::Wasm(m) => lock(m)
            .api_call(api, entry, h, input, call.output)
            .map_err(|e| (wasm::status(&e), format!("{}: {e}", wasm::trapped(&e)))),
    };
    match ran {
        Err((s, why)) => {
            code.fault(&format!("api_call {why}"));
            s
        }
        Ok(status::PANIC) => {
            code.fault("api_call panicked");
            status::PANIC
        }
        Ok(s) if s < 0 => s,
        Ok(_) => match scope {
            // SAFETY: the call's exclusive World, borrowed by no one while the call returns.
            Scope::Invoke { world, ops, .. } => match apply(unsafe { &mut *world }, ops) {
                Ok(()) => status::OK,
                Err(why) => {
                    eprintln!("hot module `{}`: api_call: {why}", code.name);
                    status::FAILED
                }
            },
            _ => status::OK,
        },
    }
}

fn invoke(
    code: &Arc<Code>,
    capability: u32,
    app: &mut App,
    args: Value,
) -> Result<Value, CapError> {
    let gone = || {
        CapError::Failed(format!(
            "hot module `{}` faulted and is being unloaded",
            code.name
        ))
    };
    if code.faulted() {
        return Err(gone());
    }
    let args = args.to_string();
    let mut scope = Scope::Invoke {
        world: &mut app.world,
        code: code.clone(),
        ops: Vec::new(),
        result: None,
        error: None,
        busy: false,
    };
    let h = handle(&mut scope);
    let ran = match &code.kind {
        #[cfg(not(target_arch = "wasm32"))]
        Kind::Native(lib) => Ok(lib.invoke(capability, h, args.as_bytes())),
        Kind::Wasm(m) => lock(m).invoke(capability, h, args.as_bytes()),
    };
    let Scope::Invoke {
        ops, result, error, ..
    } = scope
    else {
        unreachable!()
    };
    let message = |s: i32| {
        let m = result.clone().or_else(|| error.clone());
        m.unwrap_or_else(|| format!("capability failed with status {s}"))
    };
    match ran {
        Err(trap) => {
            let why = format!("invoke {}: {trap}", wasm::trapped(&trap));
            code.fault(&why);
            Err(CapError::from_status(wasm::status(&trap), why))
        }
        Ok(status::PANIC) => {
            code.fault("invoke panicked");
            Err(CapError::Panic(message(status::PANIC)))
        }
        Ok(s) if s < 0 => Err(CapError::from_status(s, message(s))),
        Ok(_) => {
            apply(&mut app.world, ops).map_err(CapError::Failed)?;
            match result {
                Some(json) => serde_json::from_str(&json).map_err(|e| {
                    CapError::Failed(format!("capability returned invalid JSON: {e}"))
                }),
                None => Ok(Value::Null),
            }
        }
    }
}
