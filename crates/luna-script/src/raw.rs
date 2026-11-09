//! The raw functions: one per operation a script may ask of the host, with the host ABI's
//! names and statuses. They act on the scope of the call in progress (a load, a chunk, an
//! API entry, an invoke) and refuse everything outside one. Only the `luna` runtime calls them.

use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use luna_abi::status;
use luna_app::{
    Api, ApiWorld, App, Boundary, CapError, CapabilityDesc, ModuleContext, READ, SystemAccess,
    WRITE,
};
use luna_ecs::{
    BlobId, ChannelId, Commands, ComponentId, EcsError, Entity, EventCursor, FixedTime, Symbol,
    Time, World,
};
use rquickjs::{Array, ArrayBuffer, Ctx, Function, Object, Value};
use serde_json::{Value as Json, json};

use crate::quickjs::Host;
use crate::source::Source;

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

fn entity(bits: f64) -> Result<Entity, Fail> {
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
        /// Where `api/<name>.json` of a table the module provides is read from.
        source: &'a Source,
        /// The tables `api.use` took, by handle.
        apis: Vec<Api>,
    },
    Chunk {
        access: &'a SystemAccess,
        /// Read-only while the query hands out chunks; chunk reads never touch a component
        /// the query writes.
        world: *const World,
        cmds: &'a mut Commands,
        /// The first access the declaration does not cover; the module faults for it.
        violation: Option<String>,
    },
    /// A `chunk` entry of a table the module provides: it reads only the components its module
    /// created, since the caller's chunks may be writing any other column.
    Read {
        world: *const World,
        owned: &'a [ComponentId],
    },
    /// A capability, with its App for `cx.invoke`, or an exclusive API entry, whose App is null.
    Invoke {
        world: *mut World,
        app: *mut App,
        boundary: &'a Boundary,
        cmds: &'a mut Commands,
        /// Set for `script.eval`'s code.
        eval: Option<Eval>,
    },
}

/// What sets `script.eval`'s code apart from a capability: its commands apply at once, since
/// nothing else runs at the invoke boundary; it takes any table the App has; what it may
/// invoke is checked against its own grants; and it never changes the script host's
/// singleton, which holds the policy.
pub(crate) struct Eval {
    /// The tables `luna.api` took, by handle.
    pub(crate) apis: Vec<Api>,
    pub(crate) host: Option<Entity>,
    /// The capability areas its grants name, not through `*`: only these open mutating and
    /// destructive capabilities.
    pub(crate) named: Vec<String>,
}

/// The state the raw functions share with the host: the scope of the call in progress, why
/// the last raw call failed, and what the module's load left for its later calls.
#[derive(Default)]
pub(crate) struct Shared {
    scope: AtomicPtr<()>,
    error: Mutex<String>,
    pub(crate) module: String,
    /// The capability areas its manifest's `grants.invoke` lists.
    invoke: Vec<String>,
    /// The tables `api.use` took, by handle; set when its load succeeded.
    pub(crate) apis: OnceLock<Vec<Api>>,
}

impl Shared {
    pub(crate) fn new(module: &str, invoke: Vec<String>) -> Shared {
        Shared {
            module: module.to_string(),
            invoke,
            ..Shared::default()
        }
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
    /// The World a call may read.
    fn reader(&mut self) -> &World {
        match self {
            Scope::Load { ctx, .. } => ctx.world(),
            // SAFETY: see `Scope::Chunk::world`; an API entry's World is shared the same way,
            // and an invoke owns the World.
            Scope::Chunk { world, .. } | Scope::Read { world, .. } => unsafe { &**world },
            Scope::Invoke { world, .. } => unsafe { &**world },
        }
    }

    /// The World of a load or an invoke, which may change it now.
    fn world(&mut self, what: &str) -> Result<&mut World, Fail> {
        match self {
            Scope::Load { ctx, .. } => Ok(ctx.world()),
            // SAFETY: the invoke owns the World while the script runs.
            Scope::Invoke { world, .. } => Ok(unsafe { &mut **world }),
            Scope::Chunk { .. } | Scope::Read { .. } => Err(phase(what)),
        }
    }

    fn cmds(&mut self, what: &str) -> Result<&mut Commands, Fail> {
        match self {
            Scope::Chunk { cmds, .. } | Scope::Invoke { cmds, .. } => Ok(cmds),
            Scope::Load { .. } | Scope::Read { .. } => Err(phase(what)),
        }
    }

    /// The size of component `id` if the call may write it.
    fn writable(&mut self, id: u32) -> Result<usize, Fail> {
        let name = |world: &World| {
            let d = world.component_desc(ComponentId(id));
            d.map_or(format!("component {id}"), |d| format!("`{}`", d.name))
        };
        match self {
            Scope::Chunk { access, world, .. } => access.component(id, WRITE).map_err(|s| {
                // SAFETY: see `Scope::Chunk::world`.
                let world = unsafe { &**world };
                (
                    s,
                    format!("the system does not declare writing {}", name(world)),
                )
            }),
            Scope::Invoke {
                boundary, world, ..
            } => {
                // SAFETY: the invoke owns the World while the script runs.
                let world = unsafe { &**world };
                let d = world
                    .component_desc(ComponentId(id))
                    .ok_or_else(|| (status::NOT_FOUND, name(world)))?;
                match boundary.write_denied(world, ComponentId(id)) {
                    Some(why) => Err((status::DENIED, format!("writes {why}"))),
                    None => Ok(d.size as usize),
                }
            }
            Scope::Load { .. } | Scope::Read { .. } => Err(phase("a command")),
        }
    }

    /// Applies an eval's commands now.
    fn flush(&mut self) {
        if let Scope::Invoke {
            world,
            cmds,
            eval: Some(_),
            ..
        } = self
            && !cmds.is_empty()
        {
            // SAFETY: the invoke owns the World while the script runs.
            let world = unsafe { &mut **world };
            std::mem::replace(&mut **cmds, world.commands()).apply(world);
        }
    }

    /// The entity a command changes; an eval's change to the script host's singleton is refused.
    fn target(&self, bits: f64) -> Result<Entity, Fail> {
        let e = entity(bits)?;
        match self {
            Scope::Invoke {
                eval: Some(Eval { host, .. }),
                ..
            } if *host == Some(e) => Err((
                status::DENIED,
                "script.eval does not change the `luna.script` singleton, which holds the eval \
                 policy"
                    .into(),
            )),
            _ => Ok(e),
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

    fn register_component(&mut self, json: &str) -> Result<f64, Fail> {
        let Scope::Load { ctx, owned, .. } = self else {
            return Err(phase("component()"));
        };
        let d = luna_app::reflect::parse_descriptor(&parse(json)?).map_err(|e| invalid(e.0))?;
        let world = ctx.world();
        let existing = world.component_id_by_name(&d.name);
        let id = match existing {
            // The module's own component migrates its rows by field name to a new layout.
            Some(id) if owned.contains(&id) => world.migrate_component(d),
            _ => world.register_dynamic(d),
        }
        .map_err(ecs)?;
        if existing.is_none() {
            owned.push(id);
        }
        Ok(f64::from(id.0))
    }

    fn register_channel(&mut self, json: &str) -> Result<f64, Fail> {
        let Scope::Load { ctx, .. } = self else {
            return Err(phase("channel()"));
        };
        let d = luna_app::reflect::parse_channel(&parse(json)?).map_err(|e| invalid(e.0))?;
        let id = ctx.world().register_channel(d).map_err(ecs)?;
        Ok(f64::from(id.0))
    }

    fn blob_id(&mut self, name: &str) -> Result<f64, Fail> {
        if let Scope::Chunk { .. } | Scope::Read { .. } = self {
            let id = self.reader().blob_id(name);
            let id = id.ok_or((status::NOT_FOUND, format!("no blob named `{name}`")))?;
            return Ok(f64::from(id.0));
        }
        Ok(f64::from(self.world("blob()")?.register_blob(name).0))
    }

    fn singleton(&mut self, name: &str) -> Result<f64, Fail> {
        let e = match self {
            Scope::Chunk { .. } | Scope::Read { .. } => self
                .reader()
                .find_singleton(name)
                .ok_or((status::NOT_FOUND, format!("no singleton named `{name}`")))?,
            _ => self.world("singleton()")?.singleton(name),
        };
        Ok(e.to_bits() as f64)
    }

    fn symbol_intern(&mut self, name: &str) -> Result<f64, Fail> {
        Ok(f64::from(self.world("symbol()")?.intern(name).0))
    }

    fn symbol_name(&mut self, id: u32) -> Result<String, Fail> {
        let name = self.reader().symbol_name(Symbol(id));
        let name = name.ok_or((status::NOT_FOUND, format!("no symbol {id}")))?;
        Ok(name.to_string())
    }

    fn register_system(&mut self, json: &str, index: u32) -> Result<f64, Fail> {
        let Scope::Load {
            ctx, owned, host, ..
        } = self
        else {
            return Err(phase("system()"));
        };
        let v = parse(json)?;
        let mut desc = luna_app::parse_system(ctx.world(), &v).map_err(invalid)?;
        ctx.check_declaration(&desc, owned)
            .map_err(|e| (status::DENIED, e.to_string()))?;
        // The chunk's `dt` and `step` come from the clocks on the `luna.core` singleton.
        let world = ctx.world();
        let clocks = [
            world.component_id::<Time>(),
            world.component_id::<FixedTime>(),
        ];
        desc.reads.extend(clocks.into_iter().flatten());
        let mut system = crate::quickjs::ScriptSystem::new(host.clone(), index, world, &desc);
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
        let desc = CapabilityDesc::from_json(&parse(json)?).map_err(invalid)?;
        let host = host.clone();
        ctx.capability(desc, move |app, args| host.invoke(index, app, args))
            .map_err(|e| cap(e.into()))?;
        Ok(0.0)
    }

    /// Provides the table described by `api/<name>.json`; calls of its entries go to the
    /// runtime's table `index`. Returns the description.
    fn provide_api(&mut self, name: &str, index: u32) -> Result<String, Fail> {
        let Scope::Load {
            ctx, host, source, ..
        } = self
        else {
            return Err(phase("api.provide()"));
        };
        if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(invalid(format!("`{name}` is not an API table name")));
        }
        let path = format!("api/{name}.json");
        let text = source.read(&path).map_err(|why| {
            let why = format!("api.provide(`{name}`): {why}; a provided table is described in {path} beside the module's manifest");
            (status::NOT_FOUND, why)
        })?;
        let described = parse(&text)?;
        if described["api"]["name"] != name {
            let other = &described["api"]["name"];
            return Err(invalid(format!("{path} describes the table {other}")));
        }
        let host = host.clone();
        ctx.provide_api(&text, move |call| host.serve(index, call))
            .map_err(|e| cap(e.into()))?;
        Ok(text)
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

    /// Calls entry `entry` of used table `api`: with the chunk's shared World from a chunk or a
    /// `chunk` entry, with the exclusive World from a capability or an exclusive entry.
    fn api_call(
        &mut self,
        apis: &[Api],
        api: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<f64, Fail> {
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
            .ok_or((status::NOT_FOUND, format!("no API handle {api}")))?;
        let world = match self {
            // SAFETY: see `Scope::Chunk::world`.
            Scope::Chunk { world, .. } | Scope::Read { world, .. } => {
                ApiWorld::Chunk(unsafe { &**world })
            }
            // SAFETY: the invoke owns the World while the script runs.
            Scope::Invoke { world, .. } => ApiWorld::Exclusive(unsafe { &mut **world }),
            Scope::Load { .. } => return Err(phase("an API call during load")),
        };
        let s = api.call_raw(entry, world, input, output);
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

    /// Runs capability `id` with `args` now, if the manifest's `grants.invoke` lists its area
    /// (and, for an eval, its own grants allow the call); returns its JSON result.
    fn invoke(&mut self, areas: &[String], id: &str, args: &str) -> Result<String, Fail> {
        let Scope::Invoke {
            app,
            eval,
            boundary,
            ..
        } = self
        else {
            return Err(phase("cx.invoke()"));
        };
        // SAFETY: a capability's App, which the script's call holds exclusively; the World
        // pointer of this scope stays valid through the nested invocation.
        let app = unsafe { app.as_mut() }.ok_or_else(|| phase("cx.invoke() in an API entry"))?;
        let area = id.split('.').next().unwrap_or(id);
        if !areas.iter().any(|a| a == area) {
            return Err((
                status::DENIED,
                format!(
                    "invokes `{id}`, whose area `{area}` its manifest's grants.invoke does not list"
                ),
            ));
        }
        let args = parse(args)?;
        if let Some(eval) = eval {
            crate::eval::check_invoke(app, *boundary, eval, id, &args)?;
        }
        app.invoke(id, args).map(|v| v.to_string()).map_err(cap)
    }

    fn read_component(&mut self, e: f64, id: u32) -> Result<Vec<u8>, Fail> {
        let e = entity(e)?;
        match self {
            Scope::Chunk { access, .. } => {
                access.component(id, READ).map_err(|s| {
                    let fail = (
                        s,
                        format!("the system does not declare reading component {id}"),
                    );
                    self.deny(fail)
                })?;
            }
            Scope::Read { owned, .. } if !owned.contains(&ComponentId(id)) => {
                return Err((
                    status::DENIED,
                    format!(
                        "a chunk API entry reads only components its module created, not \
                         component {id}"
                    ),
                ));
            }
            _ => {}
        }
        let world = self.reader();
        let id = ComponentId(id);
        let size = world
            .component_desc(id)
            .ok_or((status::NOT_FOUND, format!("no component {}", id.0)))?
            .size as usize;
        let p = world.get_raw(e, id).ok_or((
            status::NOT_FOUND,
            format!("entity {} has no component {}", e.to_bits(), id.0),
        ))?;
        // SAFETY: the entity has the component, whose row holds `size` bytes.
        Ok(unsafe { std::slice::from_raw_parts(p, size) }.to_vec())
    }

    /// The events of `channel` from `since` on, if the call may read them.
    fn read_events(&mut self, channel: u32, since: f64) -> Result<Events, Fail> {
        if let Scope::Chunk { access, .. } = self {
            let r = access.channel(channel, READ).map_err(|s| {
                (
                    s,
                    format!("the system does not declare reading events of channel {channel}"),
                )
            });
            self.checked(r)?;
        }
        if !(since >= 0.0 && since.fract() == 0.0) {
            return Err(invalid(format!("{since} is not an event cursor")));
        }
        let world = self.reader();
        let ch = ChannelId(channel);
        let size = world
            .channel_desc(ch)
            .ok_or((status::NOT_FOUND, format!("no channel {channel}")))?
            .record
            .size;
        let mut cursor = EventCursor {
            channel: ch,
            next: since as u64,
        };
        let events = match world.read_events(&mut cursor) {
            Ok(events) => events,
            // The cursor moved to the oldest event kept; the script sees the gap in `seq`.
            Err(_) => world
                .read_events(&mut cursor)
                .expect("the cursor is at the oldest event"),
        };
        let mut out = Events {
            size,
            ..Events::default()
        };
        out.offsets.push(0);
        for e in events {
            out.headers.extend([
                e.seq as f64,
                e.step as f64,
                f64::from(u8::from(e.resimulating)),
            ]);
            out.records.extend_from_slice(e.record);
            out.payloads.extend_from_slice(e.payload);
            out.offsets.push(out.payloads.len() as u32);
        }
        out.next = cursor.next as f64;
        Ok(out)
    }

    /// A copy of entity `e`'s blob, if the call may read it.
    fn read_blob(&mut self, e: f64, blob: u32) -> Result<Vec<u8>, Fail> {
        let e = entity(e)?;
        if let Scope::Chunk { access, .. } = self {
            let r = access.blob(blob, READ).map_err(|s| {
                (
                    s,
                    format!("the system does not declare reading blob {blob}"),
                )
            });
            self.checked(r)?;
        }
        let world = self.reader();
        world
            .blob_name(BlobId(blob))
            .ok_or((status::NOT_FOUND, format!("no blob {blob}")))?;
        let b = world.blob(e, BlobId(blob));
        let b = b.ok_or((status::NOT_FOUND, format!("entity has no blob {blob}")))?;
        Ok(b.to_vec())
    }

    fn checked<T>(&mut self, r: Result<T, Fail>) -> Result<T, Fail> {
        r.map_err(|f| self.deny(f))
    }

    fn spawn(&mut self, ids: &[u32], bytes: &[u8]) -> Result<f64, Fail> {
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
        let world = self.world("luna.world.query()")?;
        let with = ids.iter().map(|&id| ComponentId(id)).collect();
        let desc = luna_ecs::QueryDesc {
            with,
            ..Default::default()
        };
        let mut q = world.query_dynamic(desc).map_err(ecs)?;
        let mut out = Vec::new();
        q.for_each_chunk_raw(world, |c| {
            out.extend(c.entities[..c.len].iter().map(|e| e.to_bits() as f64))
        });
        Ok(out)
    }

    fn insert(&mut self, e: f64, id: u32, bytes: &[u8]) -> Result<f64, Fail> {
        let e = self.target(e)?;
        let size = self.writable(id);
        if self.checked(size)? != bytes.len() {
            return Err(invalid("insert: the bytes are not the component's size"));
        }
        self.cmds("insert")?
            .insert_raw(e, &[(ComponentId(id), bytes)]);
        Ok(0.0)
    }

    fn remove(&mut self, e: f64, id: u32) -> Result<f64, Fail> {
        let e = self.target(e)?;
        let size = self.writable(id);
        self.checked(size)?;
        self.cmds("remove")?.remove_raw(e, ComponentId(id));
        Ok(0.0)
    }

    fn set_blob(&mut self, e: f64, blob: u32, bytes: &[u8]) -> Result<f64, Fail> {
        let e = self.target(e)?;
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

    fn events_send(&mut self, channel: u32, record: &[u8], payload: &[u8]) -> Result<f64, Fail> {
        let ch = ChannelId(channel);
        let bounds = match self {
            Scope::Chunk { access, .. } => access.channel(channel, WRITE).map_err(|s| {
                (
                    s,
                    format!("the system does not declare sending to channel {channel}"),
                )
            }),
            Scope::Invoke {
                boundary, world, ..
            } => {
                // SAFETY: the invoke owns the World while the script runs.
                let world = unsafe { &**world };
                let d = world
                    .channel_desc(ch)
                    .ok_or((status::NOT_FOUND, format!("no channel {channel}")))?;
                match boundary.send_denied(world, ch) {
                    Some(why) => Err((status::DENIED, format!("sends to {why}"))),
                    None => Ok((d.record.size, d.payload_bytes)),
                }
            }
            Scope::Load { .. } | Scope::Read { .. } => Err(phase("send")),
        };
        let (size, max) = self.checked(bounds)?;
        if size as usize != record.len() || payload.len() > max as usize {
            return Err(invalid(format!(
                "send: a record of {size} bytes and at most {max} payload bytes"
            )));
        }
        self.cmds("send")?.send_event(ch, record, payload);
        Ok(0.0)
    }
}

/// Events read for a script: per event `seq`, `step` and `resimulating` as three numbers, the
/// records back to back, and the payloads back to back with their start offsets (one more than
/// events).
#[derive(Default)]
struct Events {
    size: u32,
    next: f64,
    headers: Vec<f64>,
    records: Vec<u8>,
    payloads: Vec<u8>,
    offsets: Vec<u32>,
}

/// The bytes of a buffer the runtime passed, copied out before any script runs again.
fn bytes(b: &ArrayBuffer) -> Vec<u8> {
    // SAFETY: no JavaScript runs while the bytes are copied.
    unsafe { b.as_bytes() }.unwrap_or(&[]).to_vec()
}

/// A new `ArrayBuffer` holding `items`.
fn buffer<'js, T: Copy>(ctx: &Ctx<'js>, items: &[T]) -> rquickjs::Result<ArrayBuffer<'js>> {
    ArrayBuffer::new(ctx.clone(), items.to_vec())
}

/// A raw call's value for the runtime, or its status as a number.
fn value_or_status<'js>(
    ctx: Ctx<'js>,
    r: Result<impl FnOnce(&Ctx<'js>) -> rquickjs::Result<Value<'js>>, i32>,
) -> rquickjs::Result<Value<'js>> {
    match r {
        Ok(make) => make(&ctx),
        Err(st) => Ok(Value::new_number(ctx, f64::from(st))),
    }
}

fn text<'js>(ctx: &Ctx<'js>, s: &str) -> rquickjs::Result<Value<'js>> {
    rquickjs::String::from_str(ctx.clone(), s).map(|s| s.into_value())
}

/// Puts the raw functions and the status table on `raw`.
pub(crate) fn install<'js>(
    ctx: &Ctx<'js>,
    raw: &Object<'js>,
    shared: &Arc<Shared>,
) -> rquickjs::Result<()> {
    let statuses = Object::new(ctx.clone())?;
    for (code, name) in status::ALL {
        statuses.set(name, code)?;
    }
    raw.set("statuses", statuses)?;
    macro_rules! raw_fn {
        ($name:literal, $f:expr) => {{
            let s = shared.clone();
            #[allow(clippy::redundant_closure_call)]
            raw.set($name, Function::new(ctx.clone(), ($f)(s))?)?;
        }};
    }
    raw_fn!("error", |s: Arc<Shared>| move || std::mem::take(
        &mut *s.error.lock().unwrap()
    ));
    raw_fn!("log", |s: Arc<Shared>| move |level: u32, text: String| {
        let level = ["error", "warn", "info", "debug"]
            .get(level as usize)
            .unwrap_or(&"trace");
        eprintln!("[script `{}` {level}] {text}", s.module);
    });
    raw_fn!("register_component", |s: Arc<Shared>| {
        move |json: String| s.num(|sc| sc.register_component(&json))
    });
    raw_fn!("register_channel", |s: Arc<Shared>| move |json: String| {
        s.num(|sc| sc.register_channel(&json))
    });
    raw_fn!("blob_id", |s: Arc<Shared>| move |name: String| s
        .num(|sc| sc.blob_id(&name)));
    raw_fn!("singleton", |s: Arc<Shared>| move |name: String| s
        .num(|sc| sc.singleton(&name)));
    raw_fn!("symbol_intern", |s: Arc<Shared>| move |name: String| {
        s.num(|sc| sc.symbol_intern(&name))
    });
    raw_fn!("symbol_name", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, id: u32| {
            let r = s.call(|sc| sc.symbol_name(id));
            value_or_status(ctx, r.map(|n| move |c: &Ctx<'js>| text(c, &n)))
        }
    });
    raw_fn!("register_system", |s: Arc<Shared>| {
        move |json: String, index: u32| s.num(|sc| sc.register_system(&json, index))
    });
    raw_fn!("register_capability", |s: Arc<Shared>| {
        move |json: String, index: u32| s.num(|sc| sc.register_capability(&json, index))
    });
    raw_fn!("provide_api", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, name: String, index: u32| {
            let r = s.call(|sc| sc.provide_api(&name, index));
            value_or_status(ctx, r.map(|t| move |c: &Ctx<'js>| text(c, &t)))
        }
    });
    raw_fn!("use_api", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, name: String| {
            let r = s.call(|sc| sc.use_api(&name));
            value_or_status(ctx, r.map(|t| move |c: &Ctx<'js>| text(c, &t)))
        }
    });
    raw_fn!("api_call", |s: Arc<Shared>| {
        move |api: u32, entry: u32, input: ArrayBuffer<'js>, output: ArrayBuffer<'js>| {
            let (i, o) = (input.as_raw(), output.as_raw());
            let apis = s.apis.get().map_or(&[][..], Vec::as_slice);
            s.num(|sc| {
                let (Some(i), Some(o)) = (i, o) else {
                    return Err(invalid("an API call's buffers were detached"));
                };
                // SAFETY: the runtime's scratch buffers of this entry, distinct from each
                // other; no JavaScript of this context runs during the call (a call back into
                // the module is refused), so nothing else touches them.
                let (i, o) = unsafe { (i.as_ref(), &mut *o.as_ptr()) };
                sc.api_call(apis, api, entry, i, o)
            })
        }
    });
    raw_fn!("invoke_capability", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, id: String, args: String| {
            let r = s.call(|sc| sc.invoke(&s.invoke, &id, &args));
            value_or_status(ctx, r.map(|t| move |c: &Ctx<'js>| text(c, &t)))
        }
    });
    raw_fn!("violation", |s: Arc<Shared>| move |why: String| {
        let _ = s.call(|sc| Err::<(), _>(sc.deny((status::DENIED, why))));
    });
    raw_fn!("read_component", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, e: f64, id: u32| {
            let r = s.call(|sc| sc.read_component(e, id));
            value_or_status(
                ctx,
                r.map(|b| move |c: &Ctx<'js>| buffer(c, &b).map(|b| b.into_value())),
            )
        }
    });
    raw_fn!("read_events", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, ch: u32, since: f64| {
            let r = s.call(|sc| sc.read_events(ch, since));
            value_or_status(
                ctx,
                r.map(|ev| {
                    move |c: &Ctx<'js>| {
                        let a = Array::new(c.clone())?;
                        a.set(0, ev.next)?;
                        a.set(1, ev.size)?;
                        a.set(2, buffer(c, &ev.headers)?)?;
                        a.set(3, buffer(c, &ev.records)?)?;
                        a.set(4, buffer(c, &ev.payloads)?)?;
                        a.set(5, buffer(c, &ev.offsets)?)?;
                        Ok(a.into_value())
                    }
                }),
            )
        }
    });
    raw_fn!("read_blob", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, e: f64, blob: u32| {
            let r = s.call(|sc| sc.read_blob(e, blob));
            value_or_status(
                ctx,
                r.map(|b| move |c: &Ctx<'js>| buffer(c, &b).map(|b| b.into_value())),
            )
        }
    });
    raw_fn!("spawn", |s: Arc<Shared>| {
        move |ids: Vec<u32>, b: ArrayBuffer<'js>| {
            let b = bytes(&b);
            s.num(|sc| sc.spawn(&ids, &b))
        }
    });
    raw_fn!("insert", |s: Arc<Shared>| {
        move |e: f64, id: u32, b: ArrayBuffer<'js>| {
            let b = bytes(&b);
            s.num(|sc| sc.insert(e, id, &b))
        }
    });
    raw_fn!("remove", |s: Arc<Shared>| move |e: f64, id: u32| s
        .num(|sc| sc.remove(e, id)));
    raw_fn!("query", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, ids: Vec<u32>| {
            let r = s.call(|sc| sc.query(&ids));
            value_or_status(
                ctx,
                r.map(|es| move |c: &Ctx<'js>| buffer(c, &es).map(|b| b.into_value())),
            )
        }
    });
    raw_fn!("despawn", |s: Arc<Shared>| move |e: f64| {
        s.num(|sc| {
            let e = sc.target(e)?;
            sc.cmds("despawn")?.despawn(e);
            Ok(0.0)
        })
    });
    raw_fn!("attach", |s: Arc<Shared>| {
        move |child: f64, parent: f64, before: f64| {
            s.num(|sc| {
                let (c, p) = (sc.target(child)?, entity(parent)?);
                let before = if before == 0.0 {
                    None
                } else {
                    Some(entity(before)?)
                };
                sc.cmds("attach")?.attach(c, p, before);
                Ok(0.0)
            })
        }
    });
    raw_fn!("detach", |s: Arc<Shared>| move |e: f64| {
        s.num(|sc| {
            let e = sc.target(e)?;
            sc.cmds("detach")?.detach(e);
            Ok(0.0)
        })
    });
    raw_fn!("set_blob", |s: Arc<Shared>| {
        move |e: f64, blob: u32, b: ArrayBuffer<'js>| {
            let b = bytes(&b);
            s.num(|sc| sc.set_blob(e, blob, &b))
        }
    });
    raw_fn!("events_send", |s: Arc<Shared>| move |ch: u32,
                                                  r: ArrayBuffer<
        'js,
    >,
                                                  p: ArrayBuffer<
        'js,
    >| {
        let (r, p) = (bytes(&r), bytes(&p));
        s.num(|sc| sc.events_send(ch, &r, &p))
    });
    Ok(())
}
