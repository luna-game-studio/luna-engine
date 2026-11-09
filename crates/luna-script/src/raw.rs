//! The raw functions: one per operation a script may ask of the host, with the host ABI's
//! names and statuses. They act on the scope of the call in progress (a load, a chunk, an
//! invoke) and refuse everything outside one. Only the `luna` runtime calls them.

use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};

use luna_abi::status;
use luna_app::{Boundary, CapabilityDesc, ModuleContext, READ, SystemAccess, WRITE};
use luna_ecs::{
    BlobId, ChannelId, Commands, ComponentId, EcsError, Entity, FixedTime, Symbol, Time, World,
};
use rquickjs::{ArrayBuffer, Ctx, Function, Object, Value};
use serde_json::Value as Json;

use crate::quickjs::Host;

/// A failing raw call: its status and why.
pub(crate) type Fail = (i32, String);

fn invalid(why: impl Into<String>) -> Fail {
    (status::INVALID, why.into())
}

fn ecs(e: EcsError) -> Fail {
    let e = luna_app::CapError::from(e);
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
    Invoke {
        world: *mut World,
        boundary: &'a Boundary,
        cmds: &'a mut Commands,
    },
}

/// The state the raw functions share with the host: the scope of the call in progress and why
/// the last raw call failed.
#[derive(Default)]
pub(crate) struct Shared {
    scope: AtomicPtr<()>,
    error: Mutex<String>,
    pub(crate) module: String,
}

impl Shared {
    pub(crate) fn new(module: &str) -> Shared {
        Shared {
            module: module.to_string(),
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
            Some(scope) => f(scope),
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
            // SAFETY: see `Scope::Chunk::world`; an invoke owns the World.
            Scope::Chunk { world, .. } => unsafe { &**world },
            Scope::Invoke { world, .. } => unsafe { &**world },
        }
    }

    /// The World of a load or an invoke, which may change it now.
    fn world(&mut self, what: &str) -> Result<&mut World, Fail> {
        match self {
            Scope::Load { ctx, .. } => Ok(ctx.world()),
            // SAFETY: the invoke owns the World while the script runs.
            Scope::Invoke { world, .. } => Ok(unsafe { &mut **world }),
            Scope::Chunk { .. } => Err(phase(what)),
        }
    }

    fn cmds(&mut self, what: &str) -> Result<&mut Commands, Fail> {
        match self {
            Scope::Chunk { cmds, .. } | Scope::Invoke { cmds, .. } => Ok(cmds),
            Scope::Load { .. } => Err(phase(what)),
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
            Scope::Load { .. } => Err(phase("a command")),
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
        if let Scope::Chunk { .. } = self {
            let id = self.reader().blob_id(name);
            let id = id.ok_or((status::NOT_FOUND, format!("no blob named `{name}`")))?;
            return Ok(f64::from(id.0));
        }
        Ok(f64::from(self.world("blob()")?.register_blob(name).0))
    }

    fn singleton(&mut self, name: &str) -> Result<f64, Fail> {
        let e = match self {
            Scope::Chunk { .. } => self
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
        let Scope::Load { ctx, owned, host } = self else {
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
        let system = crate::quickjs::ScriptSystem::new(host.clone(), index, world, &desc);
        let mut system = system;
        ctx.system(desc, move |w, q: &mut luna_ecs::QueryState| {
            system.run(w, q)
        })
        .map_err(|e| {
            let e = luna_app::CapError::from(e);
            (e.status(), e.message())
        })?;
        Ok(0.0)
    }

    fn register_capability(&mut self, json: &str, index: u32) -> Result<f64, Fail> {
        let Scope::Load { ctx, host, .. } = self else {
            return Err(phase("capability()"));
        };
        let desc = CapabilityDesc::from_json(&parse(json)?).map_err(invalid)?;
        let host = host.clone();
        ctx.capability(desc, move |app, args| host.invoke(index, app, args))
            .map_err(|e| {
                let e = luna_app::CapError::from(e);
                (e.status(), e.message())
            })?;
        Ok(0.0)
    }

    fn read_component(&mut self, e: f64, id: u32) -> Result<Vec<u8>, Fail> {
        let e = entity(e)?;
        if let Scope::Chunk { access, .. } = self {
            access.component(id, READ).map_err(|s| {
                let fail = (
                    s,
                    format!("the system does not declare reading component {id}"),
                );
                self.deny(fail)
            })?;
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

    fn insert(&mut self, e: f64, id: u32, bytes: &[u8]) -> Result<f64, Fail> {
        let e = entity(e)?;
        let size = self.writable(id);
        if self.checked(size)? != bytes.len() {
            return Err(invalid("insert: the bytes are not the component's size"));
        }
        self.cmds("insert")?
            .insert_raw(e, &[(ComponentId(id), bytes)]);
        Ok(0.0)
    }

    fn remove(&mut self, e: f64, id: u32) -> Result<f64, Fail> {
        let e = entity(e)?;
        let size = self.writable(id);
        self.checked(size)?;
        self.cmds("remove")?.remove_raw(e, ComponentId(id));
        Ok(0.0)
    }

    fn set_blob(&mut self, e: f64, blob: u32, bytes: &[u8]) -> Result<f64, Fail> {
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
            Scope::Load { .. } => Err(phase("send")),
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

/// The bytes of a buffer the runtime passed, copied out before any script runs again.
fn bytes(b: &ArrayBuffer) -> Vec<u8> {
    // SAFETY: no JavaScript runs while the bytes are copied.
    unsafe { b.as_bytes() }.unwrap_or(&[]).to_vec()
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
        move |ctx: Ctx<'js>, id: u32| match s.call(|sc| sc.symbol_name(id)) {
            Ok(name) => rquickjs::String::from_str(ctx, &name).map(|n| n.into_value()),
            Err(st) => Ok(Value::new_number(ctx, f64::from(st))),
        }
    });
    raw_fn!("register_system", |s: Arc<Shared>| {
        move |json: String, index: u32| s.num(|sc| sc.register_system(&json, index))
    });
    raw_fn!("register_capability", |s: Arc<Shared>| {
        move |json: String, index: u32| s.num(|sc| sc.register_capability(&json, index))
    });
    raw_fn!("violation", |s: Arc<Shared>| move |why: String| {
        let _ = s.call(|sc| Err::<(), _>(sc.deny((status::DENIED, why))));
    });
    raw_fn!("read_component", |s: Arc<Shared>| {
        move |ctx: Ctx<'js>, e: f64, id: u32| match s.call(|sc| sc.read_component(e, id)) {
            Ok(b) => ArrayBuffer::new(ctx, b).map(|b| b.into_value()),
            Err(st) => Ok(Value::new_number(ctx, f64::from(st))),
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
    raw_fn!("despawn", |s: Arc<Shared>| move |e: f64| {
        s.num(|sc| {
            let e = entity(e)?;
            sc.cmds("despawn")?.despawn(e);
            Ok(0.0)
        })
    });
    raw_fn!("attach", |s: Arc<Shared>| {
        move |child: f64, parent: f64, before: f64| {
            s.num(|sc| {
                let (c, p) = (entity(child)?, entity(parent)?);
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
            let e = entity(e)?;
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
