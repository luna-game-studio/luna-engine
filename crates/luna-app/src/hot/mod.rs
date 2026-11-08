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
use std::sync::{Arc, Mutex};

use luna_abi::status;
use luna_ecs::{
    Access, BlobId, ChannelId, ComponentId, EcsError, Entity, EventCursor, QueryDesc, QueryState,
    RawChunk, Stage, Symbol, SystemDesc, World,
};
use serde_json::Value;

use crate::{App, CapError, CapabilityDesc, Module, ModuleContext, ModuleError, ModuleManifest};

pub(crate) enum Source {
    /// A native library, or a wasm file if the extension is `.wasm`.
    Path(PathBuf),
    Wasm(Vec<u8>),
}

/// A hot module as the App's module list sees it. `load` opens the code (a fresh shadow copy
/// for native libraries) and `unload` closes it.
pub(crate) struct HotModule {
    name: String,
    source: Source,
    code: Option<Arc<Code>>,
}

impl HotModule {
    pub(crate) fn new(name: String, source: Source) -> Self {
        HotModule {
            name,
            source,
            code: None,
        }
    }
}

impl Module for HotModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(&self.name, "hot", &[])
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let failed =
            |why: String| ModuleError::Failed(format!("hot module `{}`: {why}", self.name));
        let code = Arc::new(Code::open(&self.name, &self.source).map_err(failed)?);
        let mut scope = Scope::Load {
            ctx,
            code: code.clone(),
            error: None,
        };
        let h = handle(&mut scope);
        let status = match &code.kind {
            #[cfg(not(target_arch = "wasm32"))]
            Kind::Native(lib) => Ok(lib.load(h)),
            Kind::Wasm(m) => lock(m).load(h).map_err(|e| e.to_string()),
        };
        let Scope::Load { error, .. } = scope else {
            unreachable!()
        };
        match status {
            Ok(s) if s >= 0 => {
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
                self.name
            );
        }
    }

    fn faulted(&self) -> bool {
        self.code.as_ref().is_some_and(|c| c.faulted())
    }
}

/// The loaded code of one hot module. Systems and capabilities hold it, so it stays open until
/// the last of them is removed.
pub(crate) struct Code {
    name: String,
    faulted: AtomicBool,
    kind: Kind,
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
    fn open(name: &str, source: &Source) -> Result<Code, String> {
        let kind = match source {
            Source::Wasm(bytes) => Kind::Wasm(Mutex::new(wasm::Instance::new(bytes)?)),
            Source::Path(p) if p.extension().is_some_and(|e| e == "wasm") => {
                let bytes =
                    std::fs::read(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
                Kind::Wasm(Mutex::new(wasm::Instance::new(&bytes)?))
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
            name: name.to_string(),
            faulted: AtomicBool::new(false),
            kind,
        })
    }

    fn faulted(&self) -> bool {
        self.faulted.load(Ordering::Acquire)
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
        /// Why the last failing host call failed, reported if load fails.
        error: Option<String>,
    },
    Chunk {
        layouts: &'a Layouts,
        ops: Vec<Op>,
    },
    Invoke {
        world: *mut World,
        /// For native `query`, which calls back into the library.
        #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
        code: Arc<Code>,
        ops: Vec<Op>,
        result: Option<String>,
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

fn parse(json: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(json).map_err(|e| format!("invalid JSON: {e}"))
}

fn component_by_name(world: &World, name: &str) -> Result<ComponentId, String> {
    world
        .component_id_by_name(name)
        .ok_or_else(|| format!("no component named `{name}`"))
}

/// `{terms: [{access, component}], with, without}` with components by name.
fn parse_query(world: &World, v: &Value) -> Result<QueryDesc, String> {
    let names = |key: &str| -> Result<Vec<ComponentId>, String> {
        let items = v.get(key).and_then(Value::as_array).into_iter().flatten();
        items
            .map(|n| component_by_name(world, n.as_str().unwrap_or("")))
            .collect()
    };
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
            other => {
                return Err(format!(
                    "unknown term access {other:?}; use entity, read or write"
                ));
            }
        });
    }
    Ok(QueryDesc {
        terms,
        with: names("with")?,
        without: names("without")?,
        changed: Vec::new(),
    })
}

fn parse_stage(s: &str) -> Option<Stage> {
    Stage::ALL.into_iter().find(|stage| stage.name() == s)
}

/// Per query term: bytes per row and whether the term is written.
pub(crate) struct Terms {
    sizes: Vec<usize>,
    writes: Vec<bool>,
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
        }
    }
}

/// What `run_chunk` host calls check their arguments against, taken before the query runs.
pub(crate) struct Layouts {
    /// Size of every registered component, by id.
    components: Vec<u32>,
    /// Record size and payload bound of every channel, by id.
    channels: Vec<(u32, u32)>,
    blobs: usize,
}

impl Layouts {
    pub(crate) fn of(world: &World) -> Layouts {
        let channels = (0..)
            .map_while(|i| world.channel_desc(ChannelId(i)))
            .map(|d| (d.record.size, d.payload_bytes))
            .collect();
        Layouts {
            components: world.components().map(|(_, d)| d.size).collect(),
            channels,
            blobs: world.blob_names().count(),
        }
    }
}

/// Calls `call(handle, chunk)` for each chunk with a fresh chunk scope, one after another, and
/// returns the chunks' commands in chunk order plus the first negative status (which stops it).
fn serial_chunks<E>(
    query: &mut QueryState,
    world: &mut World,
    mut call: impl FnMut(u64, &RawChunk) -> Result<i32, E>,
) -> Result<(Vec<Op>, i32), E> {
    let layouts = Layouts::of(world);
    let (mut ops, mut status, mut err) = (Vec::new(), status::OK, None);
    query.for_each_chunk_raw(world, |chunk| {
        if status < 0 || err.is_some() {
            return;
        }
        let mut scope = Scope::Chunk {
            layouts: &layouts,
            ops: Vec::new(),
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
        if let Scope::Load { error, .. } = self {
            *error = Some(why);
        }
        status
    }

    pub(crate) fn register_component(&mut self, json: &[u8]) -> Result<u32, i32> {
        let Scope::Load { ctx, .. } = self else {
            return Err(status::WRONG_PHASE);
        };
        // shortcut: a module owns the components named `<module>::*`; use the registry of
        // first registrations once modules record what they own.
        let owner = format!("{}::", ctx.module_name());
        let r = parse(json)
            .and_then(|v| crate::reflect::parse_descriptor(&v).map_err(|e| e.0))
            .map_err(invalid)
            .and_then(|d| {
                let w = ctx.world();
                // The owner may change a layout; its rows migrate by field name.
                if d.name.starts_with(&owner) {
                    w.migrate_component(d)
                } else {
                    w.register_dynamic(d)
                }
                .map_err(ecs)
            });
        r.map(|id| id.0).map_err(|e| self.fail(e))
    }

    pub(crate) fn register_system(&mut self, json: &[u8], system: u32) -> i32 {
        let Scope::Load { ctx, code, .. } = self else {
            return status::WRONG_PHASE;
        };
        let code = code.clone();
        let r = (|| {
            let v = parse(json).map_err(invalid)?;
            let name = v
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("system needs a string `name`"))?;
            let stage = v.get("stage").and_then(Value::as_str).unwrap_or("update");
            let stage = parse_stage(stage)
                .ok_or_else(|| invalid(format!("system `{name}`: unknown stage `{stage}`")))?;
            let query = parse_query(ctx.world(), &v)
                .map_err(|e| invalid(format!("system `{name}`: {e}")))?;
            let parallel = v.get("parallel").and_then(Value::as_bool).unwrap_or(false);
            let mut sys = HotSystem {
                terms: Terms::new(ctx.world(), &query),
                code,
                system,
                parallel,
            };
            // Exclusive until hot systems declare what their chunks touch beyond the query.
            let desc = SystemDesc {
                query,
                parallel,
                exclusive: true,
                ..SystemDesc::new(name, stage)
            };
            ctx.system(desc, move |w, q: &mut QueryState| sys.run(w, q))
                .map_err(|e| {
                    let e = CapError::from(e);
                    (e.status(), e.message())
                })?;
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
                    .map_err(|e| {
                        let e = CapError::from(e);
                        (e.status(), e.message())
                    })
            });
        r.map_or_else(|e| self.fail(e), |()| status::OK)
    }

    /// Looks command data up in the chunk's layouts or the invoke's World; `NOT_FOUND` if absent.
    fn lookup<T>(
        &self,
        in_chunk: impl FnOnce(&Layouts) -> Option<T>,
        in_world: impl FnOnce(&World) -> Option<T>,
    ) -> Result<T, i32> {
        let found = match self {
            Scope::Chunk { layouts, .. } => in_chunk(layouts),
            // SAFETY: the invoke owns the World exclusively while no query runs.
            Scope::Invoke {
                world, busy: false, ..
            } => in_world(unsafe { &**world }),
            _ => return Err(status::WRONG_PHASE),
        };
        found.ok_or(status::NOT_FOUND)
    }

    /// Size of component `id`, for checking command data.
    pub(crate) fn component_size(&self, id: u32) -> Result<usize, i32> {
        self.lookup(
            |l| l.components.get(id as usize).copied(),
            |w| w.component_desc(ComponentId(id)).map(|d| d.size),
        )
        .map(|s| s as usize)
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

    /// The component's bytes; the caller copies them out right away.
    pub(crate) fn get(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        let Scope::Invoke {
            world, busy: false, ..
        } = self
        else {
            return Err(status::WRONG_PHASE);
        };
        // SAFETY: the invoke owns the World exclusively while no query runs.
        let world = unsafe { &**world };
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
            |l| l.channels.get(channel as usize).copied(),
            |w| {
                let d = w.channel_desc(ChannelId(channel))?;
                Some((d.record.size, d.payload_bytes))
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

    /// The events from `since` on, packed, and the next unread sequence number.
    pub(crate) fn events_read(&mut self, channel: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        let Scope::Invoke { .. } = self else {
            return Err(status::WRONG_PHASE);
        };
        let world = self.world()?;
        let channel = ChannelId(channel);
        world.channel_desc(channel).ok_or(status::NOT_FOUND)?;
        let mut cursor = EventCursor {
            channel,
            next: since,
        };
        let events = match world.read_events(&mut cursor) {
            Ok(events) => events,
            // The cursor moved to the oldest event kept; the module sees the gap in `seq`.
            Err(_) => world
                .read_events(&mut cursor)
                .expect("cursor is at the oldest event"),
        };
        let packed = luna_abi::pack_events(events.map(|e| (e.seq, e.record, e.payload)));
        Ok((packed, cursor.next))
    }

    pub(crate) fn blob_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        Ok(self.world()?.register_blob(name).0)
    }

    /// The entity's blob; the caller copies it out right away.
    pub(crate) fn blob_get(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        let Scope::Invoke { .. } = self else {
            return Err(status::WRONG_PHASE);
        };
        let e = Entity::from_bits(entity).ok_or(status::INVALID)?;
        let world: &World = self.world()?;
        world.blob(e, BlobId(blob)).ok_or(status::NOT_FOUND)
    }

    pub(crate) fn blob_set(&mut self, entity: u64, blob: u32, bytes: &[u8]) -> i32 {
        let Some(e) = Entity::from_bits(entity) else {
            return status::INVALID;
        };
        let known = self.lookup(
            |l| ((blob as usize) < l.blobs).then_some(()),
            |w| w.blob_name(BlobId(blob)).map(|_| ()),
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
        let terms = Terms::new(world, &desc);
        let Ok(mut q) = world.query_dynamic(desc) else {
            return Ok(status::INVALID);
        };
        *busy = true;
        let r = serial_chunks(&mut q, world, |h, c| call(h, c, &terms));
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
        let ran: Result<(Vec<Op>, i32), String> = match &self.code.kind {
            #[cfg(not(target_arch = "wasm32"))]
            Kind::Native(lib) if self.parallel => Ok(native::parallel_chunks(
                query,
                world,
                &self.terms,
                |h, c| lib.run_chunk(system, h, c),
            )),
            #[cfg(not(target_arch = "wasm32"))]
            Kind::Native(lib) => serial_chunks(query, world, |h, c| {
                Ok::<_, String>(lib.run_chunk(system, h, c))
            }),
            Kind::Wasm(m) => {
                let mut inst = lock(m);
                serial_chunks(query, world, |h, c| {
                    inst.run_chunk(system, h, c, &self.terms)
                        .map_err(|e| format!("run_chunk trapped: {e}"))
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
        busy: false,
    };
    let h = handle(&mut scope);
    let ran = match &code.kind {
        #[cfg(not(target_arch = "wasm32"))]
        Kind::Native(lib) => Ok(lib.invoke(capability, h, args.as_bytes())),
        Kind::Wasm(m) => lock(m).invoke(capability, h, args.as_bytes()),
    };
    let Scope::Invoke { ops, result, .. } = scope else {
        unreachable!()
    };
    let message = |s: i32| {
        result
            .clone()
            .unwrap_or_else(|| format!("capability failed with status {s}"))
    };
    match ran {
        Err(trap) => {
            code.fault(&format!("invoke trapped: {trap}"));
            Err(CapError::Panic(format!("invoke trapped: {trap}")))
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
