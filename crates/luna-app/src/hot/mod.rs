//! Hot modules: native shared libraries that speak the `luna-abi` C ABI, and module crates of
//! the same kind linked into the binary.
//!
//! Every host call carries a handle (`ctx` or `run`) that is the address of a [`Scope`]: what
//! the call may touch (the module context during load, a command buffer during `run_chunk`,
//! the Registry during `invoke`).

mod native;

pub use native::{HostScope, NativeLibrary, host_table, with_handle};

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use luna_abi::status;
use luna_ecs::{
    Access, BlobId, ChannelId, ComponentId, EcsError, Entity, EventCursor, FixedTime, QueryDesc,
    QueryState, RawChunk, Registry, Stage, Symbol, SystemDesc, Time,
};
use serde_json::Value;

use crate::boundary::{Boundary, READ, SystemAccess, WRITE};
use crate::{
    Api, ApiCall, ApiDesc, ApiRegistry, App, CapError, CapabilityDesc, Module, ModuleContext,
    ModuleError, ModuleManifest,
};

/// Where a hot module's code is.
pub(crate) enum Source {
    /// A shared library; every load opens a fresh shadow copy and unload closes it.
    File(PathBuf),
    /// Linked into the binary; a reload runs the same code's load again.
    Linked(luna_abi::LinkedModule),
}

/// A hot module as the App's module list sees it.
pub(crate) struct HotModule {
    /// From its `luna.module` or JSON form, with `build` set by the host.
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
        let status = with_handle(&mut scope, |h| code.lib.load(h));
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
            s if s >= 0 => {
                let loaded = Loaded {
                    apis,
                    boundary: ctx.boundary(owned),
                };
                let _ = code.loaded.set(loaded);
                self.code = Some(code);
                Ok(())
            }
            s => Err(failed(error.unwrap_or_else(|| {
                format!("luna_module_load returned status {s}")
            }))),
        }
    }

    fn unload(&mut self, _registry: &mut Registry) {
        let Some(code) = self.code.take() else { return };
        if code.faulted() {
            return;
        }
        let status = code.lib.unload();
        if status < 0 {
            eprintln!(
                "hot module `{}`: luna_module_unload returned status {status}",
                self.manifest.name
            );
        }
    }

    fn faulted(&self) -> bool {
        self.code.as_ref().is_some_and(|c| c.faulted())
    }

    fn docs(&self) -> Vec<crate::DocFile> {
        match &self.source {
            Source::Linked(l) => {
                let files = l.doc_files.iter().flat_map(|d| d.1.iter().copied());
                files.collect()
            }
            Source::File(_) => Vec::new(),
        }
    }

    /// The `*.strings` files in `strings/` beside the library and its manifest.
    fn strings(&self) -> Vec<crate::StringsFile> {
        let Source::File(path) = &self.source else {
            return Vec::new();
        };
        let dir = path.with_file_name("strings");
        let Ok(read) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = read
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.to_string_lossy().ends_with(".strings"))
            .collect();
        files.sort();
        files.into_iter().map(crate::StringsFile::File).collect()
    }
}

/// What a successful load leaves for the module's calls.
struct Loaded {
    /// The API handles `use_api` gave out, by handle.
    apis: Vec<Api>,
    /// What the module may write and send to at call time.
    boundary: Boundary,
}

/// The loaded code of one hot module. Systems and capabilities hold it, so it stays open until
/// the last of them is removed.
pub(crate) struct Code {
    name: String,
    faulted: AtomicBool,
    lib: NativeLibrary,
    /// Set when `luna_module_load` succeeds, before any other call into the module.
    loaded: OnceLock<Loaded>,
}

impl Code {
    fn open(manifest: &ModuleManifest, source: &Source) -> Result<Code, String> {
        Ok(Code {
            name: manifest.name.clone(),
            faulted: AtomicBool::new(false),
            lib: match source {
                Source::File(path) => NativeLibrary::open(path)?,
                Source::Linked(l) => NativeLibrary::linked(&l.entries),
            },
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

    fn write_denied(&self, registry: &Registry, id: ComponentId) -> Option<String> {
        self.loaded().boundary.write_denied(registry, id)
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
    /// A spawn whose entity was reserved when it was made.
    Commands(luna_ecs::Commands),
    Despawn(Entity),
    Insert(Entity, ComponentId, Vec<u8>),
    Remove(Entity, ComponentId),
    SetBlob(Entity, BlobId, Vec<u8>),
    Send(ChannelId, Vec<u8>, Vec<u8>),
    Attach(Entity, Entity, Option<Entity>),
    Detach(Entity),
}

fn apply(registry: &mut Registry, ops: Vec<Op>) -> Result<(), String> {
    for op in ops {
        match op {
            Op::Spawn(parts) => {
                let parts: Vec<_> = parts.iter().map(|(id, b)| (*id, b.as_slice())).collect();
                registry.spawn_raw(&parts).map_err(|e| e.to_string())?;
            }
            Op::Commands(c) => c.apply(registry),
            Op::Despawn(e) => {
                registry.despawn(e);
            }
            Op::Insert(e, id, bytes) => {
                registry
                    .insert_raw(e, &[(id, &bytes)])
                    .map_err(|e| e.to_string())?;
            }
            Op::Remove(e, id) => {
                registry.remove_raw(e, id);
            }
            Op::SetBlob(e, id, bytes) => {
                registry.set_blob(e, id, bytes);
            }
            Op::Send(ch, record, payload) => {
                registry
                    .send_event(ch, &record, &payload)
                    .map_err(|e| e.to_string())?;
            }
            // Like the other deferred edits, an entity despawned by now is skipped.
            Op::Attach(child, parent, before) => match registry.attach(child, parent, before) {
                Ok(()) | Err(EcsError::DeadEntity(_)) => {}
                Err(e) => return Err(e.to_string()),
            },
            Op::Detach(e) => {
                let _ = registry.detach(e);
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
        layouts: &'a SystemAccess,
        /// Read-only while the query that hands out the chunk runs: no structural change
        /// happens, and chunk reads never touch a component the query writes.
        registry: *const Registry,
        /// The system runs in the `fixed` stage: `chunk_time` reads the fixed clock.
        fixed: bool,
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
        registry: *const Registry,
        apis: &'a [Api],
        owned: &'a [ComponentId],
    },
    Invoke {
        registry: *mut Registry,
        /// For native `query`, which calls back into the library, the module's API handles and
        /// what it may write.
        code: Arc<Code>,
        ops: Vec<Op>,
        result: Option<String>,
        /// Why the last refused host call was refused, the message if the call fails without a
        /// result.
        error: Option<String>,
        /// A `query` is running; the Registry is borrowed by it.
        busy: bool,
    },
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

fn component_by_name(registry: &Registry, name: &str) -> Result<ComponentId, String> {
    registry
        .component_id_by_name(name)
        .ok_or_else(|| format!("no component named `{name}`"))
}

/// The strings of list `key` of `v` (missing is empty).
fn strings<'v>(v: &'v Value, key: &str) -> impl Iterator<Item = &'v str> {
    let items = v.get(key).and_then(Value::as_array).into_iter().flatten();
    items.map(|n| n.as_str().unwrap_or(""))
}

/// The components named in list `key` of `v`.
fn components(registry: &Registry, v: &Value, key: &str) -> Result<Vec<ComponentId>, String> {
    strings(v, key)
        .map(|n| component_by_name(registry, n))
        .collect()
}

/// `{terms: [{access, component}], with, without, changed}` with components by name.
fn parse_query(registry: &Registry, v: &Value) -> Result<QueryDesc, String> {
    let names = |key: &str| components(registry, v, key);
    let mut terms = Vec::new();
    for t in v
        .get("terms")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let component = || {
            component_by_name(
                registry,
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
/// with, without, changed, reads, reads_all, writes, blob_reads, blob_writes, sends, reads_events,
/// parallel}`, with components, blobs and channels (by record name) named. Blob names are
/// registered if new.
pub fn parse_system(registry: &mut Registry, v: &Value) -> Result<SystemDesc, String> {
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
                    registry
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
            query: parse_query(registry, v)?,
            reads: components(registry, v, "reads")?,
            reads_all: v.get("reads_all").and_then(Value::as_bool).unwrap_or(false),
            writes: components(registry, v, "writes")?,
            sends,
            reads_events,
            parallel: v.get("parallel").and_then(Value::as_bool).unwrap_or(false),
            ..SystemDesc::new(name, stage)
        };
        let mut blobs = |key| strings(v, key).map(|n| registry.register_blob(n)).collect();
        Ok(SystemDesc {
            blob_reads: blobs("blob_reads"),
            blob_writes: blobs("blob_writes"),
            ..desc
        })
    })();
    r.map_err(|e: String| format!("system `{name}`: {e}"))
}

fn parse_stage(s: &str) -> Option<Stage> {
    Stage::ALL.into_iter().find(|stage| stage.name() == s)
}

/// Per query term: bytes per row; the `write_marked` terms' components.
pub(crate) struct Terms {
    sizes: Vec<usize>,
    marked: Vec<ComponentId>,
}

impl Terms {
    fn new(registry: &Registry, desc: &QueryDesc) -> Terms {
        let size = |id: ComponentId| registry.component_desc(id).map_or(0, |d| d.size as usize);
        Terms {
            sizes: desc
                .terms
                .iter()
                .map(|t| match *t {
                    Access::Entity => size_of::<Entity>(),
                    Access::Read(id) | Access::Write(id) | Access::WriteMarked(id) => size(id),
                })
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

/// Calls `call(handle, chunk)` for each chunk with a fresh chunk scope, one after another, and
/// returns the chunks' commands in chunk order plus the first negative status (which stops it).
fn serial_chunks(
    query: &mut QueryState,
    registry: &mut Registry,
    layouts: &SystemAccess,
    fixed: bool,
    apis: &[Api],
    mut call: impl FnMut(u64, &RawChunk) -> i32,
) -> (Vec<Op>, i32) {
    let reader: *const Registry = registry;
    let (mut ops, mut status) = (Vec::new(), status::OK);
    query.for_each_chunk_raw(registry, |chunk| {
        if status < 0 {
            return;
        }
        let mut scope = Scope::Chunk {
            layouts,
            registry: reader,
            fixed,
            marks: chunk.marks,
            rows: chunk.len,
            ops: Vec::new(),
            apis,
        };
        let s = with_handle(&mut scope, |h| call(h, &chunk));
        if s < 0 {
            status = s;
        }
        if let Scope::Chunk { ops: o, .. } = scope {
            ops.extend(o);
        }
    });
    (ops, status)
}

impl Scope<'_, '_> {
    fn fail(&mut self, (status, why): Failure) -> i32 {
        if let Scope::Load { error, .. } | Scope::Invoke { error, .. } = self {
            *error = Some(why);
        }
        status
    }

    /// Checks `need` in the chunk's layouts, or the invoke's Registry and module with `in_registry`,
    /// which says why it refuses.
    fn lookup<T>(
        &mut self,
        in_chunk: impl FnOnce(&SystemAccess) -> Result<T, i32>,
        in_registry: impl FnOnce(&Registry, &Code) -> Result<T, Failure>,
    ) -> Result<T, i32> {
        let r = match self {
            Scope::Chunk { layouts, .. } => return in_chunk(layouts),
            // SAFETY: the invoke owns the Registry exclusively while no query runs.
            Scope::Invoke {
                registry,
                code,
                busy: false,
                ..
            } => in_registry(unsafe { &**registry }, code),
            _ => return Err(status::WRONG_PHASE),
        };
        r.map_err(|e| self.fail(e))
    }

    /// The Registry a chunk or an invoke outside a query may read.
    fn reader(&self) -> Result<&Registry, i32> {
        match self {
            // SAFETY: see `Scope::Chunk::registry`.
            Scope::Chunk { registry, .. } | Scope::Read { registry, .. } => {
                Ok(unsafe { &**registry })
            }
            // SAFETY: the invoke owns the Registry exclusively while no query runs.
            Scope::Invoke {
                registry,
                busy: false,
                ..
            } => Ok(unsafe { &**registry }),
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

    /// `data` cut into the components of `ids`, each checked for writing.
    fn parts(&mut self, ids: &[u32], data: &[u8]) -> Result<Vec<(ComponentId, Vec<u8>)>, i32> {
        let mut parts = Vec::with_capacity(ids.len());
        let mut at = 0;
        for &id in ids {
            let size = self.component_size(id)?;
            let bytes = data.get(at..at + size).ok_or(status::INVALID)?;
            parts.push((ComponentId(id), bytes.to_vec()));
            at += size;
        }
        Ok(parts)
    }

    fn push(&mut self, op: Op) -> i32 {
        if !matches!(op, Op::Send(..))
            && let Err(s) = self.check_structural_write()
        {
            return s;
        }
        match self.ops() {
            Ok(ops) => {
                ops.push(op);
                status::OK
            }
            Err(s) => s,
        }
    }

    fn check_structural_write(&mut self) -> Result<(), i32> {
        if self.is_tooling() {
            return Err(self.fail((
                status::DENIED,
                "a tooling module can use commands only through an invocation".into(),
            )));
        }
        Ok(())
    }

    fn is_tooling(&self) -> bool {
        match self {
            Scope::Load { ctx, .. } => ctx.manifest().tooling,
            Scope::Chunk { layouts, .. } => layouts.is_tooling(),
            Scope::Invoke { code, .. } => code.loaded().boundary.is_tooling(),
            Scope::Read { .. } => false,
        }
    }

    /// The Registry of a load or of an invoke outside a query.
    fn registry(&mut self) -> Result<&mut Registry, i32> {
        match self {
            Scope::Load { ctx, .. } => Ok(ctx.registry()),
            // SAFETY: the invoke owns the Registry exclusively while no query runs.
            Scope::Invoke {
                registry,
                busy: false,
                ..
            } => Ok(unsafe { &mut **registry }),
            _ => Err(status::WRONG_PHASE),
        }
    }

    fn events(
        &self,
        channel: u32,
        since: u64,
        pack: impl FnOnce(&mut dyn Iterator<Item = luna_ecs::Event<'_>>) -> Vec<u8>,
    ) -> Result<(Vec<u8>, u64), i32> {
        let registry = self.reader()?;
        let channel = ChannelId(channel);
        registry.channel_desc(channel).ok_or(status::NOT_FOUND)?;
        let mut cursor = EventCursor {
            channel,
            next: since,
        };
        let mut events = match registry.read_events(&mut cursor) {
            Ok(events) => events,
            // The cursor moved to the oldest event kept; the module sees the gap in `seq`.
            Err(_) => registry
                .read_events(&mut cursor)
                .expect("cursor is at the oldest event"),
        };
        Ok((pack(&mut events), cursor.next))
    }
}

/// The host functions behind the host table. Errors are statuses.
impl HostScope for Scope<'_, '_> {
    fn register_component(&mut self, json: &[u8]) -> Result<u32, i32> {
        let Scope::Load { ctx, owned, .. } = self else {
            return Err(status::WRONG_PHASE);
        };
        // shortcut: a module owns the components named `<module>::*`; use the registry of
        // first registrations once modules record what they own.
        let owner = format!("{}::", ctx.module_name());
        let tooling = ctx.manifest().tooling;
        let r = parse(json)
            .and_then(|v| crate::reflect::parse_descriptor(&v).map_err(|e| e.0))
            .map_err(invalid)
            .and_then(|d| {
                let registry = ctx.registry();
                let new = registry.component_id_by_name(&d.name).is_none();
                // The owner may change a layout; its rows migrate by field name.
                let id = if !tooling && d.name.starts_with(&owner) {
                    registry.migrate_component(d)
                } else {
                    registry.register_dynamic(d)
                }
                .map_err(ecs)?;
                if new {
                    owned.push(id);
                }
                Ok(id)
            });
        r.map(|id| id.0).map_err(|e| self.fail(e))
    }

    fn register_system(&mut self, json: &[u8], system: u32) -> i32 {
        let Scope::Load {
            ctx, code, owned, ..
        } = self
        else {
            return status::WRONG_PHASE;
        };
        let code = code.clone();
        let r = (|| {
            let v = parse(json).map_err(invalid)?;
            let desc = parse_system(ctx.registry(), &v).map_err(invalid)?;
            ctx.check_declaration(&desc, owned)
                .map_err(|e| (status::DENIED, e.to_string()))?;
            let layouts = ctx.system_access(&desc);
            let registry = ctx.registry();
            let mut sys = HotSystem {
                terms: Terms::new(registry, &desc.query),
                layouts,
                code,
                system,
                parallel: desc.parallel,
                fixed: desc.stage == Stage::Fixed,
            };
            ctx.system(desc, move |w, q: &mut QueryState| sys.run(w, q))
                .map_err(module)?;
            Ok::<_, Failure>(())
        })();
        r.map_or_else(|e| self.fail(e), |()| status::OK)
    }

    fn register_capability(&mut self, json: &[u8], capability: u32) -> i32 {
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

    fn provide_api(&mut self, json: &[u8], api: u32) -> i32 {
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
                ctx.provide(desc, serve).map_err(module)
            });
        r.map_or_else(|e| self.fail(e), |()| status::OK)
    }

    /// A handle to an API the manifest's `uses` lists (`DENIED` otherwise).
    fn use_api(&mut self, name: &[u8], minor: u32) -> Result<u32, i32> {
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

    /// Calls an API entry with the Registry of a chunk (shared) or an invoke (exclusive).
    fn api_call(&mut self, api: u32, entry: u32, input: &[u8], output: &mut [u8]) -> i32 {
        let tooling = self.is_tooling();
        let (apis, registry) = match self {
            // SAFETY: see `Scope::Chunk::registry`; a read scope's Registry is shared the same way.
            Scope::Chunk { apis, registry, .. } | Scope::Read { apis, registry, .. } => {
                (*apis, ApiRegistry::Chunk(unsafe { &**registry }))
            }
            // SAFETY: the invoke owns the Registry exclusively while no query runs.
            Scope::Invoke {
                code,
                registry,
                busy: false,
                ..
            } => (
                code.apis(),
                ApiRegistry::Exclusive(unsafe { &mut **registry }),
            ),
            _ => return status::WRONG_PHASE,
        };
        let registry = if tooling {
            ApiRegistry::Chunk(registry.read())
        } else {
            registry
        };
        match apis.get(api as usize) {
            Some(a) => a.call_raw(entry, registry, input, output),
            None => status::NOT_FOUND,
        }
    }

    /// Size of component `id`, for checking the data of a write the module may make.
    fn component_size(&mut self, id: u32) -> Result<usize, i32> {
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

    /// `data` holds the components' bytes back to back in `ids` order.
    fn spawn(&mut self, ids: &[u32], data: &[u8]) -> i32 {
        match self.parts(ids, data) {
            Ok(parts) => self.push(Op::Spawn(parts)),
            Err(s) => s,
        }
    }

    fn spawn_entity(&mut self, ids: &[u32], data: &[u8]) -> Result<u64, i32> {
        self.check_structural_write()?;
        let parts = self.parts(ids, data)?;
        let mut c = self.reader()?.commands();
        let e = c.spawn_empty();
        let parts: Vec<_> = parts.iter().map(|(id, b)| (*id, b.as_slice())).collect();
        c.insert_raw(e, &parts);
        match self.push(Op::Commands(c)) {
            status::OK => Ok(e.to_bits()),
            s => Err(s),
        }
    }

    /// A system that calls it declares reading the clock it runs on (`luna-ecs::Time` or
    /// `luna-ecs::FixedTime`), as a read of any component.
    fn chunk_time(&mut self) -> Result<(f64, u64), i32> {
        match self {
            // SAFETY: see `Scope::Chunk::registry`.
            Scope::Chunk {
                registry, fixed, ..
            } => Ok(clock(unsafe { &**registry }, *fixed)),
            _ => Err(status::WRONG_PHASE),
        }
    }

    fn despawn(&mut self, entity: u64) -> i32 {
        match Entity::from_bits(entity) {
            Some(e) => self.push(Op::Despawn(e)),
            None => status::INVALID,
        }
    }

    fn attach(&mut self, child: u64, parent: u64, before: u64) -> i32 {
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

    fn detach(&mut self, entity: u64) -> i32 {
        match Entity::from_bits(entity) {
            Some(e) => self.push(Op::Detach(e)),
            None => status::INVALID,
        }
    }

    fn insert(&mut self, entity: u64, component: u32, bytes: &[u8]) -> i32 {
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

    fn remove(&mut self, entity: u64, component: u32) -> i32 {
        let Some(e) = Entity::from_bits(entity) else {
            return status::INVALID;
        };
        match self.component_size(component) {
            Ok(_) => self.push(Op::Remove(e, ComponentId(component))),
            Err(s) => s,
        }
    }

    /// The component's bytes, in an invoke only; the caller copies them out right away.
    fn get(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        if !matches!(self, Scope::Invoke { .. }) {
            return Err(status::WRONG_PHASE);
        }
        self.read_component(entity, component)
    }

    /// The component's bytes, in a chunk if the system may read it; the caller copies them
    /// out right away.
    fn read_component(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        match self {
            Scope::Chunk { layouts, .. } => {
                layouts.component(component, READ)?;
            }
            Scope::Read { owned, .. } if !owned.contains(&ComponentId(component)) => {
                return Err(status::DENIED);
            }
            _ => {}
        }
        let registry = self.reader()?;
        let e = Entity::from_bits(entity).ok_or(status::INVALID)?;
        let id = ComponentId(component);
        let size = registry.component_desc(id).ok_or(status::NOT_FOUND)?.size as usize;
        let p = registry.get_raw(e, id).ok_or(status::NOT_FOUND)?;
        // SAFETY: the entity has the component, whose column row holds `size` bytes.
        Ok(unsafe { std::slice::from_raw_parts(p, size) })
    }

    fn component_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        let registry: &Registry = match self {
            Scope::Load { ctx, .. } => ctx.registry(),
            // SAFETY: as in `get`.
            Scope::Invoke {
                registry,
                busy: false,
                ..
            } => unsafe { &**registry },
            _ => return Err(status::WRONG_PHASE),
        };
        registry
            .component_id_by_name(name)
            .map(|id| id.0)
            .ok_or(status::NOT_FOUND)
    }

    fn register_channel(&mut self, json: &[u8]) -> Result<u32, i32> {
        let Scope::Load { ctx, .. } = self else {
            return Err(status::WRONG_PHASE);
        };
        let r = parse(json)
            .and_then(|v| crate::reflect::parse_channel(&v).map_err(|e| e.0))
            .map_err(invalid)
            .and_then(|d| ctx.registry().register_channel(d).map_err(ecs));
        r.map(|id| id.0).map_err(|e| self.fail(e))
    }

    fn channel_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        let id = self.registry()?.channel_id(name).ok_or(status::NOT_FOUND)?;
        Ok(id.0)
    }

    fn events_send(&mut self, channel: u32, record: &[u8], payload: &[u8]) -> i32 {
        let bounds = self.lookup(
            |l| l.channel(channel, WRITE),
            |w, code| {
                let ch = ChannelId(channel);
                let d = w
                    .channel_desc(ch)
                    .ok_or((status::NOT_FOUND, String::new()))?;
                match code.loaded().boundary.send_denied(w, ch) {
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
    fn events_read(&mut self, channel: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        if !matches!(self, Scope::Invoke { .. }) {
            return Err(status::WRONG_PHASE);
        }
        self.events(channel, since, |events| {
            luna_abi::pack_events(events.map(|e| (e.seq, e.record, e.payload)))
        })
    }

    /// The events from `since` on, packed with the step header, in a chunk if the system reads
    /// the channel, and the next unread sequence number.
    fn read_events(&mut self, channel: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        if let Scope::Chunk { layouts, .. } = self {
            layouts.channel(channel, READ)?;
        }
        self.events(channel, since, |events| {
            luna_abi::pack_read_events(
                events.map(|e| (e.seq, e.step, e.resimulating, e.record, e.payload)),
            )
        })
    }

    fn blob_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        if self.is_tooling() && !matches!(self, Scope::Load { .. }) {
            return self
                .reader()?
                .blob_id(name)
                .map(|id| id.0)
                .ok_or(status::NOT_FOUND);
        }
        Ok(self.registry()?.register_blob(name).0)
    }

    /// The entity's blob, in an invoke only; the caller copies it out right away.
    fn blob_get(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        if !matches!(self, Scope::Invoke { .. }) {
            return Err(status::WRONG_PHASE);
        }
        self.read_blob(entity, blob)
    }

    /// The entity's blob, in a chunk if the system declares it; the caller copies it out right
    /// away.
    fn read_blob(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        if let Scope::Chunk { layouts, .. } = self {
            layouts.blob(blob, READ)?;
        }
        let e = Entity::from_bits(entity).ok_or(status::INVALID)?;
        let registry = self.reader()?;
        registry.blob(e, BlobId(blob)).ok_or(status::NOT_FOUND)
    }

    fn find_singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        let registry: &Registry = match self {
            Scope::Load { ctx, .. } => ctx.registry(),
            s => s.reader()?,
        };
        let e = registry.find_singleton(name).ok_or(status::NOT_FOUND)?;
        Ok(e.to_bits())
    }

    fn mark_changed(&mut self, row: u32) -> i32 {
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

    fn blob_set(&mut self, entity: u64, blob: u32, bytes: &[u8]) -> i32 {
        let Some(e) = Entity::from_bits(entity) else {
            return status::INVALID;
        };
        let known = self.lookup(
            |l| l.blob(blob, WRITE),
            |w, code| {
                if let Some(why) = code.loaded().boundary.blob_write_denied(w, BlobId(blob)) {
                    return Err((status::DENIED, format!("writes {why}")));
                }
                let name = w.blob_name(BlobId(blob));
                name.map(|_| ()).ok_or((status::NOT_FOUND, String::new()))
            },
        );
        match known {
            Ok(()) => self.push(Op::SetBlob(e, BlobId(blob), bytes.to_vec())),
            Err(s) => s,
        }
    }

    fn singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        if self.is_tooling() {
            return self.find_singleton(name);
        }
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        Ok(self.registry()?.singleton(name).to_bits())
    }

    fn symbol_intern(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = std::str::from_utf8(name).map_err(|_| status::INVALID)?;
        if self.is_tooling() {
            let registry = match self {
                Scope::Load { ctx, .. } => ctx.registry(),
                _ => self.reader()?,
            };
            return registry
                .symbol(name)
                .map(|symbol| symbol.0)
                .ok_or(status::NOT_FOUND);
        }
        Ok(self.registry()?.intern(name).0)
    }

    /// The symbol's name; the caller copies it out right away.
    fn symbol_name(&mut self, id: u32) -> Result<&[u8], i32> {
        let registry: &Registry = self.registry()?;
        let name = registry.symbol_name(Symbol(id)).ok_or(status::NOT_FOUND)?;
        Ok(name.as_bytes())
    }

    fn set_result(&mut self, json: &[u8]) -> i32 {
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

    /// Runs the query in `json` and calls the module's `run_chunk(system, ..)` per chunk.
    /// Returns the status for the module.
    fn query(&mut self, json: &[u8], system: u32) -> i32 {
        let Scope::Invoke {
            registry,
            ops,
            code,
            error,
            busy: busy @ false,
            ..
        } = self
        else {
            return status::WRONG_PHASE;
        };
        // SAFETY: the invoke owns the Registry; `busy` keeps host calls on this scope away from it.
        let registry = unsafe { &mut **registry };
        let Ok(desc) = parse(json).and_then(|v| parse_query(registry, &v)) else {
            return status::INVALID;
        };
        let written = desc.terms.iter().filter_map(|t| match *t {
            Access::Write(id) | Access::WriteMarked(id) => Some(id),
            _ => None,
        });
        if let Some(why) = written
            .clone()
            .find_map(|id| code.write_denied(registry, id))
        {
            *error = Some(format!("query writes {why}"));
            return status::DENIED;
        }
        let all = SystemDesc {
            query: desc.clone(),
            ..SystemDesc::new("", Stage::Update)
        };
        let mut layouts =
            SystemAccess::with(registry, &all, true, code.loaded().boundary.is_tooling());
        for (i, c) in layouts.components.iter_mut().enumerate() {
            if code.write_denied(registry, ComponentId(i as u32)).is_some() {
                c.1 &= !WRITE;
            }
        }
        if let Some(channel) = registry
            .blocked_event_channel()
            .and_then(|id| layouts.channels.get_mut(id.0 as usize))
        {
            channel.2 &= !WRITE;
        }
        let Ok(mut q) = registry.query_dynamic(desc) else {
            return status::INVALID;
        };
        *busy = true;
        let lib = &code.lib;
        let call = |h, c: &RawChunk| lib.run_chunk(system, h, c);
        let (chunk_ops, status) =
            serial_chunks(&mut q, registry, &layouts, false, code.apis(), call);
        *busy = false;
        ops.extend(chunk_ops);
        status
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
    layouts: SystemAccess,
    /// The chunks of a parallel system run on several threads.
    parallel: bool,
    /// It runs in the `fixed` stage, on the fixed clock.
    fixed: bool,
}

impl HotSystem {
    fn run(&mut self, registry: &mut Registry, query: &mut QueryState) {
        if self.code.faulted() {
            return;
        }
        let system = self.system;
        let layouts = &self.layouts;
        let apis = self.code.apis();
        let lib = &self.code.lib;
        let call = |h, c: &RawChunk| lib.run_chunk(system, h, c);
        let fixed = self.fixed;
        let (ops, s) = if self.parallel {
            native::parallel_chunks(query, registry, layouts, fixed, &self.terms, apis, call)
        } else {
            serial_chunks(query, registry, layouts, fixed, apis, call)
        };
        let done = match s {
            s if s < 0 => Err(format!("run_chunk of system {system} returned status {s}")),
            _ => apply(registry, ops),
        };
        if let Err(why) = done {
            self.code.fault(&why);
        }
    }
}

/// `(dt, step)`: `FixedTime`'s in the `fixed` stage, else `Time`'s delta and frame count.
pub fn clock(registry: &Registry, fixed: bool) -> (f64, u64) {
    let Some(core) = registry.find_singleton(luna_ecs::CORE) else {
        return (0.0, 0);
    };
    if fixed {
        let t = registry.get::<FixedTime>(core);
        t.map_or((0.0, 0), |t| (t.dt, t.step))
    } else {
        let t = registry.get::<Time>(core);
        t.map_or((0.0, 0), |t| (t.delta, t.frame))
    }
}

/// Serves a call of an API entry the module provides with id `api`: a `chunk` call reads the
/// Registry only; an exclusive call's deferred writes apply when it returns.
fn serve(code: &Arc<Code>, api: u32, call: &mut ApiCall) -> i32 {
    if code.faulted() {
        return status::FAILED;
    }
    let mut scope = match &mut call.registry {
        ApiRegistry::Chunk(w) => Scope::Read {
            registry: *w,
            apis: code.apis(),
            owned: code.loaded().boundary.owned(),
        },
        ApiRegistry::Exclusive(w) => Scope::Invoke {
            registry: &mut **w,
            code: code.clone(),
            ops: Vec::new(),
            result: None,
            error: None,
            busy: false,
        },
    };
    let (entry, input) = (call.entry, call.input);
    let output = &mut *call.output;
    let s = with_handle(&mut scope, |h| {
        code.lib.api_call(api, entry, h, input, output)
    });
    match s {
        status::PANIC => {
            code.fault("api_call panicked");
            status::PANIC
        }
        s if s < 0 => s,
        _ => match scope {
            // SAFETY: the call's exclusive Registry, borrowed by no one while the call returns.
            Scope::Invoke { registry, ops, .. } => match apply(unsafe { &mut *registry }, ops) {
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
        registry: &mut app.registry,
        code: code.clone(),
        ops: Vec::new(),
        result: None,
        error: None,
        busy: false,
    };
    let ran = with_handle(&mut scope, |h| {
        code.lib.invoke(capability, h, args.as_bytes())
    });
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
        status::PANIC => {
            code.fault("invoke panicked");
            Err(CapError::Panic(message(status::PANIC)))
        }
        s if s < 0 => Err(CapError::from_status(s, message(s))),
        _ => {
            apply(&mut app.registry, ops).map_err(CapError::Failed)?;
            match result {
                Some(json) => serde_json::from_str(&json).map_err(|e| {
                    CapError::Failed(format!("capability returned invalid JSON: {e}"))
                }),
                None => Ok(Value::Null),
            }
        }
    }
}
