//! Large-scale ECS scenarios on luna's real ECS (`luna-ecs`), for comparing ways to run a
//! luna script module's systems.
//!
//! - The worlds: `n` entities spawned into `luna-ecs` archetype tables.
//! - The systems as Rust over typed queries: the floor and the reference.
//! - The same systems as a script's: one dynamic query per system from its registered
//!   descriptor, run with `for_each_chunk_raw` and cut into calls of at most 4,096 rows, as
//!   luna's script host does. Each call hands the runtime the entity column and one pointer per
//!   term column ([`Chunk`]).
//! - The host functions scripts call (`get`, `send`, `events`), on the World and the running
//!   system's command buffer.
//! - Timing and the checks: every run is checked against the Rust systems run for the same
//!   number of frames on a fresh World, and its exact state hash is printed so paths that run
//!   the same JavaScript can be compared bit for bit.

pub mod aot;

use std::cell::Cell;
use std::time::Instant;

use luna_ecs::{
    Access, ChannelDesc, ChannelId, Commands, Component, ComponentId, Entity, EventCursor,
    QueryDesc, QueryState, World, component,
};

component! { pub struct Pos { pub x: f32, pub y: f32, pub z: f32 } }
component! { pub struct Vel { pub x: f32, pub y: f32, pub z: f32 } }
component! { pub struct Health { pub hp: f32, pub max: f32, pub regen: f32 } }
component! { pub struct Cooldown { pub t: f32, pub period: f32 } }
component! { pub struct Target { pub e: Entity } }
component! { pub struct Flags { pub visible: u32, pub spare: u32 } }
component! { pub struct Acc { pub x: f32, pub y: f32, pub z: f32 } }
component! { pub struct Hit { pub e: Entity, pub amount: f32, pub pad: u32 } }

pub const DT: f32 = 1.0 / 60.0;
const STEER_GAIN: f32 = 2.0;
const COHESION: f32 = 0.5;
const BOUND: f32 = 120.0;
const VIEW_R2: f32 = 60.0 * 60.0;
const ANCHORS: usize = 8;
/// The most rows one call into a script gets, as in luna's script host.
pub const CALL_ROWS: usize = 4096;
/// One entity in this many sends an event per step in `events10`.
const EVERY: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scenario {
    /// `pos += vel * dt` over two POD columns.
    Integrate,
    /// Eight systems over six components.
    Frame,
    /// 10% of entities read another entity's `Pos` through `get`.
    Random,
    /// 10% of entities send an event per step; a second system reads them all.
    Events,
}

impl Scenario {
    pub fn parse(s: &str) -> Option<Scenario> {
        Some(match s {
            "integrate" => Scenario::Integrate,
            "frame" => Scenario::Frame,
            "random10" => Scenario::Random,
            "events10" => Scenario::Events,
            _ => return None,
        })
    }

    /// The systems one frame runs, in order, by the script's names.
    pub fn systems(self) -> &'static [&'static str] {
        match self {
            Scenario::Integrate => &["bench.integrate"],
            Scenario::Frame => &[
                "bench.steer",
                "bench.flock",
                "bench.integrate",
                "bench.bounds",
                "bench.cull",
                "bench.regen",
                "bench.cooldown",
                "bench.count",
            ],
            Scenario::Random => &["bench.random"],
            Scenario::Events => &["bench.send", "bench.read"],
        }
    }
}

/// A script system as it registered: its name and query terms (component name, writes).
#[derive(Clone, Debug)]
pub struct SysDesc {
    pub name: String,
    pub terms: Vec<(String, bool)>,
}

/// The systems of luna's `register_system` JSON, in registration order.
pub fn parse_systems(json: &str) -> Vec<SysDesc> {
    let v: serde_json::Value = serde_json::from_str(json).expect("systems JSON");
    v.as_array()
        .expect("an array of systems")
        .iter()
        .map(|s| SysDesc {
            name: s["name"].as_str().unwrap().to_string(),
            terms: s["terms"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| {
                    let access = t["access"].as_str().unwrap();
                    (
                        t["component"].as_str().unwrap().to_string(),
                        access != "read",
                    )
                })
                .collect(),
        })
        .collect()
}

/// One call into a script system: `len` rows, their entities (`len` × 8 bytes) and one column
/// pointer per query term, `dt` and `step` as the chunk sees them.
pub struct Chunk<'a> {
    pub len: usize,
    pub entities: *const u8,
    pub cols: &'a [*mut u8],
    /// Each column's bytes per row.
    pub sizes: &'a [usize],
    pub dt: f64,
    pub step: f64,
}

/// A way to run the script's systems.
pub trait Script {
    /// The systems the script registered, in order.
    fn systems(&mut self) -> Vec<SysDesc>;
    /// Runs system `sys` (an index into [`Script::systems`]) over one call's rows; returns what
    /// `run` returned as a number.
    fn chunk(&mut self, sys: usize, c: &Chunk) -> f64;
}

// ---- the host functions scripts call ----

#[derive(Clone, Copy)]
struct HostCx {
    world: *const World,
    cmds: *mut Commands,
}

thread_local! {
    static CX: Cell<Option<HostCx>> = const { Cell::new(None) };
}

fn cx() -> HostCx {
    CX.with(|c| c.get())
        .expect("host function called outside a system run")
}

/// The World of the system run in progress.
pub fn world() -> &'static World {
    // SAFETY: set only while a system runs, which keeps the World borrowed.
    unsafe { &*cx().world }
}

/// The entity a script's number names, if it is one.
pub fn entity(e: f64) -> Option<Entity> {
    if !(e >= 1.0 && e < 9007199254740992.0 && e.fract() == 0.0) {
        return None;
    }
    Entity::from_bits(e as u64)
}

/// `read_component(e, id)`: the bytes of entity `e`'s component `id`, if it has one.
pub fn host_get(e: f64, id: u32) -> Option<&'static [u8]> {
    let w = world();
    let id = ComponentId(id);
    let size = w.component_desc(id)?.size as usize;
    let p = w.get_raw(entity(e)?, id)?;
    // SAFETY: the component's bytes; the systems that `get` never write it.
    Some(unsafe { std::slice::from_raw_parts(p, size) })
}

/// `events_send(ch, record)`: a deferred send into the running system's command buffer.
pub fn host_send(ch: u32, record: &[u8]) {
    // SAFETY: the system's command buffer, alive for the run.
    unsafe { (*cx().cmds).send_event(ChannelId(ch), record, &[]) };
}

/// What `read_events(ch, since)` returns, as luna's raw function does.
#[derive(Default)]
pub struct Events {
    pub next: f64,
    pub size: u32,
    /// seq, step, resimulating per event.
    pub headers: Vec<f64>,
    pub records: Vec<u8>,
    pub payloads: Vec<u8>,
    pub offsets: Vec<u32>,
}

pub fn host_events(ch: u32, since: f64) -> Events {
    let w = world();
    let ch = ChannelId(ch);
    let size = w.channel_desc(ch).unwrap().record.size;
    let mut cursor = EventCursor {
        channel: ch,
        next: since as u64,
    };
    let it = match w.read_events(&mut cursor) {
        Ok(it) => it,
        Err(_) => w
            .read_events(&mut cursor)
            .expect("the cursor is at the oldest event"),
    };
    let mut out = Events {
        size,
        ..Events::default()
    };
    out.offsets.push(0);
    for e in it {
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
    out
}

/// The id of the component or channel a script names (`register_component`'s answer), else
/// `NOT_FOUND`.
pub fn host_id(name: &str) -> i32 {
    let w = world();
    if let Some(id) = w.component_id_by_name(name) {
        return id.0 as i32;
    }
    if name == Hit::NAME {
        return HIT.with(|h| h.get()) as i32;
    }
    -2
}

thread_local! {
    static HIT: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f` with the host functions working on `w` (reads only), as during a script's load.
pub fn with_world<R>(w: &World, f: impl FnOnce() -> R) -> R {
    CX.with(|c| {
        c.set(Some(HostCx {
            world: w,
            cmds: std::ptr::null_mut(),
        }))
    });
    let r = f();
    CX.with(|c| c.set(None));
    r
}

// ---- the worlds ----

/// The entity spawned `i`-th into a fresh World (generation 1).
pub fn nth(i: u32) -> Entity {
    Entity::from_bits((1u64 << 32) | i as u64).unwrap()
}

/// A deterministic value in [-1, 1) for entity `i`, field `k`.
fn rnd(i: usize, k: u64) -> f32 {
    let mut z = (i as u64)
        .wrapping_mul(16)
        .wrapping_add(k)
        .wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

fn pick(i: usize, n: usize) -> Entity {
    nth(((rnd(i, 15) as f64 + 1.0) * 0.5 * n as f64) as u32 % n as u32)
}

fn pos(i: usize) -> Pos {
    Pos {
        x: rnd(i, 0) * 100.0,
        y: rnd(i, 1) * 100.0,
        z: rnd(i, 2) * 100.0,
    }
}

fn vel(i: usize) -> Vel {
    Vel {
        x: rnd(i, 3) * 10.0,
        y: rnd(i, 4) * 10.0,
        z: rnd(i, 5) * 10.0,
    }
}

fn health(i: usize) -> Health {
    Health {
        hp: (rnd(i, 6) + 1.0) * 50.0,
        max: 100.0,
        regen: rnd(i, 7) * 5.0,
    }
}

fn cooldown(i: usize) -> Cooldown {
    let period = 1.25 + rnd(i, 8) * 0.75;
    Cooldown {
        t: (rnd(i, 9) + 1.0) * 0.5 * period,
        period,
    }
}

fn bytes<T: Component>(v: &T) -> &[u8] {
    // SAFETY: components are POD.
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}

/// A fresh World with the scenario's `n` entities.
pub fn build(scen: Scenario, n: usize) -> World {
    let mut w = World::new();
    w.register::<Pos>();
    w.register::<Vel>();
    w.register::<Health>();
    w.register::<Cooldown>();
    w.register::<Target>();
    w.register::<Flags>();
    w.register::<Acc>();
    let hit = w
        .register_channel(ChannelDesc {
            record: Hit::descriptor(),
            capacity: (n / 5 + 64) as u32,
            payload_bytes: 0,
        })
        .unwrap();
    HIT.with(|h| h.set(hit.0));
    let flags = Flags {
        visible: 0,
        spare: 0,
    };
    for i in 0..n {
        let e = match scen {
            Scenario::Integrate => w.spawn((pos(i), vel(i))),
            Scenario::Frame if i % 10 == 0 => w.spawn((
                pos(i),
                vel(i),
                health(i),
                cooldown(i),
                flags,
                Target { e: pick(i, n) },
            )),
            Scenario::Frame => w.spawn((pos(i), vel(i), health(i), cooldown(i), flags)),
            Scenario::Random if i % 10 == 0 => w.spawn((
                pos(i),
                Target { e: pick(i, n) },
                Acc {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
            )),
            Scenario::Random => w.spawn((pos(i),)),
            Scenario::Events => w.spawn((pos(i), health(i))),
        };
        assert_eq!(e, nth(i as u32), "entity ids are not handed out in order");
    }
    w
}

// ---- the Rust systems (the floor) ----

type Q<T> = QueryState<T>;

struct RustQ {
    integ: Q<(&'static mut Pos, &'static Vel)>,
    steer: Q<(&'static Target, &'static Pos, &'static mut Vel)>,
    flock: Q<(&'static Pos, &'static mut Vel)>,
    bounds: Q<(&'static mut Pos, &'static mut Vel)>,
    cull: Q<(&'static Pos, &'static mut Flags)>,
    regen: Q<&'static mut Health>,
    cool: Q<&'static mut Cooldown>,
    count: Q<(&'static Health, &'static Flags)>,
    random: Q<(&'static Target, &'static mut Acc)>,
    send: Q<(Entity, &'static Health)>,
}

fn bound(p: &mut f32, v: &mut f32) {
    if *p > BOUND {
        *p = BOUND;
        *v = -*v;
    } else if *p < -BOUND {
        *p = -BOUND;
        *v = -*v;
    }
}

/// A script system's query and its terms' row sizes.
struct ScriptSys {
    name: String,
    query: Option<QueryState<()>>,
    sizes: Vec<usize>,
    /// Time spent in the system over every frame.
    ms: f64,
}

/// How frames run.
pub enum Mode<'a> {
    Rust,
    Script(&'a mut dyn Script),
}

pub struct Bench {
    world: World,
    scen: Scenario,
    frame: u32,
    /// The sum of every system's result over every frame.
    results: f64,
    rq: RustQ,
    /// The script's systems, by registration index; `None` until a script is attached.
    sq: Vec<ScriptSys>,
    cursor: EventCursor,
}

impl Bench {
    pub fn new(scen: Scenario, n: usize) -> Bench {
        let mut world = build(scen, n);
        let rq = RustQ {
            integ: world.query(),
            steer: world.query(),
            flock: world.query(),
            bounds: world.query(),
            cull: world.query(),
            regen: world.query(),
            cool: world.query(),
            count: world.query(),
            random: world.query(),
            send: world.query(),
        };
        let cursor = world.channel_cursor(ChannelId(HIT.with(|h| h.get())));
        Bench {
            world,
            scen,
            frame: 0,
            results: 0.0,
            rq,
            sq: Vec::new(),
            cursor,
        }
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// Builds the queries of `script`'s systems.
    pub fn attach(&mut self, systems: &[SysDesc]) {
        self.sq = systems
            .iter()
            .map(|s| {
                let mut terms = Vec::new();
                let mut sizes = Vec::new();
                for (c, write) in &s.terms {
                    let id = self
                        .world
                        .component_id_by_name(c)
                        .expect("a registered component");
                    terms.push(if *write {
                        Access::Write(id)
                    } else {
                        Access::Read(id)
                    });
                    sizes.push(self.world.component_desc(id).unwrap().size as usize);
                }
                let query = (!terms.is_empty()).then(|| {
                    self.world
                        .query_dynamic(QueryDesc {
                            terms,
                            ..Default::default()
                        })
                        .unwrap()
                });
                ScriptSys {
                    name: s.name.clone(),
                    query,
                    sizes,
                    ms: 0.0,
                }
            })
            .collect();
    }

    /// Runs one frame.
    pub fn frame(&mut self, mode: &mut Mode) {
        self.frame += 1;
        match mode {
            Mode::Rust => self.rust_frame(),
            Mode::Script(rt) => {
                for name in self.scen.systems() {
                    let k = self
                        .sq
                        .iter()
                        .position(|s| s.name == *name)
                        .expect("the script registers the system");
                    let t = now_ms();
                    self.results += self.script_sys(k, &mut **rt);
                    self.sq[k].ms += now_ms() - t;
                }
            }
        }
    }

    fn script_sys(&mut self, k: usize, rt: &mut dyn Script) -> f64 {
        let mut cmds = self.world.commands();
        CX.with(|c| {
            c.set(Some(HostCx {
                world: &self.world,
                cmds: &mut cmds,
            }))
        });
        let (dt, step) = (DT as f64, self.frame as f64);
        let s = &mut self.sq[k];
        let mut out = 0.0;
        match &mut s.query {
            // A system without a query term (an event reader) runs once per frame.
            None => {
                out += rt.chunk(
                    k,
                    &Chunk {
                        len: 0,
                        entities: std::ptr::null(),
                        cols: &[],
                        sizes: &[],
                        dt,
                        step,
                    },
                )
            }
            Some(q) => {
                let sizes = &s.sizes;
                let mut cols = Vec::with_capacity(4);
                q.for_each_chunk_raw(&mut self.world, |c| {
                    for start in (0..c.len).step_by(CALL_ROWS) {
                        cols.clear();
                        cols.extend(
                            c.columns
                                .iter()
                                .zip(sizes)
                                .map(|(&p, &size)| p.wrapping_add(start * size)),
                        );
                        let len = (c.len - start).min(CALL_ROWS);
                        let entities = c.entities[start..].as_ptr() as *const u8;
                        out += rt.chunk(
                            k,
                            &Chunk {
                                len,
                                entities,
                                cols: &cols,
                                sizes,
                                dt,
                                step,
                            },
                        );
                    }
                });
            }
        }
        CX.with(|c| c.set(None));
        if !cmds.is_empty() {
            cmds.apply(&mut self.world);
        }
        out
    }

    fn rust_frame(&mut self) {
        let frame = self.frame;
        let w = &mut self.world;
        let q = &mut self.rq;
        let reader: *const World = w;
        let mut out = 0.0;
        for &sys in self.scen.systems() {
            match sys {
                "bench.integrate" => q.integ.for_each_chunk(w, |(p, v)| {
                    for (p, v) in p.iter_mut().zip(v) {
                        p.x += v.x * DT;
                        p.y += v.y * DT;
                        p.z += v.z * DT;
                    }
                }),
                "bench.steer" => q.steer.for_each_chunk(w, |(t, p, v)| {
                    for ((t, p), v) in t.iter().zip(p).zip(v) {
                        // SAFETY: the system reads `Pos` and writes only `Vel`.
                        if let Some(tp) = unsafe { (*reader).get::<Pos>(t.e) } {
                            let (dx, dy, dz) = (tp.x - p.x, tp.y - p.y, tp.z - p.z);
                            let s = STEER_GAIN * DT / (dx * dx + dy * dy + dz * dz + 1.0).sqrt();
                            v.x += dx * s;
                            v.y += dy * s;
                            v.z += dz * s;
                        }
                    }
                }),
                "bench.flock" => q.flock.for_each_chunk(w, |(p, v)| {
                    // SAFETY: as above.
                    let a: [Pos; ANCHORS] = std::array::from_fn(|k| {
                        *unsafe { (*reader).get::<Pos>(nth(k as u32)) }.unwrap()
                    });
                    let c = COHESION * DT;
                    for (p, v) in p.iter().zip(v) {
                        let (mut best, mut bi) = (f32::INFINITY, 0);
                        for (k, q) in a.iter().enumerate() {
                            let (dx, dy, dz) = (q.x - p.x, q.y - p.y, q.z - p.z);
                            let d2 = dx * dx + dy * dy + dz * dz;
                            if d2 < best {
                                best = d2;
                                bi = k;
                            }
                        }
                        v.x += (a[bi].x - p.x) * c;
                        v.y += (a[bi].y - p.y) * c;
                        v.z += (a[bi].z - p.z) * c;
                    }
                }),
                "bench.bounds" => q.bounds.for_each_chunk(w, |(p, v)| {
                    for (p, v) in p.iter_mut().zip(v) {
                        bound(&mut p.x, &mut v.x);
                        bound(&mut p.y, &mut v.y);
                        bound(&mut p.z, &mut v.z);
                    }
                }),
                "bench.cull" => q.cull.for_each_chunk(w, |(p, f)| {
                    for (p, f) in p.iter().zip(f) {
                        f.visible = (p.x * p.x + p.y * p.y + p.z * p.z < VIEW_R2) as u32;
                    }
                }),
                "bench.regen" => q.regen.for_each_chunk(w, |h| {
                    for h in h {
                        h.hp = (h.hp + h.regen * DT).max(0.0).min(h.max);
                    }
                }),
                "bench.cooldown" => q.cool.for_each_chunk(w, |c| {
                    for c in c {
                        let mut t = c.t - DT;
                        if t <= 0.0 {
                            t += c.period;
                        }
                        c.t = t;
                    }
                }),
                "bench.count" => q.count.for_each_chunk(w, |(h, f)| {
                    out += h
                        .iter()
                        .zip(f)
                        .filter(|(h, f)| f.visible != 0 && h.hp < 0.5 * h.max)
                        .count() as f64;
                }),
                "bench.random" => q.random.for_each_chunk(w, |(t, a)| {
                    for (t, a) in t.iter().zip(a) {
                        // SAFETY: the system writes only `Acc`.
                        if let Some(p) = unsafe { (*reader).get::<Pos>(t.e) } {
                            a.x += p.x;
                            a.y += p.y;
                            a.z += p.z;
                        }
                    }
                }),
                "bench.send" => {
                    let mut cmds = w.commands();
                    let hit = ChannelId(HIT.with(|h| h.get()));
                    q.send.for_each_chunk(w, |(e, h)| {
                        for (e, h) in e.iter().zip(h) {
                            if (e.index() + frame) % EVERY == 0 {
                                let r = Hit {
                                    e: *e,
                                    amount: h.hp,
                                    pad: 0,
                                };
                                cmds.send_event(hit, bytes(&r), &[]);
                            }
                        }
                    });
                    cmds.apply(w);
                }
                "bench.read" => {
                    if let Ok(it) = w.read_events(&mut self.cursor) {
                        for ev in it {
                            out += f32::from_le_bytes(ev.record[8..12].try_into().unwrap()) as f64;
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        self.results += out;
    }

    /// Sums over the World's state plus the systems' results, each as (sum, sum of magnitudes).
    pub fn checksum(&mut self) -> Vec<(f64, f64)> {
        let w = &mut self.world;
        let mut s = vec![(0.0, 0.0); 7];
        let mut add = |k: usize, v: f32| {
            s[k].0 += v as f64;
            s[k].1 += (v as f64).abs();
        };
        w.query::<&Pos>().for_each(w, |p| add(0, p.x + p.y + p.z));
        w.query::<&Vel>().for_each(w, |v| add(1, v.x + v.y + v.z));
        w.query::<&Health>().for_each(w, |h| add(2, h.hp));
        w.query::<&Cooldown>().for_each(w, |c| add(3, c.t));
        w.query::<&Flags>()
            .for_each(w, |f| add(4, f.visible as f32));
        w.query::<&Acc>().for_each(w, |a| add(5, a.x + a.y + a.z));
        s[6] = (self.results, self.results.abs());
        s
    }

    /// An exact hash of every component's bytes and the results' bits (FNV-1a).
    pub fn hash(&mut self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |b: &[u8]| {
            for &x in b {
                h = (h ^ x as u64).wrapping_mul(0x100_0000_01b3);
            }
        };
        let w = &mut self.world;
        w.query::<&Pos>().for_each(w, |v| eat(bytes(v)));
        w.query::<&Vel>().for_each(w, |v| eat(bytes(v)));
        w.query::<&Health>().for_each(w, |v| eat(bytes(v)));
        w.query::<&Cooldown>().for_each(w, |v| eat(bytes(v)));
        w.query::<&Flags>().for_each(w, |v| eat(bytes(v)));
        w.query::<&Acc>().for_each(w, |v| eat(bytes(v)));
        eat(&self.results.to_bits().to_le_bytes());
        h
    }
}

/// The largest relative difference between two checksums.
fn diff(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x.0 - y.0).abs() / y.1.max(1.0))
        .fold(0.0, f64::max)
}

fn now_ms() -> f64 {
    thread_local! { static T0: Instant = Instant::now(); }
    T0.with(|t| t.elapsed().as_secs_f64() * 1e3)
}

/// Times `path` on `scen` at `n` entities: 3 warm-up frames, then frames until 2 s have passed
/// (at least 5, at most 200). `make` attaches a fresh script to the World (`None` for the Rust
/// systems). Checks the result against the Rust systems; returns one JSON record.
pub fn measure(
    path: &str,
    scen_name: &str,
    n: usize,
    make: &mut dyn FnMut(&World) -> Option<Box<dyn Script>>,
) -> String {
    let scen = Scenario::parse(scen_name).expect("unknown scenario");
    let mut b = Bench::new(scen, n);
    let mut script = with_world(&b.world, || make(&b.world));
    if let Some(s) = &mut script {
        let systems = with_world(&b.world, || s.systems());
        b.attach(&systems);
    }
    let mut mode = match &mut script {
        Some(s) => Mode::Script(&mut **s),
        None => Mode::Rust,
    };
    // `FRAMES=n` runs exactly n frames, so paths can be compared by their state hashes.
    let fixed: Option<usize> = std::env::var("FRAMES").ok().map(|s| s.parse().unwrap());
    for _ in 0..if fixed.is_some() { 0 } else { 3 } {
        b.frame(&mut mode);
    }
    let start = now_ms();
    let mut samples = Vec::new();
    let (min, max) = fixed.map_or((5, 200), |n| (n, n));
    while samples.len() < max && (samples.len() < min || now_ms() - start < 2000.0) {
        let t = now_ms();
        b.frame(&mut mode);
        samples.push(now_ms() - t);
    }
    let frames = b.frame;
    if std::env::var("PROFILE").is_ok() {
        for s in b.sq.iter().filter(|s| s.ms > 0.0) {
            eprintln!(
                "{path} {scen_name} {n}: {} {:.4} ms per frame",
                s.name,
                s.ms / frames as f64
            );
        }
    }
    let got = b.checksum();
    let hash = b.hash();
    drop(mode);
    drop(script);
    drop(b);
    let mut r = Bench::new(scen, n);
    for _ in 0..frames {
        r.frame(&mut Mode::Rust);
    }
    let err = diff(&got, &r.checksum());
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let list: Vec<String> = samples.iter().map(|s| format!("{s:.4}")).collect();
    format!(
        "{{\"path\":\"{path}\",\"scenario\":\"{scen_name}\",\"n\":{n},\"frames\":{frames},\"ok\":{},\
         \"err\":{err:e},\"hash\":\"{hash:016x}\",\"median\":{:.4},\"samples\":[{}]}}",
        err < 1e-4,
        sorted[sorted.len() / 2],
        list.join(",")
    )
}

/// A runtime binary's `main`: `<bin> <scenario> <scales>` with comma-separated entity counts.
pub fn main_for(path: &str, make: &mut dyn FnMut(&World) -> Option<Box<dyn Script>>) {
    let args: Vec<String> = std::env::args().collect();
    for n in args[2].split(',') {
        println!("{}", measure(path, &args[1], n.parse().unwrap(), make));
    }
}
