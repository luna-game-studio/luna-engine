//! The raw functions: one per operation a script may ask of the host, with the host ABI's
//! names and statuses. They act on the scope of the call in progress (a load, a chunk, an
//! API entry, an invoke) and refuse everything outside one. Only the `luna` runtime calls them.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use luna_abi::status;
use luna_app::{
    Api, ApiDesc, ApiRegistry, App, Boundary, CapError, CapabilityDesc, InvokeRequest,
    InvokeResult, ModuleContext, READ, SystemAccess, WRITE,
};
use luna_ecs::{
    BlobId, ChannelId, Commands, Component, ComponentFlags, ComponentId, DeclaredAccess, EcsError,
    Entity, EventCursor, FixedTime, Hierarchy, Registry, Symbol, Time, Touched,
};
use luna_logic::{TAGS_BLOB, Tags};
use serde_json::{Value as Json, json};

use crate::host::Host;
use crate::library::Linked;
use crate::replica::Logged;

/// A failing raw call: its status and why.
pub(crate) type Fail = (i32, String);

fn invalid(why: impl Into<String>) -> Fail {
    (status::INVALID, why.into())
}

fn ecs(e: EcsError) -> Fail {
    cap(luna_app::CapError::from(e))
}

fn cap(e: CapError) -> Fail {
    (e.status(), e.message())
}

fn phase(what: &str) -> Fail {
    (
        status::WRONG_PHASE,
        format!("{what} is not valid in this call"),
    )
}

fn parse(json: &str) -> Result<Json, Fail> {
    serde_json::from_str(json).map_err(|e| invalid(format!("invalid JSON: {e}")))
}

pub(crate) fn entity(bits: f64) -> Result<Entity, Fail> {
    let valid = bits >= 0.0 && bits.fract() == 0.0 && bits < 9_007_199_254_740_992.0;
    valid
        .then(|| Entity::from_bits(bits as u64))
        .flatten()
        .ok_or_else(|| invalid(format!("{bits} is not an entity")))
}

/// What one call into a script module may touch.
pub(crate) enum Scope<'a, 'c> {
    Load {
        ctx: &'a mut ModuleContext<'c>,
        /// The components the module's registrations created, kept across reloads.
        owned: &'a mut Vec<ComponentId>,
        host: Arc<Host>,
        /// The tables `api.use` took, by handle.
        apis: Vec<Api>,
        /// The new layouts of components the module owns, while its parts declare their
        /// components (the Rust part's load and the TypeScript's top level): they migrate rows
        /// only once both parts declared alike; `None` after.
        pending: Option<Vec<luna_ecs::ComponentDesc>>,
    },
    Chunk {
        access: &'a SystemAccess,
        /// Read-only while the query hands out chunks; chunk reads never touch a component
        /// the query writes.
        registry: *const Registry,
        cmds: &'a mut Commands,
        /// The first access the declaration does not cover; the module faults for it.
        violation: Option<String>,
    },
    /// A `chunk` entry of a table the module provides: it reads only the components its module
    /// created, since the caller's chunks may be writing any other column.
    Read {
        registry: *const Registry,
        owned: &'a [ComponentId],
    },
    /// A trusted unload can submit cleanup calls to the App's dispatcher.
    Unload {
        registry: &'a Registry,
        requests: &'a mut Vec<(String, Json)>,
    },
    /// A replica's evaluation and load: each registration returns what the module's own load
    /// got for the same call in the same order and registers nothing; other calls read `registry`.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Replay {
        registry: *const Registry,
        log: &'a [Logged],
        /// The next registration of `log`.
        at: usize,
        /// The first registration that differs from the module's.
        differs: Option<String>,
    },
    /// A capability, with its App for `cx.invoke`, or an exclusive API entry, whose App is null.
    Invoke {
        registry: *mut Registry,
        app: *mut App,
        boundary: Option<&'a Boundary>,
        cmds: &'a mut Commands,
        /// Set for `script.eval`'s code.
        eval: Option<Eval>,
    },
}

/// The compiled body a registration's JSON names (`compiled`, the callback's key, and
/// `captures`, the values it captures), taken out of the JSON: its id and capture record, if
/// the module's library links it.
fn compiled(
    host: &Host,
    registry: &Registry,
    v: &mut Json,
) -> Result<Option<(u32, Vec<u8>)>, Fail> {
    let Some(o) = v.as_object_mut() else {
        return Ok(None);
    };
    let (key, captures) = (o.remove("compiled"), o.remove("captures"));
    let library = host.library.get();
    let found = key.as_ref().and_then(Json::as_str);
    let Some(f) = found.and_then(|k| library?.by_key(k, registry)) else {
        return Ok(None);
    };
    let captures = f.captures(&captures.unwrap_or_default()).map_err(invalid)?;
    Ok(Some((f.id, captures)))
}

/// An eval applies its commands at once and may take any table the App has.
pub(crate) struct Eval {
    /// The tables `luna.api` took, by handle.
    pub(crate) apis: Vec<Api>,
    /// A script module's test, run from Rust outside any frame: it may step the App.
    pub(crate) test: bool,
}

/// The state the raw functions share with the host: the scope of the call in progress, why
/// the last raw call failed, and what the module's load left for its later calls.
#[derive(Default)]
pub(crate) struct Shared {
    scope: AtomicPtr<()>,
    error: Mutex<String>,
    pub(crate) module: String,
    /// The capability areas granted to a sandboxed module.
    invoke: Option<Vec<String>>,
    /// The tables `api.use` took, by handle; set when its load succeeded.
    pub(crate) apis: OnceLock<Vec<Api>>,
    /// The registrations its load made, in order, which its replicas replay.
    pub(crate) log: Mutex<Vec<Logged>>,
    /// The module's host, for the library's checked entries and trampolines.
    pub(crate) host: OnceLock<Weak<Host>>,
    /// The capture records of the compiled helpers entered so far, by id.
    captures: Mutex<HashMap<u32, Vec<u8>>>,
    /// The module's cells, as the bits of their numbers: the captured variables its library's
    /// callbacks write, which this load (or this replica) has for itself.
    cells: OnceLock<Box<[AtomicU64]>>,
    /// The components the module's Rust part registered in this load, by id.
    pub(crate) rust: Mutex<Vec<u32>>,
    /// For a sandboxed module, the bytes the names it may still add to the Registry may take,
    /// shared with its replicas.
    names: Option<Arc<Mutex<NameBudget>>>,
    /// Whether the module may compile strings with a function constructor.
    pub(crate) strings: bool,
    /// The `luna.i18n` language the module's load saw, which its replicas' loads see.
    load_language: Mutex<Option<String>>,
}

impl Shared {
    /// The state of module `module`, which `sandboxed` limits to [`NAME_BYTES`] of names.
    pub(crate) fn new(
        module: &str,
        invoke: Option<Vec<String>>,
        sandboxed: bool,
        strings: bool,
    ) -> Shared {
        Shared {
            module: module.to_string(),
            invoke,
            strings,
            names: sandboxed.then(|| Arc::new(Mutex::new(NameBudget::new()))),
            ..Shared::default()
        }
    }

    /// The active language of `luna.i18n` in the Registry the call in progress reads; `en`
    /// without the module, or outside a call. A replica's load sees the language the module's
    /// own load saw, so the two make the same things.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn language(&self) -> String {
        let p = self.scope.load(Ordering::Acquire) as *mut Scope;
        let loaded = || self.load_language.lock().unwrap().clone();
        // SAFETY: as in `call`.
        match unsafe { p.as_mut() } {
            Some(Scope::Replay { registry, .. }) => loaded().unwrap_or_else(|| {
                // SAFETY: see `Scope::Chunk::registry`.
                luna_i18n::language(unsafe { &**registry })
            }),
            Some(scope @ Scope::Load { .. }) => {
                let language = luna_i18n::language(scope.reader());
                *self.load_language.lock().unwrap() = Some(language.clone());
                language
            }
            Some(scope) => luna_i18n::language(scope.reader()),
            None => "en".into(),
        }
    }

    /// Charges a blob name that will be registered by this call.
    fn blob_name(&self, sc: &mut Scope, name: &str) -> Result<(), Fail> {
        valid_name(name)?;
        if let Some(budget) = &self.names
            && matches!(sc, Scope::Load { .. } | Scope::Invoke { .. })
            && sc.reader().blob_id(name).is_none()
        {
            budget.lock().unwrap().take(luna_ecs::name_size(name))?;
        }
        Ok(())
    }

    /// Charges a symbol that the next operation interns immediately.
    fn intern_name(&self, sc: &mut Scope, name: &str) -> Result<(), Fail> {
        valid_name(name)?;
        if let Some(budget) = &self.names
            && matches!(sc, Scope::Load { .. } | Scope::Invoke { .. })
            && !sc.is_tooling()
        {
            let registry = sc.reader();
            NameReservation::new(budget, registry, name)?.commit(registry);
        }
        Ok(())
    }

    fn record_symbol(&self, sc: &mut Scope, name: &str) -> Result<f64, Fail> {
        valid_name(name)?;
        if let Some(symbol) = sc.reader().symbol(name) {
            return Ok(f64::from(symbol.0));
        }
        let what = "writing a symbol name";
        if let Some(symbol) = sc.cmds(what)?.pending_symbol(name) {
            return Ok(f64::from(symbol.0));
        }
        let before_intern = if let Some(budget) = &self.names {
            let reservation = NameReservation::new(budget, sc.reader(), name)?;
            Some(Box::new(move |registry: &Registry| reservation.commit(registry)) as Box<_>)
        } else {
            None
        };
        Ok(f64::from(
            sc.cmds(what)?.intern_when_applied(name, before_intern).0,
        ))
    }

    /// The state of a replica of the same module: the same module name, grants and tables.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn sibling(&self) -> Shared {
        let mut s = Shared::new(&self.module, self.invoke.clone(), false, self.strings);
        s.names.clone_from(&self.names);
        s.load_language = Mutex::new(self.load_language.lock().unwrap().clone());
        if let Some(apis) = self.apis.get() {
            let _ = s.apis.set(apis.clone());
        }
        s
    }

    /// The scope of the call in progress; null outside one.
    pub(crate) fn current(&self) -> *mut Scope<'static, 'static> {
        self.scope.load(Ordering::Acquire) as *mut Scope
    }

    /// The module's host and its library, while both are there.
    pub(crate) fn library(&self) -> Option<(Arc<Host>, Arc<Linked>)> {
        let host = self.host.get()?.upgrade()?;
        let library = host.library.get()?.clone();
        Some((host, library))
    }

    /// The module's cells, when its library linked.
    pub(crate) fn cells(&self) -> Option<&[AtomicU64]> {
        if self.cells.get().is_none() {
            let n = self.library()?.1.cells;
            let _ = self.cells.set((0..n).map(|_| AtomicU64::new(0)).collect());
        }
        self.cells.get().map(|c| &**c)
    }

    /// Runs `f` with `scope` as the call's scope.
    pub(crate) fn enter<R>(&self, scope: &mut Scope, f: impl FnOnce() -> R) -> R {
        let prev = self
            .scope
            .swap(scope as *mut Scope as *mut (), Ordering::AcqRel);
        let r = f();
        self.scope.store(prev, Ordering::Release);
        r
    }

    /// `f`'s value, or its status with the reason kept for `error()`.
    fn call<T>(&self, f: impl FnOnce(&mut Scope) -> Result<T, Fail>) -> Result<T, i32> {
        let p = self.scope.load(Ordering::Acquire) as *mut Scope;
        // SAFETY: a non-null scope belongs to the call in progress, which is waiting for the
        // script and so does not touch it meanwhile.
        let r = match unsafe { p.as_mut() } {
            Some(scope) => {
                let r = f(scope);
                scope.flush();
                r
            }
            None => Err(phase("a host call outside a load, chunk or capability")),
        };
        r.map_err(|(s, why)| {
            *self.error.lock().unwrap() = why;
            s
        })
    }

    /// A number for the runtime: the value, or a negative status.
    fn num(&self, f: impl FnOnce(&mut Scope) -> Result<f64, Fail>) -> f64 {
        self.call(f).unwrap_or_else(f64::from)
    }
}

impl Scope<'_, '_> {
    /// The Registry a call may read.
    pub(crate) fn reader(&mut self) -> &Registry {
        match self {
            Scope::Load { ctx, .. } => ctx.registry(),
            Scope::Unload { registry, .. } => registry,
            // SAFETY: see `Scope::Chunk::registry`; an API entry's Registry is shared the same way,
            // and an invoke owns the Registry.
            Scope::Chunk { registry, .. } | Scope::Read { registry, .. } => unsafe { &**registry },
            // SAFETY: a replica is made while its system holds the Registry, before any chunk runs.
            Scope::Replay { registry, .. } => unsafe { &**registry },
            Scope::Invoke { registry, .. } => unsafe { &**registry },
        }
    }

    /// The Registry of a load or an invoke, which may change it now.
    fn registry(&mut self, what: &str) -> Result<&mut Registry, Fail> {
        match self {
            Scope::Load { ctx, .. } => Ok(ctx.registry()),
            // SAFETY: the invoke owns the Registry while the script runs.
            Scope::Invoke { registry, .. } => Ok(unsafe { &mut **registry }),
            Scope::Chunk { .. }
            | Scope::Read { .. }
            | Scope::Replay { .. }
            | Scope::Unload { .. } => Err(phase(what)),
        }
    }

    fn is_tooling(&self) -> bool {
        match self {
            Scope::Load { ctx, .. } => ctx.manifest().tooling,
            Scope::Chunk { access, .. } => access.is_tooling(),
            Scope::Invoke { boundary, .. } => boundary.is_some_and(Boundary::is_tooling),
            Scope::Read { .. } | Scope::Replay { .. } | Scope::Unload { .. } => false,
        }
    }

    pub(crate) fn cmds(&mut self, what: &str) -> Result<&mut Commands, Fail> {
        if self.is_tooling() {
            return Err(self.deny((
                status::DENIED,
                format!("a tooling module can use {what} only through an invocation"),
            )));
        }
        self.command_buffer(what)
    }

    /// The command buffer after a send has checked its channel.
    fn command_buffer(&mut self, what: &str) -> Result<&mut Commands, Fail> {
        match self {
            Scope::Chunk { access, .. } if access.reads_all() => Err(phase(what)),
            Scope::Chunk { cmds, .. } | Scope::Invoke { cmds, .. } => Ok(cmds),
            Scope::Load { .. }
            | Scope::Read { .. }
            | Scope::Replay { .. }
            | Scope::Unload { .. } => Err(phase(what)),
        }
    }

    /// The size of component `id` if the call may write it.
    pub(crate) fn writable(&mut self, id: u32) -> Result<usize, Fail> {
        let name = |registry: &Registry| {
            let d = registry.component_desc(ComponentId(id));
            d.map_or(format!("component {id}"), |d| format!("`{}`", d.name))
        };
        match self {
            Scope::Chunk {
                access, registry, ..
            } => access.component(id, WRITE).map_err(|s| {
                // SAFETY: see `Scope::Chunk::registry`.
                let registry = unsafe { &**registry };
                (
                    s,
                    format!("the system does not declare writing {}", name(registry)),
                )
            }),
            Scope::Invoke {
                boundary, registry, ..
            } => {
                // SAFETY: the invoke owns the Registry while the script runs.
                let registry = unsafe { &**registry };
                let d = registry
                    .component_desc(ComponentId(id))
                    .ok_or_else(|| (status::NOT_FOUND, name(registry)))?;
                if let Some(boundary) = boundary {
                    if let Some(why) = boundary.write_denied(registry, ComponentId(id)) {
                        return Err((status::DENIED, format!("writes {why}")));
                    }
                } else if d.flags.contains(ComponentFlags::MANAGED) {
                    return Err(ecs(EcsError::ManagedWrite(d.name.clone())));
                }
                Ok(d.size as usize)
            }
            Scope::Load { .. }
            | Scope::Read { .. }
            | Scope::Replay { .. }
            | Scope::Unload { .. } => Err(phase("a command")),
        }
    }

    /// Applies an eval's commands now.
    fn flush(&mut self) {
        if let Scope::Invoke {
            registry,
            cmds,
            eval: Some(_),
            ..
        } = self
            && !cmds.is_empty()
        {
            // SAFETY: the invoke owns the Registry while the script runs.
            let registry = unsafe { &mut **registry };
            std::mem::replace(&mut **cmds, registry.commands()).apply(registry);
        }
    }

    /// Records a chunk's access outside its declaration, which faults the module.
    fn deny(&mut self, fail: Fail) -> Fail {
        if let Scope::Chunk { violation, .. } = self
            && fail.0 == status::DENIED
            && violation.is_none()
        {
            *violation = Some(fail.1.clone());
        }
        fail
    }

    pub(crate) fn register_component(&mut self, json: &str) -> Result<f64, Fail> {
        let Scope::Load {
            ctx,
            owned,
            host,
            pending,
            ..
        } = self
        else {
            return Err(phase("component()"));
        };
        let d = luna_app::reflect::parse_descriptor(&parse(json)?).map_err(|e| invalid(e.0))?;
        let tooling = ctx.manifest().tooling;
        let registry = ctx.registry();
        let existing = registry.component_id_by_name(&d.name);
        // A component the Rust part registered is the TypeScript's too when its layout is:
        // the one it registered, which may not have migrated the rows yet.
        if let Some(id) = existing.filter(|id| host.shared.rust.lock().unwrap().contains(&id.0)) {
            let waiting = pending.iter().flatten().find(|p| p.name == d.name);
            let have = waiting
                .or_else(|| registry.component_desc(id))
                .map(luna_app::reflect::describe);
            let want = luna_app::reflect::describe(&d);
            if have.as_ref().map(crate::library::layout) != Some(crate::library::layout(&want)) {
                let why = format!(
                    "component `{}` is declared by the module's Rust part and by its script \
                     part with different layouts",
                    d.name
                );
                return Err((status::CONFLICT, why));
            }
            return Ok(f64::from(id.0));
        }
        let migrate = existing.filter(|id| !tooling && owned.contains(id));
        let id = match (migrate, pending) {
            // The module's own component migrates its rows by field name to a new layout, once
            // both parts declared theirs.
            (Some(id), Some(pending)) => {
                pending.retain(|p| p.name != d.name);
                let same = registry
                    .component_desc(id)
                    .is_some_and(|c| c.same_layout(&d));
                if !same {
                    pending.push(d);
                }
                Ok(id)
            }
            (Some(_), None) => registry.migrate_component(d),
            _ => registry.register_dynamic(d),
        }
        .map_err(ecs)?;
        if existing.is_none() {
            owned.push(id);
        }
        Ok(f64::from(id.0))
    }

    /// Both parts declared their components: the rows of those with a new layout migrate.
    pub(crate) fn migrate_declared(&mut self) -> Result<(), Fail> {
        let Scope::Load { ctx, pending, .. } = self else {
            return Ok(());
        };
        for d in pending.take().unwrap_or_default() {
            ctx.registry().migrate_component(d).map_err(ecs)?;
        }
        Ok(())
    }

    pub(crate) fn register_channel(&mut self, json: &str) -> Result<f64, Fail> {
        let Scope::Load { ctx, .. } = self else {
            return Err(phase("channel()"));
        };
        let d = luna_app::reflect::parse_channel(&parse(json)?).map_err(|e| invalid(e.0))?;
        let id = ctx.registry().register_channel(d).map_err(ecs)?;
        Ok(f64::from(id.0))
    }

    pub(crate) fn blob_id(&mut self, name: &str) -> Result<f64, Fail> {
        if matches!(self, Scope::Chunk { .. } | Scope::Read { .. })
            || (self.is_tooling() && !matches!(self, Scope::Load { .. }))
        {
            let id = self.reader().blob_id(name);
            let id = id.ok_or_else(|| (status::NOT_FOUND, format!("no blob named `{name}`")))?;
            return Ok(f64::from(id.0));
        }
        Ok(f64::from(self.registry("blob()")?.register_blob(name).0))
    }

    pub(crate) fn singleton(&mut self, name: &str) -> Result<f64, Fail> {
        let e = if self.is_tooling() || matches!(self, Scope::Chunk { .. } | Scope::Read { .. }) {
            self.reader()
                .find_singleton(name)
                .ok_or_else(|| (status::NOT_FOUND, format!("no singleton named `{name}`")))?
        } else {
            self.registry("singleton()")?.singleton(name)
        };
        Ok(e.to_bits() as f64)
    }

    pub(crate) fn symbol_intern(&mut self, name: &str) -> Result<f64, Fail> {
        if self.is_tooling() {
            let symbol = self
                .reader()
                .symbol(name)
                .ok_or_else(|| (status::NOT_FOUND, format!("no symbol named `{name}`")))?;
            return Ok(f64::from(symbol.0));
        }
        Ok(f64::from(self.registry("symbol()")?.intern(name).0))
    }

    fn symbol_name(&mut self, id: u32) -> Result<String, Fail> {
        let name = self.reader().symbol_name(Symbol(id));
        let name = name.ok_or_else(|| (status::NOT_FOUND, format!("no symbol {id}")))?;
        Ok(name.to_string())
    }

    fn register_system(&mut self, json: &str, index: u32) -> Result<f64, Fail> {
        self.system(json, index, None)
    }

    /// Registers the system the Rust part of a module crate of Rust and TypeScript describes
    /// in `json`: its chunks go to the library's `run_chunk` with id `system`.
    pub(crate) fn register_rust_system(&mut self, json: &str, system: u32) -> Result<f64, Fail> {
        // No script function has the index: the system runs only from the library.
        self.system(json, u32::MAX, Some((system, Vec::new())))
    }

    /// A system of the script's `index`, or of the Rust part when `rust` gives its id.
    fn system(
        &mut self,
        json: &str,
        index: u32,
        rust: Option<(u32, Vec<u8>)>,
    ) -> Result<f64, Fail> {
        let Scope::Load {
            ctx, owned, host, ..
        } = self
        else {
            return Err(phase("system()"));
        };
        let mut v = parse(json)?;
        let mut desc = luna_app::parse_system(ctx.registry(), &v).map_err(invalid)?;
        if desc.reads_all
            && (desc.query != luna_ecs::QueryDesc::default()
                || !desc.writes.is_empty()
                || !desc.blob_writes.is_empty()
                || !desc.sends.is_empty()
                || desc.parallel
                || rust.is_some())
        {
            return Err(invalid(
                "readsAll systems have no query, writes, sends or parallel chunks",
            ));
        }
        let compiled = match rust {
            Some(r) => Some(r),
            None if desc.reads_all => None,
            None => compiled(host, ctx.registry(), &mut v)?,
        };
        if host.shared.invoke.is_none()
            && !desc.parallel
            && index != u32::MAX
            && let Some(ch) = ctx.registry().channel_id(InvokeRequest::NAME)
            && !desc.sends.contains(&ch)
        {
            // Trusted system callbacks can queue an invocation through their command buffer.
            desc.sends.push(ch);
        }
        ctx.check_declaration(&desc, owned)
            .map_err(|e| (status::DENIED, e.to_string()))?;
        // The chunk's `dt` and `step` come from the clocks on the `luna.core` singleton.
        let registry = ctx.registry();
        if let (Some(tags), Some(blob)) =
            (registry.component_id::<Tags>(), registry.blob_id(TAGS_BLOB))
        {
            for (id, mode) in DeclaredAccess::of(&desc).components {
                if id == tags {
                    let blobs = if mode == Touched::Read {
                        &mut desc.blob_reads
                    } else {
                        &mut desc.blob_writes
                    };
                    if !blobs.contains(&blob) {
                        blobs.push(blob);
                    }
                }
            }
        }
        let clocks = [
            registry.component_id::<Time>(),
            registry.component_id::<FixedTime>(),
        ];
        desc.reads.extend(clocks.into_iter().flatten());
        let access = ctx.system_access(&desc);
        let registry = ctx.registry();
        let mut system =
            crate::host::ScriptSystem::new(host.clone(), index, registry, &desc, access);
        system.compiled = compiled;
        ctx.system(desc, move |w, q: &mut luna_ecs::QueryState| {
            system.run(w, q)
        })
        .map_err(|e| cap(e.into()))?;
        Ok(0.0)
    }

    fn register_capability(&mut self, json: &str, index: u32) -> Result<f64, Fail> {
        let Scope::Load { ctx, host, .. } = self else {
            return Err(phase("capability()"));
        };
        let mut v = parse(json)?;
        let compiled = compiled(host, ctx.registry(), &mut v)?;
        let desc = CapabilityDesc::from_json(&v).map_err(invalid)?;
        let host = host.clone();
        ctx.capability(desc, move |app, args| {
            host.invoke(index, compiled.as_ref(), app, args)
        })
        .map_err(|e| cap(e.into()))?;
        Ok(0.0)
    }

    /// Registers the capability the Rust part of a module crate of Rust and TypeScript
    /// describes in `json`: its calls go to the library's `invoke` with id `capability`.
    pub(crate) fn register_rust_capability(
        &mut self,
        json: &str,
        capability: u32,
    ) -> Result<f64, Fail> {
        let Scope::Load { ctx, host, .. } = self else {
            return Err(phase("capability()"));
        };
        let desc = CapabilityDesc::from_json(&parse(json)?).map_err(invalid)?;
        let host = host.clone();
        ctx.capability(desc, move |app, args| {
            host.invoke_rust(capability, app, args)
        })
        .map_err(|e| cap(e.into()))?;
        Ok(0.0)
    }

    /// Provides the table `json` describes for the Rust part of a module crate of Rust and
    /// TypeScript: its calls go to the library's `api_call` with id `api`.
    pub(crate) fn provide_rust_api(&mut self, json: &str, api: u32) -> Result<f64, Fail> {
        let Scope::Load { ctx, host, .. } = self else {
            return Err(phase("api.provide()"));
        };
        let desc = ApiDesc::parse(json).map_err(invalid)?;
        let host = host.clone();
        ctx.provide(desc, move |call| host.serve_rust(api, call))
            .map_err(|e| cap(e.into()))?;
        Ok(0.0)
    }

    /// Provides the table `json` describes, as the runtime builds it from the module's `api()`
    /// declaration; calls of its entries go to the runtime's table `index`, or to the library
    /// for the entries `tags` names (JSON, by entry: `{compiled, captures}`) that it links.
    /// Returns the description in JSON.
    fn provide_api(&mut self, json: &str, index: u32, tags: &str) -> Result<String, Fail> {
        let Scope::Load { ctx, host, .. } = self else {
            return Err(phase("api.provide()"));
        };
        let described = ApiDesc::parse(json).map_err(invalid)?;
        let description = described.description().clone();
        let mut tags: Json = serde_json::from_str(tags).unwrap_or_default();
        let entries = description["functions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut linked = Vec::new();
        for f in &entries {
            let tag = f["name"].as_str().and_then(|n| tags.get_mut(n));
            let key = tag.as_ref().and_then(|t| t["compiled"].as_str());
            let library = host.library.get();
            let differs = key.and_then(|k| library?.api_error(k, &description, f));
            linked.push(match tag {
                Some(tag) if differs.is_none() => compiled(host, ctx.registry(), tag)?,
                _ => None,
            });
        }
        let host = host.clone();
        ctx.provide(described, move |call| host.serve(index, &linked, call))
            .map_err(|e| cap(e.into()))?;
        Ok(description.to_string())
    }

    /// A handle to table `name`, which the manifest's `uses` lists (an eval takes any table an
    /// enabled module provides), and its description, as `{handle, description}`.
    fn use_api(&mut self, name: &str) -> Result<String, Fail> {
        let (api, apis) = match self {
            Scope::Load { ctx, apis, .. } => {
                let api = ctx.api(name).map_err(|e| match e {
                    luna_app::ModuleError::MissingApi { .. } => (status::NOT_FOUND, e.to_string()),
                    e => cap(e.into()),
                })?;
                (api, apis)
            }
            Scope::Invoke {
                app,
                eval: Some(eval),
                ..
            } => {
                // SAFETY: an eval's App, which its call holds exclusively.
                let app = unsafe { &**app };
                let api = app.api(name).ok_or_else(|| {
                    let why = format!("no enabled module provides the API table `{name}`");
                    (status::NOT_FOUND, why)
                })?;
                (api, &mut eval.apis)
            }
            _ => return Err(phase("api.use()")),
        };
        let r = json!({ "handle": apis.len(), "description": api.description() });
        apis.push(api);
        Ok(r.to_string())
    }

    /// Calls entry `entry` of used table `api`: with the chunk's shared Registry from a chunk or a
    /// `chunk` entry, with the exclusive Registry from a capability or an exclusive entry.
    pub(crate) fn api_call(
        &mut self,
        apis: &[Api],
        api: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<f64, Fail> {
        let tooling = self.is_tooling();
        let taken;
        let apis = match self {
            Scope::Invoke { eval: Some(e), .. } => {
                taken = e.apis.clone();
                &taken[..]
            }
            _ => apis,
        };
        let api = apis
            .get(api as usize)
            .ok_or_else(|| (status::NOT_FOUND, format!("no API handle {api}")))?;
        let registry = match self {
            // SAFETY: see `Scope::Chunk::registry`.
            Scope::Chunk { registry, .. } | Scope::Read { registry, .. } => {
                ApiRegistry::Chunk(unsafe { &**registry })
            }
            // SAFETY: the invoke owns the Registry while the script runs.
            Scope::Invoke { registry, .. } => ApiRegistry::Exclusive(unsafe { &mut **registry }),
            Scope::Load { .. } | Scope::Replay { .. } | Scope::Unload { .. } => {
                return Err(phase("an API call during load or unload"));
            }
        };
        let registry = if tooling {
            ApiRegistry::Chunk(registry.read())
        } else {
            registry
        };
        let s = api.call_raw(entry, registry, input, output);
        if s >= 0 {
            return Ok(0.0);
        }
        let name = &api.description()["functions"][entry as usize]["name"];
        let name = format!("`{}.{}`", api.name(), name.as_str().unwrap_or("?"));
        let why = match s {
            status::WRONG_PHASE => format!(
                "{name} is an exclusive entry: call it from a capability or an exclusive API \
                 entry, not from a chunk"
            ),
            s => {
                let code = status::ALL.iter().find(|(c, _)| *c == s);
                format!("{name} returned {}", code.map_or("FAILED", |(_, n)| n))
            }
        };
        Err((s, why))
    }

    fn invocation_origin(&self) -> Option<&str> {
        let Scope::Invoke { app, .. } = self else {
            return None;
        };
        // SAFETY: the outer invocation holds the App until the scope returns.
        unsafe { app.as_ref() }.and_then(App::invocation_origin)
    }

    /// Runs capability `id` with `args` now and returns its JSON result.
    fn invoke(&mut self, areas: Option<&[String]>, id: &str, args: &str) -> Result<String, Fail> {
        let Scope::Invoke { app, .. } = self else {
            return Err(phase("cx.invoke()"));
        };
        // SAFETY: a capability's App, which the script's call holds exclusively; the Registry
        // pointer of this scope stays valid through the nested invocation.
        let app = unsafe { app.as_mut() }.ok_or_else(|| phase("cx.invoke() in an API entry"))?;
        let args = parse(args)?;
        let response = match app.invoke_from_script(id, args, areas) {
            Ok(value) => json!({ "value": value }),
            Err(CapError::InvocationRefused(error)) => {
                json!({ "refused": { "status": error.status(), "message": error.message() } })
            }
            Err(error) => return Err(cap(error)),
        };
        Ok(response.to_string())
    }

    /// Runs `n` frames of a test's App, or with `fixed` `n` fixed steps.
    fn step(&mut self, fixed: bool, n: u32) -> Result<f64, Fail> {
        let Scope::Invoke {
            app,
            cmds,
            eval: Some(Eval { test: true, .. }),
            ..
        } = self
        else {
            return Err((
                status::WRONG_PHASE,
                "only a script module's test steps the App (t.update, t.fixed)".into(),
            ));
        };
        // SAFETY: a test's App, which its call holds exclusively; the test's commands applied
        // when they were made, so its buffer holds none.
        let app = unsafe { &mut **app };
        if fixed {
            app.run_fixed(n.into());
        } else {
            for _ in 0..n {
                app.update();
            }
        }
        **cmds = app.registry.commands();
        Ok(0.0)
    }

    fn readable(&mut self, id: ComponentId) -> Result<(), Fail> {
        match self {
            Scope::Chunk { access, .. } if !access.reads_all() => {
                access.component(id.0, READ).map_err(|s| {
                    let fail = (
                        s,
                        format!("the system does not declare reading component {}", id.0),
                    );
                    self.deny(fail)
                })?;
            }
            Scope::Read { owned, .. } if !owned.contains(&id) => {
                return Err((
                    status::DENIED,
                    format!(
                        "a chunk API entry reads only components its module created, not \
                         component {}",
                        id.0
                    ),
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// Copies entity `e`'s component `id` into `out`, the runtime's record of its layout.
    pub(crate) fn read_component(&mut self, e: f64, id: u32, out: &mut [u8]) -> Result<f64, Fail> {
        let e = entity(e)?;
        let id = ComponentId(id);
        self.readable(id)?;
        let registry = self.reader();
        let size = registry
            .component_desc(id)
            .ok_or_else(|| (status::NOT_FOUND, format!("no component {}", id.0)))?
            .size as usize;
        let p = registry.get_raw(e, id).ok_or_else(|| {
            let why = format!("entity {} has no component {}", e.to_bits(), id.0);
            (status::NOT_FOUND, why)
        })?;
        if out.len() != size {
            let n = out.len();
            return Err(invalid(format!(
                "get: a record of {n} bytes for a component of {size}"
            )));
        }
        // SAFETY: the entity has the component, whose row holds `size` bytes.
        out.copy_from_slice(unsafe { std::slice::from_raw_parts(p, size) });
        Ok(0.0)
    }

    pub(crate) fn has_tag(&mut self, e: f64, name: &str) -> Result<f64, Fail> {
        let e = entity(e)?;
        let Some(id) = self.reader().component_id::<Tags>() else {
            return Ok(0.0);
        };
        self.readable(id)?;
        let registry = self.reader();
        Ok(f64::from(u8::from(
            registry
                .symbol(name)
                .is_some_and(|tag| luna_logic::has_tag(registry, e, tag)),
        )))
    }

    fn hierarchy(&mut self) -> Result<&Registry, Fail> {
        let id = self.reader().component_id::<Hierarchy>().unwrap();
        self.readable(id)?;
        Ok(self.reader())
    }

    /// The events of `channel` from `since` on, or from the last exact restore.
    pub(crate) fn read_events(&mut self, channel: u32, since: Option<f64>) -> Result<Events, Fail> {
        if let Scope::Chunk { access, .. } = self
            && !access.reads_all()
        {
            let r = access.channel(channel, READ).map_err(|s| {
                (
                    s,
                    format!("the system does not declare reading events of channel {channel}"),
                )
            });
            self.checked(r)?;
        }
        if let Some(since) = since
            && !(since >= 0.0 && since.fract() == 0.0)
        {
            return Err(invalid(format!("{since} is not an event cursor")));
        }
        let registry = self.reader();
        let ch = ChannelId(channel);
        let size = registry
            .channel_desc(ch)
            .ok_or_else(|| (status::NOT_FOUND, format!("no channel {channel}")))?
            .record
            .size;
        let mut cursor = match since {
            Some(since) => EventCursor {
                channel: ch,
                next: since as u64,
            },
            None => registry.restored_channel_cursor(ch),
        };
        let events = match registry.read_events(&mut cursor) {
            Ok(events) => events,
            // The cursor moved to the oldest event kept; the script sees the gap in `seq`.
            Err(_) => registry
                .read_events(&mut cursor)
                .expect("the cursor is at the oldest event"),
        };
        let n = events.len();
        let mut out = Events {
            size,
            headers: Vec::with_capacity(24 * n),
            records: Vec::with_capacity(n * size as usize),
            offsets: Vec::with_capacity(4 * (n + 1)),
            ..Events::default()
        };
        out.offsets.extend(0u32.to_ne_bytes());
        for e in events {
            let resimulating = f64::from(u8::from(e.resimulating));
            for h in [e.seq as f64, e.step as f64, resimulating] {
                out.headers.extend(h.to_ne_bytes());
            }
            out.records.extend_from_slice(e.record);
            if !e.payload.is_empty() {
                out.payloads.extend_from_slice(e.payload);
            }
            out.offsets
                .extend((out.payloads.len() as u32).to_ne_bytes());
        }
        out.next = cursor.next as f64;
        Ok(out)
    }

    /// A copy of entity `e`'s blob, if the call may read it.
    pub(crate) fn read_blob(&mut self, e: f64, blob: u32) -> Result<Vec<u8>, Fail> {
        let e = entity(e)?;
        if let Scope::Chunk { access, .. } = self
            && !access.reads_all()
        {
            let r = access.blob(blob, READ).map_err(|s| {
                (
                    s,
                    format!("the system does not declare reading blob {blob}"),
                )
            });
            self.checked(r)?;
        }
        let registry = self.reader();
        registry
            .blob_name(BlobId(blob))
            .ok_or_else(|| (status::NOT_FOUND, format!("no blob {blob}")))?;
        let b = registry.blob(e, BlobId(blob));
        let b = b.ok_or_else(|| (status::NOT_FOUND, format!("entity has no blob {blob}")))?;
        Ok(b.to_vec())
    }

    fn checked<T>(&mut self, r: Result<T, Fail>) -> Result<T, Fail> {
        r.map_err(|f| self.deny(f))
    }

    pub(crate) fn spawn(&mut self, ids: &[u32], bytes: &[u8]) -> Result<f64, Fail> {
        let mut parts = Vec::with_capacity(ids.len());
        let mut at = 0;
        for &id in ids {
            let size = self.writable(id);
            let size = self.checked(size)?;
            let b = bytes
                .get(at..at + size)
                .ok_or_else(|| invalid("spawn: fewer bytes than the components need"))?;
            parts.push((ComponentId(id), b));
            at += size;
        }
        let cmds = self.cmds("spawn")?;
        let e = cmds.spawn_empty();
        cmds.insert_raw(e, &parts);
        Ok(e.to_bits() as f64)
    }

    /// The entities that have every component of `ids`, as entity bits.
    fn query(&mut self, ids: &[u32]) -> Result<Vec<f64>, Fail> {
        let registry = self.read_all_registry("registry.query()")?;
        let with = ids.iter().map(|&id| ComponentId(id)).collect();
        let rows = registry.entities_with(with).map_err(ecs)?;
        Ok(rows.map(|e| e.to_bits() as f64).collect())
    }

    fn read_all_registry(&mut self, what: &str) -> Result<&Registry, Fail> {
        match self {
            Scope::Chunk { access, .. } if access.reads_all() => Ok(self.reader()),
            Scope::Invoke { eval: Some(_), .. } => Ok(self.reader()),
            _ => Err(phase(what)),
        }
    }

    fn components(&mut self, e: f64) -> Result<String, Fail> {
        let e = entity(e)?;
        let registry = self.read_all_registry("registry.components()")?;
        let names: Vec<_> = registry
            .component_ids(e)
            .iter()
            .filter_map(|&id| registry.component_desc(id).map(|d| &d.name))
            .collect();
        Ok(json!(names).to_string())
    }

    fn describe_handle(&mut self, name: &str, channel: bool) -> Result<String, Fail> {
        let registry = if channel {
            self.reader()
        } else {
            self.read_all_registry("registry.handle()")?
        };
        let found = if channel {
            registry
                .channel_id(name)
                .and_then(|id| registry.channel_desc(id).map(|d| (id.0, &d.record)))
        } else {
            registry
                .component_id_by_name(name)
                .and_then(|id| registry.component_desc(id).map(|d| (id.0, d)))
        };
        let (id, desc) = found.ok_or_else(|| {
            let kind = if channel { "channel" } else { "component" };
            (status::NOT_FOUND, format!("no {kind} named `{name}`"))
        })?;
        Ok(json!([id, luna_app::reflect::describe(desc)]).to_string())
    }

    pub(crate) fn insert(&mut self, e: f64, id: u32, bytes: &[u8]) -> Result<f64, Fail> {
        let e = entity(e)?;
        let size = self.writable(id);
        if self.checked(size)? != bytes.len() {
            return Err(invalid("insert: the bytes are not the component's size"));
        }
        self.cmds("insert")?
            .insert_raw(e, &[(ComponentId(id), bytes)]);
        Ok(0.0)
    }

    pub(crate) fn set(
        &mut self,
        e: f64,
        id: u32,
        fields: &[u32],
        bytes: &[u8],
    ) -> Result<f64, Fail> {
        let e = entity(e)?;
        let size = self.writable(id);
        if self.checked(size)? != bytes.len() {
            return Err(invalid("set: the bytes are not the component's size"));
        }
        let immediate = matches!(self, Scope::Invoke { eval: Some(_), .. });
        let id = ComponentId(id);
        let registry = self.reader();
        let desc = registry.component_desc(id).unwrap();
        if fields.iter().any(|&i| i as usize >= desc.fields.len()) {
            return Err(invalid("set: a field is outside the component"));
        }
        if immediate && registry.get_raw(e, id).is_none() {
            return Err((
                status::NOT_FOUND,
                format!("entity {} has no component {}", e.to_bits(), desc.name),
            ));
        }
        self.cmds("set")?.set_raw(e, id, bytes, fields);
        Ok(0.0)
    }

    pub(crate) fn remove(&mut self, e: f64, id: u32) -> Result<f64, Fail> {
        let e = entity(e)?;
        let size = self.writable(id);
        self.checked(size)?;
        self.cmds("remove")?.remove_raw(e, ComponentId(id));
        Ok(0.0)
    }

    pub(crate) fn set_blob(&mut self, e: f64, blob: u32, bytes: &[u8]) -> Result<f64, Fail> {
        let e = entity(e)?;
        let known = match self {
            Scope::Chunk { access, .. } => access.blob(blob, WRITE).map_err(|s| {
                (
                    s,
                    format!("the system does not declare writing blob {blob}"),
                )
            }),
            _ => match self.reader().blob_name(BlobId(blob)) {
                Some(_) => Ok(()),
                None => Err((status::NOT_FOUND, format!("no blob {blob}"))),
            },
        };
        self.checked(known)?;
        self.cmds("setBlob")?.set_blob(e, BlobId(blob), bytes);
        Ok(0.0)
    }

    pub(crate) fn events_send(
        &mut self,
        channel: u32,
        record: &[u8],
        payload: &[u8],
    ) -> Result<f64, Fail> {
        let ch = ChannelId(channel);
        let bounds = match self {
            Scope::Chunk { access, .. } => access.channel(channel, WRITE).map_err(|s| {
                (
                    s,
                    format!("the system does not declare sending to channel {channel}"),
                )
            }),
            Scope::Invoke {
                boundary, registry, ..
            } => {
                // SAFETY: the invoke owns the Registry while the script runs.
                let registry = unsafe { &**registry };
                let d = registry
                    .channel_desc(ch)
                    .ok_or_else(|| (status::NOT_FOUND, format!("no channel {channel}")))?;
                match boundary.and_then(|b| b.send_denied(registry, ch)) {
                    Some(why) => Err((status::DENIED, format!("sends to {why}"))),
                    None => Ok((d.record.size, d.payload_bytes)),
                }
            }
            Scope::Load { .. }
            | Scope::Read { .. }
            | Scope::Replay { .. }
            | Scope::Unload { .. } => Err(phase("send")),
        };
        let (size, max) = self.checked(bounds)?;
        if size as usize != record.len() || payload.len() > max as usize {
            return Err(invalid(format!(
                "send: a record of {size} bytes and at most {max} payload bytes"
            )));
        }
        self.command_buffer("send")?.send_event(ch, record, payload);
        Ok(0.0)
    }

    fn queue_invoke(
        &mut self,
        payload: &str,
        sandboxed: bool,
        module: &str,
    ) -> Result<String, Fail> {
        if let Scope::Unload { registry, requests } = self {
            if sandboxed || registry.blocked_event_channel().is_some() {
                return Err((
                    status::DENIED,
                    "an unload invocation requires a trusted caller".into(),
                ));
            }
            let request = parse(payload)?;
            let id = request["id"]
                .as_str()
                .ok_or_else(|| invalid("cx.invoke() needs a capability id"))?;
            requests.push((id.to_owned(), request["args"].clone()));
            return Ok("0".into());
        }
        let Scope::Chunk { access, .. } = self else {
            return Err(phase("cx.invoke()"));
        };
        let access = *access;
        if access.parallel() {
            return Err(phase("cx.invoke() in a parallel system"));
        }
        let registry = self.reader();
        let ch = registry.channel_id(InvokeRequest::NAME).ok_or_else(|| {
            (
                status::NOT_FOUND,
                "the invoke request channel is missing".into(),
            )
        })?;
        if sandboxed || registry.blocked_event_channel() == Some(ch) {
            return Err(self.deny((
                status::DENIED,
                format!("`{}` is reserved for trusted callers", InvokeRequest::NAME),
            )));
        }
        let (_, max) = access
            .channel(ch.0, WRITE)
            .map_err(|code| (code, "this system cannot queue invocations".into()))?;
        let request = parse(payload)?;
        let payload = json!({
            "id": request["id"],
            "args": request["args"],
            "origin": module,
        })
        .to_string();
        if payload.len() > max as usize {
            return Err((
                status::LIMIT,
                format!("invoke arguments exceed {max} bytes"),
            ));
        }
        let tag = luna_app::next_invoke_tag(registry).map_err(cap)?;
        let Scope::Chunk { cmds, .. } = self else {
            unreachable!();
        };
        cmds.send_event(ch, &tag.to_ne_bytes(), payload.as_bytes());
        Ok(tag.to_string())
    }

    /// Sends the first `count` records of `records`, back to back, to `channel` without payload.
    fn send_events(&mut self, channel: u32, records: &[u8], count: f64) -> Result<f64, Fail> {
        let size = self.reader().channel_desc(ChannelId(channel));
        let size = size.ok_or_else(|| (status::NOT_FOUND, format!("no channel {channel}")))?;
        let size = size.record.size as usize;
        let n = count as usize;
        let records = records.get(..n * size).ok_or_else(|| {
            invalid(format!(
                "send: {count} records of {size} bytes in {} bytes",
                records.len()
            ))
        })?;
        if n == 0 {
            return Ok(0.0);
        }
        // The first send checks the declaration and the record's size for all of them.
        self.events_send(channel, &records[..size], &[])?;
        let cmds = self.command_buffer("send")?;
        for r in 1..n {
            cmds.send_event(ChannelId(channel), &records[r * size..(r + 1) * size], &[]);
        }
        Ok(0.0)
    }
}

/// Events read for a script: per event `seq`, `step` and `resimulating` as three numbers, the
/// records back to back, and the payloads back to back with their start offsets (one more than
/// events).
#[derive(Clone, Default)]
pub(crate) struct Events {
    pub(crate) size: u32,
    pub(crate) next: f64,
    /// Three `f64`s per event, as bytes.
    pub(crate) headers: Vec<u8>,
    pub(crate) records: Vec<u8>,
    pub(crate) payloads: Vec<u8>,
    /// `u32`s, as bytes.
    pub(crate) offsets: Vec<u8>,
}

/// How the runtime passes an argument of a raw function.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    /// A number.
    Num,
    /// A string.
    Text,
    /// An `ArrayBuffer`, read or written in place during the call.
    Bytes,
    /// An array of numbers.
    Ids,
}

/// An argument as the engine read it.
pub(crate) enum Arg<'a> {
    Num(f64),
    Text(String),
    Bytes(Buf<'a>),
    Ids(Vec<u32>),
}

/// An `ArrayBuffer`'s bytes during a raw call. A pointer, not a slice: a raw function that
/// runs the module's JavaScript (a compiled call's trampoline) lets it pass the same buffer to
/// a nested raw call, so a slice of it lives only while no JavaScript runs.
pub(crate) struct Buf<'a> {
    at: *mut u8,
    len: usize,
    buffer: PhantomData<&'a mut [u8]>,
}

impl Buf<'_> {
    /// # Safety
    ///
    /// `at` addresses `len` bytes that stay allocated for the buffer's lifetime, and that
    /// nothing else reads or writes while a slice from [`Buf::get`] or [`Buf::get_mut`] lives.
    pub(crate) unsafe fn new(at: *mut u8, len: usize) -> Self {
        Buf {
            at,
            len,
            buffer: PhantomData,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn get(&self) -> &[u8] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: as `new` was promised.
        unsafe { std::slice::from_raw_parts(self.at, self.len) }
    }

    fn get_mut(&mut self) -> &mut [u8] {
        if self.len == 0 {
            return &mut [];
        }
        // SAFETY: as `new` was promised.
        unsafe { std::slice::from_raw_parts_mut(self.at, self.len) }
    }
}

impl<'a> From<&'a mut [u8]> for Buf<'a> {
    fn from(b: &'a mut [u8]) -> Self {
        // SAFETY: the bytes are borrowed exclusively for the buffer's lifetime.
        unsafe { Buf::new(b.as_mut_ptr(), b.len()) }
    }
}

impl Arg<'_> {
    fn num(&self) -> f64 {
        match self {
            Arg::Num(n) => *n,
            _ => f64::NAN,
        }
    }

    fn u32(&self) -> u32 {
        self.num() as u32
    }

    fn text(&self) -> &str {
        match self {
            Arg::Text(s) => s,
            _ => "",
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Arg::Bytes(b) => b.get(),
            _ => &[],
        }
    }
}

impl Scope<'_, '_> {
    /// Message `key` in the active language with the arguments of JSON object `args`: numbers,
    /// strings, `{"key": id}`, and `{"#number": "NaN"}` for a number JSON cannot hold (`NaN`,
    /// `Infinity`, `-Infinity`, `-0`); anything else is `INVALID`, naming the argument.
    fn i18n_text(&mut self, key: &str, args: &str) -> Result<String, Fail> {
        use luna_i18n::Arg;
        let args = parse(args)?;
        let Some(fields) = args.as_object() else {
            return Err(invalid("a message's arguments are an object"));
        };
        let mut out = Vec::new();
        for (name, v) in fields {
            let arg = match v {
                Json::Number(n) => n.as_f64().map(|f| {
                    match f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 {
                        true => Arg::Int(f as i64),
                        false => Arg::Number(f),
                    }
                }),
                Json::String(s) => Some(Arg::Str(s.clone())),
                Json::Object(o) if o.len() == 1 => match o.iter().next() {
                    Some((k, Json::String(s))) if k == "key" => Some(Arg::Message(s.clone())),
                    Some((k, Json::String(s))) if k == "#number" => match s.as_str() {
                        "NaN" => Some(Arg::Number(f64::NAN)),
                        "Infinity" => Some(Arg::Number(f64::INFINITY)),
                        "-Infinity" => Some(Arg::Number(f64::NEG_INFINITY)),
                        "-0" => Some(Arg::Number(-0.0)),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            };
            let Some(arg) = arg else {
                return Err(invalid(format!(
                    "argument `{name}` is {v}; a message's arguments are numbers, strings and {{ key }}"
                )));
            };
            out.push((name.clone(), arg));
        }
        Ok(luna_i18n::text(self.reader(), key, out.into()))
    }

    /// Asks for language `tag` (empty for the player's) and returns the language it reaches. A
    /// write of `luna.i18n`'s settings, so the caller's grants or declaration must open it; in a
    /// system it is deferred with the chunk's commands. `INVALID` for a tag that is not BCP 47.
    fn i18n_set_language(&mut self, tag: &str) -> Result<String, Fail> {
        use luna_ecs::Component;
        let settings = self
            .reader()
            .component_id_by_name(luna_i18n::I18nSettings::NAME);
        let id = settings.ok_or_else(|| (status::NOT_FOUND, "luna.i18n is not loaded".into()))?;
        let lang = |e: luna_i18n::LangError| invalid(e.0);
        match self {
            Scope::Load { ctx, owned, .. } => {
                if let Some(why) = ctx.boundary(owned).write_denied(ctx.registry(), id) {
                    return Err((status::DENIED, format!("writes {why}")));
                }
                luna_i18n::set_language(ctx.registry(), tag).map_err(lang)?;
            }
            Scope::Invoke { .. } => {
                self.writable(id.0)?;
                luna_i18n::set_language(self.registry("i18n.setLanguage()")?, tag).map_err(lang)?;
            }
            Scope::Chunk { .. } => {
                self.writable(id.0)?;
                let Scope::Chunk { registry, cmds, .. } = self else {
                    unreachable!()
                };
                // SAFETY: see `Scope::Chunk::registry`.
                let registry = unsafe { &**registry };
                return luna_i18n::request_language(registry, cmds, tag).map_err(lang);
            }
            Scope::Read { .. } | Scope::Replay { .. } | Scope::Unload { .. } => {
                return Err(phase("i18n.setLanguage()"));
            }
        }
        luna_i18n::reached(self.reader(), tag).map_err(lang)
    }
}

/// A raw function's result for the runtime: a value, or a negative status as a number.
#[derive(Clone)]
pub(crate) enum Ret {
    Undefined,
    Num(f64),
    Text(String),
    /// A new `ArrayBuffer` holding the bytes.
    Bytes(Vec<u8>),
    /// `[next, size, headers, records, payloads, offsets]`, the last four as `ArrayBuffer`s.
    Events(Events),
}

/// The raw functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Raw {
    Error,
    MathSource,
    Log,
    RegisterComponent,
    RegisterChannel,
    BlobId,
    FindBlob,
    Singleton,
    SymbolIntern,
    RecordSymbol,
    SymbolName,
    RegisterSystem,
    RegisterCapability,
    ProvideApi,
    UseApi,
    ApiCall,
    InvokeCapability,
    InvocationOrigin,
    QueueInvoke,
    Step,
    Violation,
    ReadComponent,
    ReadEvents,
    ReadBlob,
    Components,
    DescribeHandle,
    Spawn,
    Insert,
    Set,
    Remove,
    Query,
    Despawn,
    Attach,
    Detach,
    HasTag,
    AddTag,
    RemoveTag,
    Children,
    Parent,
    SetBlob,
    EventsSend,
    SendEvents,
    CallCompiled,
    Capture,
    CellGet,
    CellSet,
    Enums,
    I18nText,
    I18nLanguage,
    I18nLanguages,
    I18nSetLanguage,
    RestoreRevision,
    InvocationResultFits,
}

/// A raw function as an engine binds it: `raw.<name>(args)` in the runtime.
pub(crate) struct RawFn {
    pub(crate) name: &'static str,
    pub(crate) raw: Raw,
    pub(crate) args: &'static [Kind],
    /// The host call can run script code while its caller waits.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) calls_out: bool,
}

/// The longest name `symbol()`, `singleton()` and `blob()` take, in bytes.
const MAX_NAME: usize = 1024;

fn valid_name(name: &str) -> Result<(), Fail> {
    if name.len() > MAX_NAME {
        let why = format!("a name is at most {MAX_NAME} bytes, and is {}", name.len());
        return Err(invalid(why));
    }
    Ok(())
}

/// What the names a sandboxed module adds to the Registry may take of it, by
/// [`luna_ecs::name_size`]: the Registry keeps them for good.
pub(crate) const NAME_BYTES: usize = 1 << 20;

struct NameBudget {
    left: usize,
    pending: HashMap<String, usize>,
}

impl NameBudget {
    fn new() -> Self {
        Self {
            left: NAME_BYTES,
            pending: HashMap::new(),
        }
    }

    fn take(&mut self, size: usize) -> Result<(), Fail> {
        self.left = self.left.checked_sub(size).ok_or_else(|| {
            (
                status::LIMIT,
                format!(
                    "the names the module added to the Registry would take more than {} KiB",
                    NAME_BYTES / 1024
                ),
            )
        })?;
        Ok(())
    }
}

/// Counts newly required names once across deferred writes, even when they share a prefix
/// or run in separate chunks. Applying deducts the bytes actually added. Dropping a buffer
/// releases its pending names.
struct NameReservation {
    budget: Arc<Mutex<NameBudget>>,
    name: String,
    count: usize,
}

fn parts_of_name(name: &str) -> impl Iterator<Item = &str> + Clone {
    std::iter::successors(Some(name), |n| n.rsplit_once('.').map(|(p, _)| p))
}

impl NameReservation {
    fn new(budget: &Arc<Mutex<NameBudget>>, registry: &Registry, name: &str) -> Result<Self, Fail> {
        let names = parts_of_name(name).take_while(|n| registry.symbol(n).is_none());
        let mut state = budget.lock().unwrap();
        let size = names
            .clone()
            .filter(|n| !state.pending.contains_key(*n))
            .map(luna_ecs::name_size)
            .sum();
        state.take(size)?;
        let mut count = 0;
        for name in names {
            if let Some(users) = state.pending.get_mut(name) {
                *users += 1;
            } else {
                state.pending.insert(name.to_owned(), 1);
            }
            count += 1;
        }
        Ok(Self {
            budget: budget.clone(),
            name: name.to_owned(),
            count,
        })
    }

    fn commit(mut self, registry: &Registry) {
        let mut state = self.budget.lock().unwrap();
        for name in parts_of_name(&self.name).take(self.count) {
            if state.pending.remove(name).is_some() && registry.symbol(name).is_some() {
                state.left += luna_ecs::name_size(name);
            }
        }
        self.count = 0;
    }
}

impl Drop for NameReservation {
    fn drop(&mut self) {
        if self.count == 0 {
            return;
        }
        let mut state = self.budget.lock().unwrap();
        for name in parts_of_name(&self.name).take(self.count) {
            if let Some(users) = state.pending.get_mut(name) {
                *users -= 1;
                if *users == 0 {
                    state.pending.remove(name);
                    state.left += luna_ecs::name_size(name);
                }
            }
        }
    }
}

const fn f(name: &'static str, raw: Raw, args: &'static [Kind]) -> RawFn {
    RawFn {
        name,
        raw,
        args,
        calls_out: matches!(
            raw,
            Raw::ApiCall | Raw::InvokeCapability | Raw::Step | Raw::CallCompiled
        ),
    }
}

use Kind::{Bytes, Ids, Num, Text};

/// Every raw function, in the one table each backend binds.
pub(crate) const RAW: &[RawFn] = &[
    f("error", Raw::Error, &[]),
    f("math_source", Raw::MathSource, &[]),
    f("log", Raw::Log, &[Num, Text]),
    f("register_component", Raw::RegisterComponent, &[Text]),
    f("register_channel", Raw::RegisterChannel, &[Text]),
    f("blob_id", Raw::BlobId, &[Text]),
    f("find_blob", Raw::FindBlob, &[Text]),
    f("singleton", Raw::Singleton, &[Text]),
    f("symbol_intern", Raw::SymbolIntern, &[Text]),
    f("record_symbol", Raw::RecordSymbol, &[Text]),
    f("symbol_name", Raw::SymbolName, &[Num]),
    f("register_system", Raw::RegisterSystem, &[Text, Num]),
    f("register_capability", Raw::RegisterCapability, &[Text, Num]),
    f("provide_api", Raw::ProvideApi, &[Text, Num, Text]),
    f("use_api", Raw::UseApi, &[Text]),
    f("api_call", Raw::ApiCall, &[Num, Num, Bytes, Bytes]),
    f("invoke_capability", Raw::InvokeCapability, &[Text, Text]),
    f("invocation_origin", Raw::InvocationOrigin, &[]),
    f("queue_invoke", Raw::QueueInvoke, &[Text]),
    f("step", Raw::Step, &[Num, Num]),
    f("violation", Raw::Violation, &[Text]),
    f("read_component", Raw::ReadComponent, &[Num, Num, Bytes]),
    f("read_events", Raw::ReadEvents, &[Num, Num, Num]),
    f("read_blob", Raw::ReadBlob, &[Num, Num]),
    f("components", Raw::Components, &[Num]),
    f("describe_handle", Raw::DescribeHandle, &[Text, Num]),
    f("spawn", Raw::Spawn, &[Ids, Bytes]),
    f("insert", Raw::Insert, &[Num, Num, Bytes]),
    f("set", Raw::Set, &[Num, Num, Ids, Bytes]),
    f("remove", Raw::Remove, &[Num, Num]),
    f("query", Raw::Query, &[Ids]),
    f("despawn", Raw::Despawn, &[Num]),
    f("attach", Raw::Attach, &[Num, Num, Num]),
    f("detach", Raw::Detach, &[Num]),
    f("has_tag", Raw::HasTag, &[Num, Text]),
    f("add_tag", Raw::AddTag, &[Num, Text]),
    f("remove_tag", Raw::RemoveTag, &[Num, Text]),
    f("children", Raw::Children, &[Num]),
    f("parent", Raw::Parent, &[Num]),
    f("set_blob", Raw::SetBlob, &[Num, Num, Bytes]),
    f("events_send", Raw::EventsSend, &[Num, Bytes, Bytes]),
    f("send_events", Raw::SendEvents, &[Num, Bytes, Num]),
    f(
        "call_compiled",
        Raw::CallCompiled,
        &[Num, Num, Bytes, Bytes],
    ),
    f("capture", Raw::Capture, &[Num, Text]),
    f("cell_get", Raw::CellGet, &[Num]),
    f("cell_set", Raw::CellSet, &[Num, Num]),
    f("enums", Raw::Enums, &[Text]),
    f("i18n_text", Raw::I18nText, &[Text, Text]),
    f("i18n_language", Raw::I18nLanguage, &[]),
    f("i18n_languages", Raw::I18nLanguages, &[]),
    f("i18n_set_language", Raw::I18nSetLanguage, &[Text]),
    f("restore_revision", Raw::RestoreRevision, &[]),
    f("invocation_result_fits", Raw::InvocationResultFits, &[Text]),
];

impl Shared {
    /// Whether the chunk call in progress did something its declaration does not cover.
    pub(crate) fn violated(&self) -> bool {
        let p = self.scope.load(Ordering::Acquire) as *const Scope;
        // SAFETY: as in `call`; asked between chunk calls, while no script runs.
        let scope = unsafe { p.as_ref() };
        matches!(
            scope,
            Some(Scope::Chunk {
                violation: Some(_),
                ..
            })
        )
    }

    fn ret<T>(&self, f: impl FnOnce(&mut Scope) -> Result<T, Fail>, ok: fn(T) -> Ret) -> Ret {
        match self.call(f) {
            Ok(v) => ok(v),
            Err(s) => Ret::Num(f64::from(s)),
        }
    }

    /// Runs raw function `raw` with the arguments its table entry describes. A load's
    /// registrations are logged for its replicas, which replay them.
    pub(crate) fn raw(&self, raw: Raw, a: &mut [Arg]) -> Ret {
        if !Logged::registers(raw) {
            return self.run(raw, a);
        }
        let p = self.scope.load(Ordering::Acquire) as *mut Scope;
        // SAFETY: as in `call`.
        match unsafe { p.as_mut() } {
            Some(Scope::Load { .. }) => {
                let r = self.run(raw, a);
                let failed = matches!(r, Ret::Num(n) if n < 0.0);
                let error = failed.then(|| self.error.lock().unwrap().clone());
                let logged = Logged::new(raw, a, r.clone(), error);
                self.log.lock().unwrap().push(logged);
                r
            }
            Some(Scope::Replay {
                log, at, differs, ..
            }) => {
                let call = Logged::new(raw, a, Ret::Undefined, None);
                match log.get(*at).filter(|l| l.same_call(&call)) {
                    Some(l) => {
                        *at += 1;
                        if let Some(why) = &l.error {
                            self.error.lock().unwrap().clone_from(why);
                        }
                        l.ret.clone()
                    }
                    None => {
                        let why = match log.get(*at) {
                            Some(l) => format!("{call} where the module's load made {l}"),
                            None => format!("{call} after the module's load had finished"),
                        };
                        *self.error.lock().unwrap() = why.clone();
                        differs.get_or_insert(why);
                        Ret::Num(f64::from(status::INVALID))
                    }
                }
            }
            _ => self.run(raw, a),
        }
    }

    fn run(&self, raw: Raw, a: &mut [Arg]) -> Ret {
        let num = |f: &dyn Fn(&mut Scope) -> Result<f64, Fail>| Ret::Num(self.num(f));
        match raw {
            Raw::Error => Ret::Text(std::mem::take(&mut *self.error.lock().unwrap())),
            Raw::MathSource => Ret::Text(crate::backend::MATH.into()),
            Raw::Log => {
                let level = ["error", "warn", "info", "debug"]
                    .get(a[0].u32() as usize)
                    .unwrap_or(&"trace");
                eprintln!("[script `{}` {level}] {}", self.module, a[1].text());
                Ret::Undefined
            }
            Raw::RegisterComponent => num(&|sc| sc.register_component(a[0].text())),
            Raw::Components => self.ret(|sc| sc.components(a[0].num()), Ret::Text),
            Raw::DescribeHandle => self.ret(
                |sc| sc.describe_handle(a[0].text(), a[1].u32() != 0),
                Ret::Text,
            ),
            Raw::RegisterChannel => num(&|sc| sc.register_channel(a[0].text())),
            Raw::BlobId => num(&|sc| {
                let name = a[0].text();
                self.blob_name(sc, name)?;
                sc.blob_id(name)
            }),
            Raw::FindBlob => num(&|sc| {
                let name = a[0].text();
                sc.read_all_registry("registry.blob()")?
                    .blob_id(name)
                    .map(|b| f64::from(b.0))
                    .ok_or_else(|| (status::NOT_FOUND, format!("no blob named `{name}`")))
            }),
            Raw::Singleton => num(&|sc| {
                self.intern_name(sc, a[0].text())?;
                sc.singleton(a[0].text())
            }),
            Raw::SymbolIntern => num(&|sc| {
                self.intern_name(sc, a[0].text())?;
                sc.symbol_intern(a[0].text())
            }),
            Raw::RecordSymbol => num(&|sc| self.record_symbol(sc, a[0].text())),
            Raw::SymbolName => self.ret(|sc| sc.symbol_name(a[0].u32()), Ret::Text),
            Raw::RegisterSystem => num(&|sc| sc.register_system(a[0].text(), a[1].u32())),
            Raw::RegisterCapability => num(&|sc| sc.register_capability(a[0].text(), a[1].u32())),
            Raw::ProvideApi => self.ret(
                |sc| sc.provide_api(a[0].text(), a[1].u32(), a[2].text()),
                Ret::Text,
            ),
            Raw::UseApi => self.ret(|sc| sc.use_api(a[0].text()), Ret::Text),
            Raw::ApiCall => {
                let apis = self.apis.get().map_or(&[][..], Vec::as_slice);
                let [api, entry, Arg::Bytes(i), Arg::Bytes(o)] = a else {
                    return Ret::Num(f64::from(status::INVALID));
                };
                let (api, entry) = (api.u32(), entry.u32());
                let (i, o) = (i.get(), o.get_mut());
                Ret::Num(self.num(|sc| sc.api_call(apis, api, entry, i, o)))
            }
            Raw::InvokeCapability => {
                let r =
                    |sc: &mut Scope| sc.invoke(self.invoke.as_deref(), a[0].text(), a[1].text());
                self.ret(r, Ret::Text)
            }
            Raw::InvocationOrigin => self.ret(
                |sc| Ok(sc.invocation_origin().map(str::to_owned)),
                |origin| origin.map_or(Ret::Undefined, Ret::Text),
            ),
            Raw::QueueInvoke => self.ret(
                |sc| sc.queue_invoke(a[0].text(), self.invoke.is_some(), &self.module),
                Ret::Text,
            ),
            Raw::Step => num(&|sc| sc.step(a[0].u32() == 1, a[1].u32())),
            Raw::Violation => {
                let why = a[0].text().to_string();
                let _ = self.call(|sc| Err::<(), _>(sc.deny((status::DENIED, why))));
                Ret::Undefined
            }
            Raw::ReadComponent => {
                let [e, id, Arg::Bytes(out)] = a else {
                    return Ret::Num(f64::from(status::INVALID));
                };
                let (e, id, out) = (e.num(), id.u32(), out.get_mut());
                Ret::Num(self.num(|sc| sc.read_component(e, id, out)))
            }
            Raw::ReadEvents => self.ret(
                |sc| sc.read_events(a[0].u32(), (a[2].num() == 0.0).then(|| a[1].num())),
                Ret::Events,
            ),
            Raw::ReadBlob => self.ret(|sc| sc.read_blob(a[0].num(), a[1].u32()), Ret::Bytes),
            Raw::Spawn => {
                let ids = match &a[0] {
                    Arg::Ids(ids) => ids.as_slice(),
                    _ => &[],
                };
                num(&|sc| sc.spawn(ids, a[1].bytes()))
            }
            Raw::Insert => num(&|sc| sc.insert(a[0].num(), a[1].u32(), a[2].bytes())),
            Raw::Set => {
                let Arg::Ids(fields) = &a[2] else {
                    return Ret::Num(f64::from(status::INVALID));
                };
                num(&|sc| sc.set(a[0].num(), a[1].u32(), fields, a[3].bytes()))
            }
            Raw::Remove => num(&|sc| sc.remove(a[0].num(), a[1].u32())),
            Raw::Query => {
                let ids = match &a[0] {
                    Arg::Ids(ids) => ids.as_slice(),
                    _ => &[],
                };
                let bytes =
                    |es: Vec<f64>| Ret::Bytes(es.iter().flat_map(|e| e.to_ne_bytes()).collect());
                self.ret(|sc| sc.query(ids), bytes)
            }
            Raw::Despawn => num(&|sc| {
                let e = entity(a[0].num())?;
                sc.cmds("despawn")?.despawn(e);
                Ok(0.0)
            }),
            Raw::Attach => num(&|sc| {
                let (c, p) = (entity(a[0].num())?, entity(a[1].num())?);
                let b = a[2].num();
                let before = if b == 0.0 { None } else { Some(entity(b)?) };
                sc.cmds("attach")?.attach(c, p, before);
                Ok(0.0)
            }),
            Raw::Detach => num(&|sc| {
                let e = entity(a[0].num())?;
                sc.cmds("detach")?.detach(e);
                Ok(0.0)
            }),
            Raw::HasTag => num(&|sc| sc.has_tag(a[0].num(), a[1].text())),
            Raw::AddTag | Raw::RemoveTag => num(&|sc| {
                let e = entity(a[0].num())?;
                let id = sc
                    .reader()
                    .component_id::<Tags>()
                    .ok_or_else(|| (status::NOT_FOUND, "luna.logic is not loaded".into()))?;
                let size = sc.writable(id.0);
                sc.checked(size)?;
                let name = a[1].text();
                let add = matches!(raw, Raw::AddTag);
                if add {
                    self.record_symbol(sc, name)?;
                }
                let name = name.to_string();
                sc.cmds(if add { "addTag" } else { "removeTag" })?
                    .edit(e, move |registry, e| {
                        if let Some(tag) = registry.symbol(&name) {
                            if add {
                                luna_logic::add_tag(registry, e, tag);
                            } else {
                                luna_logic::remove_tag(registry, e, tag);
                            }
                        }
                    });
                Ok(0.0)
            }),
            Raw::Children => self.ret(
                |sc| {
                    let e = entity(a[0].num())?;
                    Ok(sc
                        .hierarchy()?
                        .children(e)
                        .flat_map(|e| (e.to_bits() as f64).to_ne_bytes())
                        .collect())
                },
                Ret::Bytes,
            ),
            Raw::Parent => num(&|sc| {
                let e = entity(a[0].num())?;
                Ok(sc
                    .hierarchy()?
                    .parent(e)
                    .map_or(0.0, |p| p.to_bits() as f64))
            }),
            Raw::SetBlob => num(&|sc| sc.set_blob(a[0].num(), a[1].u32(), a[2].bytes())),
            Raw::EventsSend => num(&|sc| sc.events_send(a[0].u32(), a[1].bytes(), a[2].bytes())),
            Raw::SendEvents => num(&|sc| sc.send_events(a[0].u32(), a[1].bytes(), a[2].num())),
            Raw::CallCompiled => {
                let [id, len, Arg::Bytes(args), Arg::Bytes(out)] = a else {
                    return Ret::Num(f64::from(status::INVALID));
                };
                // Copied in and out: the call's trampolines may enter other compiled calls,
                // which write the same buffers.
                let args = args.get()[..(len.num() as usize).min(args.len())].to_vec();
                let mut result = vec![0; out.len()];
                match self.call_compiled(id.u32(), &args, &mut result) {
                    Ok(Some(n)) => {
                        let len = n.min(result.len());
                        out.get_mut()[..len].copy_from_slice(&result[..len]);
                        Ret::Num(n as f64)
                    }
                    Ok(None) => Ret::Undefined,
                    Err((s, why)) => {
                        *self.error.lock().unwrap() = why;
                        Ret::Num(f64::from(s))
                    }
                }
            }
            Raw::Capture => self.capture(a[0].u32(), a[1].text()),
            Raw::CellGet => match self.cells().and_then(|c| c.get(a[0].u32() as usize)) {
                Some(c) => Ret::Num(f64::from_bits(c.load(Ordering::Relaxed))),
                None => Ret::Undefined,
            },
            Raw::CellSet => {
                if let Some(c) = self.cells().and_then(|c| c.get(a[0].u32() as usize)) {
                    c.store(a[1].num().to_bits(), Ordering::Relaxed);
                }
                Ret::Undefined
            }
            Raw::Enums => {
                // `[[enum, why it is not its constants or null], …]`, once the module's top
                // level has run.
                let checked = parse(a[0].text()).ok();
                if let (Some((_, library)), Some(checked)) = (self.library(), checked) {
                    library.checked(&checked);
                }
                Ret::Undefined
            }
            Raw::I18nText => self.ret(|sc| sc.i18n_text(a[0].text(), a[1].text()), Ret::Text),
            Raw::I18nLanguage => self.ret(|sc| Ok(luna_i18n::language(sc.reader())), Ret::Text),
            Raw::I18nLanguages => self.ret(
                |sc| Ok(json!(luna_i18n::languages(sc.reader())).to_string()),
                Ret::Text,
            ),
            Raw::I18nSetLanguage => self.ret(|sc| sc.i18n_set_language(a[0].text()), Ret::Text),
            Raw::RestoreRevision => self.ret(
                |sc| Ok(sc.reader().restore_revision().to_string()),
                Ret::Text,
            ),
            Raw::InvocationResultFits => num(&|sc| {
                let registry = sc.reader();
                let limit = registry
                    .channel_id(InvokeResult::NAME)
                    .and_then(|id| registry.channel_desc(id))
                    .ok_or_else(|| phase("invocationResultFits()"))?
                    .payload_bytes as usize;
                let result = parse(a[0].text())?;
                Ok(f64::from(u8::from(result.to_string().len() <= limit)))
            }),
        }
    }

    /// A checked entry's call of compiled function `id` in the call in progress: its result's
    /// length in `out`, or `None` when it is not linked and the interpreted body runs.
    pub(crate) fn call_compiled(
        &self,
        id: u32,
        args: &[u8],
        out: &mut [u8],
    ) -> Result<Option<usize>, Fail> {
        let p = self.current();
        // SAFETY: as in `call`.
        let (Some((host, library)), Some(scope)) = (self.library(), unsafe { p.as_mut() }) else {
            return Ok(None);
        };
        if library.function(id, scope.reader()).is_none() {
            return Ok(None);
        }
        let captures = self.captures.lock().unwrap().get(&id).cloned();
        let captures = captures.unwrap_or_default();
        library.call(&host, p, id, &captures, args, out).map(Some)
    }

    /// Keeps compiled helper `id`'s capture record, from the values `json` lists; undefined
    /// when it is not linked or a value is not of its capture's type.
    fn capture(&self, id: u32, json: &str) -> Ret {
        let p = self.current();
        // SAFETY: as in `call`.
        let (Some((_, library)), Some(scope)) = (self.library(), unsafe { p.as_mut() }) else {
            return Ret::Undefined;
        };
        let Some(f) = library.function(id, scope.reader()) else {
            return Ret::Undefined;
        };
        // A capture that could not be read (what reading it threw comes as text) or is not
        // of its type (a local before its declaration has run): this call runs the
        // interpreted body, and `script.list` counts it.
        let record = match parse(json) {
            Ok(Json::String(thrown)) => Err(format!("reading its captures threw {thrown}")),
            Ok(values) => f.captures(&values),
            Err((s, why)) => {
                *self.error.lock().unwrap() = why;
                return Ret::Num(f64::from(s));
            }
        };
        match record {
            Ok(r) => {
                self.captures.lock().unwrap().insert(id, r);
                Ret::Num(0.0)
            }
            Err(why) => {
                library.mismatch(&f.key, why);
                Ret::Undefined
            }
        }
    }
}
