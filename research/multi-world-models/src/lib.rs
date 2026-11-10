//! Child Worlds on today's engine: a World beside the host's is a whole [`App`] (its World, its
//! schedule, its modules and its capabilities), owned by an entity of the host World that holds
//! [`ChildWorld`]. Nothing in `luna-app` or `luna-ecs` changes: the module `proto.worlds` keeps
//! the child Apps in its cache, steps them in the host's `PostUpdate`, forwards capabilities to
//! them and saves them as a blob on their entity, so a host snapshot holds its children.
//!
//! Also here: `proto.game`, a toy simulation whose choices depend on entity ids (the usual
//! deterministic tie-break), and `proto.toast`, a toy presentation module that spawns and
//! despawns an entity, as UI does.

use std::sync::{Arc, Mutex};

use luna_app::{
    App, CapError, CapabilityDesc, Effects, Module, ModuleCache, ModuleContext, ModuleError,
    ModuleManifest,
};
use luna_ecs::{CORE, Entity, FixedTime, Stage, Symbol, World, component};
use serde_json::{Value, json};

pub const WORLDS: &str = "proto.worlds";
/// Steps the child only through `world.step`.
pub const RUN_MANUAL: u32 = 0;
/// Steps the child once in each host frame, in the host's `PostUpdate`.
pub const RUN_FRAME: u32 = 1;
/// A child's state while it is saved: a World snapshot on its entity.
pub const SNAPSHOT: &str = "multi-world-models::snapshot";

component! {
    /// Makes its entity own a child World of kind `kind` (a symbol naming a registered kind),
    /// stepped as `run` says.
    pub struct ChildWorld { pub kind: u32, pub run: u32 }
}

/// Adds a kind's modules to a fresh child App.
pub type Make = Arc<dyn Fn(&mut App) -> Result<(), ModuleError> + Send + Sync>;

struct Children {
    kinds: Vec<(String, Make)>,
    apps: Vec<(Entity, Box<App>)>,
}

static CHILDREN: ModuleCache<Mutex<Children>> = ModuleCache::new();

/// The module `proto.worlds`, with the kinds of child World it can make.
#[derive(Default)]
pub struct Worlds {
    kinds: Vec<(String, Make)>,
    cache: Option<Arc<Mutex<Children>>>,
}

impl Worlds {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a kind: `make` adds its modules to each new child of that kind.
    pub fn kind(
        mut self,
        name: &str,
        make: impl Fn(&mut App) -> Result<(), ModuleError> + Send + Sync + 'static,
    ) -> Self {
        self.kinds.push((name.to_string(), Arc::new(make)));
        self
    }
}

/// Makes a child App for every `ChildWorld` entity that has none (from its snapshot blob when
/// it holds one) and drops the children whose entity is gone.
fn sync(host: &mut World, c: &mut Children) -> Result<(), ModuleError> {
    let mut q = host.query::<(Entity, &ChildWorld)>();
    let mut want = Vec::new();
    q.for_each(host, |(e, w)| want.push((e, w.kind)));
    c.apps.retain(|(e, _)| want.iter().any(|(w, _)| w == e));
    for (e, kind) in want {
        if c.apps.iter().any(|(a, _)| *a == e) {
            continue;
        }
        let name = host.symbol_name(Symbol(kind)).unwrap_or("").to_string();
        let Some((_, make)) = c.kinds.iter().find(|(k, _)| *k == name) else {
            return Err(ModuleError::Failed(format!("no child World kind `{name}`")));
        };
        let mut app = Box::new(App::new());
        make(&mut app)?;
        let blob = host.register_blob(SNAPSHOT);
        if let Some(bytes) = host.blob(e, blob).map(<[u8]>::to_vec) {
            app.world
                .restore(&bytes)
                .map_err(|e| ModuleError::Failed(format!("restoring a child World: {e:?}")))?;
            host.remove_blob(e, blob);
        }
        c.apps.push((e, app));
    }
    Ok(())
}

fn cache_of(host: &World) -> Result<Arc<Mutex<Children>>, CapError> {
    CHILDREN
        .get(host)
        .ok_or_else(|| CapError::NotFound(format!("`{WORLDS}` is not enabled")))
}

/// Spawns a `ChildWorld` entity of kind `kind` in the host and makes its App now: an empty
/// World with the kind's modules.
pub fn create(host: &mut App, kind: &str, run: u32) -> Result<Entity, CapError> {
    spawn_child(host, kind, run, false)
}

/// A child of kind `kind` that starts as an exact copy of the host World now: same entity ids,
/// same allocator, same fixed step.
pub fn clone_host(host: &mut App, kind: &str, run: u32) -> Result<Entity, CapError> {
    spawn_child(host, kind, run, true)
}

fn spawn_child(host: &mut App, kind: &str, run: u32, copy: bool) -> Result<Entity, CapError> {
    let cache = cache_of(&host.world)?;
    let kind = host.world.intern(kind).0;
    let e = host.world.spawn((ChildWorld { kind, run },));
    if copy {
        // Taken after the owning entity is spawned, so both allocators hand out the same ids.
        let bytes = host.world.snapshot(false);
        let blob = host.world.register_blob(SNAPSHOT);
        host.world.set_blob(e, blob, bytes);
    }
    let mut c = cache.lock().unwrap();
    if let Err(err) = sync(&mut host.world, &mut c) {
        host.world.despawn(e);
        return Err(CapError::InvalidArgs(err.to_string()));
    }
    Ok(e)
}

/// Runs `f` on the child App owned by `e`.
pub fn with<R>(host: &World, e: Entity, f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let cache = CHILDREN.get(host)?;
    let mut c = cache.lock().unwrap();
    let (_, app) = c.apps.iter_mut().find(|(a, _)| *a == e)?;
    Some(f(app))
}

/// Writes every child's snapshot onto its entity, so a host snapshot taken next holds them.
pub fn save_children(host: &mut World) {
    let Some(cache) = CHILDREN.get(host) else {
        return;
    };
    let blob = host.register_blob(SNAPSHOT);
    let c = cache.lock().unwrap();
    for (e, app) in &c.apps {
        host.set_blob(*e, blob, app.world.snapshot(false));
    }
}

fn entity_arg(args: &Value) -> Result<Entity, CapError> {
    args.get("world")
        .and_then(Value::as_u64)
        .and_then(Entity::from_bits)
        .ok_or_else(|| CapError::InvalidArgs("`world` must be a child World's entity".into()))
}

impl Module for Worlds {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(WORLDS, "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        world.register::<ChildWorld>();
        world.register_blob(SNAPSHOT);
        let cache = Arc::new(Mutex::new(Children {
            kinds: self.kinds.clone(),
            apps: Vec::new(),
        }));
        CHILDREN.set(world, &cache);
        self.cache = Some(cache.clone());
        ctx.add_system(Stage::PostUpdate, "proto.worlds.step", move |host| {
            let mut c = cache.lock().unwrap();
            sync(host, &mut c).expect("every child World kind is registered");
            for (e, app) in &mut c.apps {
                if host
                    .get::<ChildWorld>(*e)
                    .is_some_and(|w| w.run == RUN_FRAME)
                {
                    app.update();
                }
            }
        });
        ctx.capability(
            CapabilityDesc::new("world.create", Effects::Mutating),
            |app, args| {
                let kind = args.get("kind").and_then(Value::as_str).unwrap_or("");
                let run = args.get("run").and_then(Value::as_u64).unwrap_or(1) as u32;
                let e = match args.get("from").and_then(Value::as_str) {
                    Some("host") => clone_host(app, kind, run)?,
                    _ => create(app, kind, run)?,
                };
                Ok(json!({ "world": e.to_bits() }))
            },
        )?;
        ctx.capability(
            CapabilityDesc::new("world.invoke", Effects::Destructive),
            |app, args| {
                let e = entity_arg(&args)?;
                let id = args.get("id").and_then(Value::as_str).unwrap_or("");
                let inner = args.get("args").cloned().unwrap_or(json!({}));
                with(&app.world, e, |child| child.invoke(id, inner))
                    .ok_or_else(|| CapError::NotFound("no such child World".into()))?
            },
        )?;
        ctx.capability(
            CapabilityDesc::new("world.step", Effects::Mutating),
            |app, args| {
                let e = entity_arg(&args)?;
                let frames = args.get("frames").and_then(Value::as_u64).unwrap_or(1);
                let step = with(&app.world, e, |child| {
                    for _ in 0..frames {
                        child.update();
                    }
                    fixed_step(&child.world)
                })
                .ok_or_else(|| CapError::NotFound("no such child World".into()))?;
                Ok(json!({ "step": step }))
            },
        )?;
        Ok(())
    }

    fn unload(&mut self, world: &mut World) {
        CHILDREN.clear(world);
        self.cache = None;
    }
}

/// The World's fixed step count.
pub fn fixed_step(world: &World) -> u64 {
    world
        .find_singleton(CORE)
        .and_then(|e| world.get::<FixedTime>(e))
        .map_or(0, |t| t.step)
}

component! {
    /// A toy projectile, spawned at fixed step `born` with a `spread` drawn from its entity id.
    pub struct Bullet { pub born: u64, pub spread: u32 }
}

component! {
    /// A toy UI toast.
    pub struct Toast { pub shown: u64 }
}

/// Bullets kept at most; past it the oldest is removed.
pub const CAP: usize = 8;

/// A per-entity random draw seeded from the entity's id, as luna's per-entity `Rng` is seeded
/// from (world seed, entity bits).
fn draw(e: Entity) -> u32 {
    let mut x = e.to_bits().wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (x ^ (x >> 31)) as u32 & 0xffff
}

/// `proto.game`: each fixed step spawns a [`Bullet`] whose spread comes from its entity id and,
/// past [`CAP`], removes the oldest. Its result depends on which ids the allocator hands out.
pub struct Game;

impl Module for Game {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("proto.game", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.world().register::<Bullet>();
        ctx.add_system(Stage::Fixed, "proto.game.fire", |world| {
            let born = fixed_step(world);
            let e = world.spawn((Bullet { born, spread: 0 },));
            world.get_mut::<Bullet>(e).unwrap().spread = draw(e);
            let mut all = Vec::new();
            world
                .query::<(Entity, &Bullet)>()
                .for_each(world, |(e, b)| all.push((b.born, e)));
            if all.len() > CAP {
                world.despawn(all.iter().min().unwrap().1);
            }
        });
        Ok(())
    }
}

/// The bullets' birth steps and spreads, sorted: the simulation's observable state.
pub fn bullets(world: &mut World) -> Vec<(u64, u32)> {
    let mut v = Vec::new();
    world
        .query::<&Bullet>()
        .for_each(world, |b| v.push((b.born, b.spread)));
    v.sort_unstable();
    v
}

/// `proto.toast`: shows a [`Toast`] from fixed step 3 and removes it at step 12, as UI spawns
/// and despawns widgets beside the simulation.
pub struct Toasts;

impl Module for Toasts {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("proto.toast", "0.1.0")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.world().register::<Toast>();
        ctx.add_system(Stage::Update, "proto.toast.show", |world| {
            let step = fixed_step(world);
            let mut shown = Vec::new();
            world
                .query::<(Entity, &Toast)>()
                .for_each(world, |(e, _)| shown.push(e));
            if step == 3 && shown.is_empty() {
                world.spawn((Toast { shown: step },));
            }
            if step == 12 {
                for e in shown {
                    world.despawn(e);
                }
            }
        });
        Ok(())
    }
}
