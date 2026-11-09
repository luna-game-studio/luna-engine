//! Large-scale ECS scenarios on luna's real ECS (`luna-ecs`).
//!
//! - The worlds: entities spawned into `luna-ecs` archetype tables.
//! - The systems as Rust over typed queries (`for_each_chunk`, `par_for_each`): the floor.
//! - The same systems for script runtimes: one dynamic query per system, run with
//!   `for_each_chunk_raw`; each chunk (a run of rows of one table) goes to the runtime as one call
//!   with a pointer and byte length per term column ([`Script::chunk`]), as luna's module host
//!   hands chunks to modules. Parallel script runs cut chunks into parts of at most 4,096 rows
//!   and run the parts on rayon's pool, one runtime per worker thread, as the module host does.
//! - The host functions scripts call (`get`, `send`, `spawn`, `despawn`), working on the World
//!   and the system's command buffer of the current thread.
//! - Timing, resident memory and the result check: every script run is checked against the Rust
//!   systems run for the same number of frames on a freshly built World.

use std::cell::Cell;

use bench_core::now_ms;
use luna_ecs::{
    Access, ChannelDesc, ChannelId, Commands, Component, ComponentDesc, ComponentId, Entity,
    EventCursor, QueryDesc, QueryState, World, component,
};

component! { pub struct Pos { pub x: f32, pub y: f32, pub z: f32 } }
component! { pub struct Vel { pub x: f32, pub y: f32, pub z: f32 } }
component! { pub struct Health { pub hp: f32, pub max: f32, pub regen: f32 } }
component! { pub struct Cooldown { pub t: f32, pub period: f32 } }
component! { pub struct Target { pub e: Entity } }
component! { pub struct Flags { pub visible: u32, pub spare: u32 } }
component! { pub struct Acc { pub x: f32, pub y: f32, pub z: f32 } }
// The event record: who sent it and an amount.
component! { pub struct Hit { pub e: Entity, pub amount: f32, pub pad: u32 } }

pub const DT: f32 = 1.0 / 60.0;
const STEER_GAIN: f32 = 2.0;
const COHESION: f32 = 0.5;
const BOUND: f32 = 120.0;
const VIEW_R2: f32 = 60.0 * 60.0;
/// Entities 0..8 are the flock's anchors.
const ANCHORS: u32 = 8;
/// The most rows a parallel script part holds, as in luna's module host.
#[cfg(not(target_arch = "wasm32"))]
const PART_ROWS: usize = 4096;
const TAGS: usize = 12;

// Script system ids; the scripts dispatch on them.
pub const INTEGRATE: u32 = 0;
pub const STEER: u32 = 1;
pub const FLOCK: u32 = 2;
pub const BOUNDS: u32 = 3;
pub const CULL: u32 = 4;
pub const REGEN: u32 = 5;
pub const COOLDOWN: u32 = 6;
pub const COUNT: u32 = 7;
pub const RANDOM: u32 = 8;
pub const SEND: u32 = 9;
pub const READ: u32 = 10;
pub const CHURN: u32 = 11;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scenario {
    /// `pos += vel * dt` over two POD columns.
    Integrate,
    /// Eight systems over six components (see [`Scenario::systems`]).
    Frame,
    /// Integrate over this many archetypes.
    Frag(u32),
    /// This percentage of entities read another entity's `Pos` through `get`.
    Random(u32),
    /// This percentage of entities send an event; a second system reads them all.
    Events(u32),
    /// 1% of entities despawned and as many spawned per frame, through deferred commands.
    Spawn,
}

impl Scenario {
    pub fn parse(s: &str) -> Option<Scenario> {
        let num = |p: &str| s.strip_prefix(p).and_then(|n| n.parse().ok());
        Some(match s {
            "integrate" => Scenario::Integrate,
            "frame" | "gc" => Scenario::Frame,
            "spawn" => Scenario::Spawn,
            _ if s.starts_with("frag") => Scenario::Frag(num("frag")?),
            _ if s.starts_with("random") => Scenario::Random(num("random")?),
            _ if s.starts_with("events") => Scenario::Events(num("events")?),
            _ => return None,
        })
    }

    /// The script systems one frame runs, in order.
    pub fn systems(self) -> &'static [u32] {
        match self {
            Scenario::Integrate | Scenario::Frag(_) => &[INTEGRATE],
            Scenario::Frame => &[
                STEER, FLOCK, INTEGRATE, BOUNDS, CULL, REGEN, COOLDOWN, COUNT,
            ],
            Scenario::Random(_) => &[RANDOM],
            Scenario::Events(_) => &[SEND, READ],
            Scenario::Spawn => &[CHURN],
        }
    }

    /// Entities whose `(index + frame) % every == 0` send or churn.
    pub fn every(self) -> u32 {
        match self {
            Scenario::Events(p) => 100 / p,
            _ => 100,
        }
    }
}

/// How a script sees a term's column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View {
    F32,
    U32,
}

/// One term's column for one chunk: `bytes` bytes from `ptr`, written by the system or not.
pub struct Col {
    pub ptr: *mut u8,
    pub bytes: usize,
    pub view: View,
    pub write: bool,
}

/// A script runtime with the systems loaded.
pub trait Script {
    /// Called once per frame before any system runs.
    fn set_frame(&mut self, frame: u32, every: u32);
    /// Runs system `sys` over `n` rows; `cols` follow the system's terms. Returns the system's
    /// result (a count or a sum; 0 for systems without one).
    fn chunk(&mut self, sys: u32, n: usize, cols: &[Col]) -> f64;
}

struct Ids {
    pos: ComponentId,
    vel: ComponentId,
    health: ComponentId,
    cooldown: ComponentId,
    target: ComponentId,
    flags: ComponentId,
    acc: ComponentId,
    tags: Vec<ComponentId>,
    hit: ChannelId,
}

impl Ids {
    fn new(w: &mut World, channel_cap: u32) -> Ids {
        Ids {
            pos: w.register::<Pos>(),
            vel: w.register::<Vel>(),
            health: w.register::<Health>(),
            cooldown: w.register::<Cooldown>(),
            target: w.register::<Target>(),
            flags: w.register::<Flags>(),
            acc: w.register::<Acc>(),
            tags: (0..TAGS)
                .map(|i| {
                    w.register_dynamic(ComponentDesc::opaque(format!("bench::Tag{i}"), 0, 1))
                        .unwrap()
                })
                .collect(),
            hit: w
                .register_channel(ChannelDesc {
                    record: Hit::descriptor(),
                    capacity: channel_cap,
                    payload_bytes: 0,
                })
                .unwrap(),
        }
    }

    /// The terms of a script system: access, byte size per row, view.
    fn terms(&self, w: &World, sys: u32) -> Vec<(Access, usize, View)> {
        use Access::{Entity as E, Read as R, Write as W};
        let list: &[Access] = match sys {
            INTEGRATE => &[W(self.pos), R(self.vel)],
            STEER => &[R(self.target), R(self.pos), W(self.vel)],
            FLOCK => &[R(self.pos), W(self.vel)],
            BOUNDS => &[W(self.pos), W(self.vel)],
            CULL => &[R(self.pos), W(self.flags)],
            REGEN => &[W(self.health)],
            COOLDOWN => &[W(self.cooldown)],
            COUNT => &[R(self.health), R(self.flags)],
            RANDOM => &[R(self.target), W(self.acc)],
            SEND => &[E, R(self.health)],
            CHURN => &[E, R(self.pos), R(self.vel)],
            _ => unreachable!("system {sys} has no query"),
        };
        list.iter()
            .map(|&a| match a {
                E => (a, 8, View::U32),
                R(id) | W(id) => {
                    let u32s = id == self.target || id == self.flags;
                    let size = w.component_desc(id).unwrap().size as usize;
                    (a, size, if u32s { View::U32 } else { View::F32 })
                }
                Access::WriteMarked(_) => unreachable!(),
            })
            .collect()
    }
}

/// The entity spawned `i`-th into a fresh World (ids are handed out in order, generation 1).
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

/// Another entity for entity `i` to follow, spread over the whole World.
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

/// Spawns the scenario's `n` entities into a fresh World.
fn build(scen: Scenario, n: usize) -> (World, Ids) {
    let mut w = World::new();
    let cap = match scen {
        Scenario::Events(p) => (n * p as usize / 100 + 64) as u32,
        _ => 64,
    };
    let ids = Ids::new(&mut w, cap);
    let flags = Flags {
        visible: 0,
        spare: 0,
    };
    for i in 0..n {
        let e = match scen {
            Scenario::Integrate | Scenario::Spawn => w.spawn((pos(i), vel(i))),
            Scenario::Frag(a) => {
                let (p, v) = (pos(i), vel(i));
                let mut parts: Vec<(ComponentId, &[u8])> =
                    vec![(ids.pos, bytes(&p)), (ids.vel, bytes(&v))];
                let arch = i % a as usize;
                parts.extend(
                    (0..TAGS)
                        .filter(|b| arch >> b & 1 == 1)
                        .map(|b| (ids.tags[b], &[][..])),
                );
                w.spawn_raw(&parts).unwrap()
            }
            Scenario::Frame if i % 10 == 0 => w.spawn((
                pos(i),
                vel(i),
                health(i),
                cooldown(i),
                flags,
                Target { e: pick(i, n) },
            )),
            Scenario::Frame => w.spawn((pos(i), vel(i), health(i), cooldown(i), flags)),
            Scenario::Random(p) if i % (100 / p as usize) == 0 => w.spawn((
                pos(i),
                Target { e: pick(i, n) },
                Acc {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
            )),
            Scenario::Random(_) => w.spawn((pos(i),)),
            Scenario::Events(_) => w.spawn((pos(i), health(i))),
        };
        debug_assert_eq!(e, nth(i as u32));
        if i == n - 1 {
            assert_eq!(e, nth(i as u32), "entity ids are not handed out in order");
        }
    }
    (w, ids)
}

// ---- the host functions scripts call ----

/// What the host functions work on during a system run, per thread.
#[derive(Clone, Copy)]
struct HostCx {
    world: *const World,
    cmds: *mut Commands,
    pos: ComponentId,
    hit: ChannelId,
}

thread_local! {
    static CX: Cell<Option<HostCx>> = const { Cell::new(None) };
}

fn cx() -> HostCx {
    CX.with(|c| c.get())
        .expect("host function called outside a system run")
}

fn bits(lo: u32, hi: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

/// `get(entity, Pos)`: a pointer to the entity's `Pos`, valid during the system run.
pub fn host_get(lo: u32, hi: u32) -> Option<*const f32> {
    let cx = cx();
    let e = Entity::from_bits(bits(lo, hi))?;
    // SAFETY: the World outlives the run; systems that call `get` never write `Pos`.
    unsafe { (*cx.world).get_raw(e, cx.pos) }.map(|p| p as *const f32)
}

pub fn host_send(lo: u32, hi: u32, amount: f32) {
    let cx = cx();
    let hit = Hit {
        e: Entity::from_bits(bits(lo, hi)).unwrap(),
        amount,
        pad: 0,
    };
    // SAFETY: the thread's command buffer, alive for the run.
    unsafe { (*cx.cmds).send_event(cx.hit, bytes(&hit), &[]) };
}

pub fn host_despawn(lo: u32, hi: u32) {
    let e = Entity::from_bits(bits(lo, hi)).unwrap();
    // SAFETY: as in `host_send`.
    unsafe { (*cx().cmds).despawn(e) };
}

pub fn host_spawn(p: [f32; 3], v: [f32; 3]) {
    let b = (
        Pos {
            x: p[0],
            y: p[1],
            z: p[2],
        },
        Vel {
            x: v[0],
            y: v[1],
            z: v[2],
        },
    );
    // SAFETY: as in `host_send`.
    unsafe { (*cx().cmds).spawn(b) };
}

// ---- the Rust systems (the floor) ----

#[inline(always)]
fn integrate(p: &mut Pos, v: &Vel) {
    p.x += v.x * DT;
    p.y += v.y * DT;
    p.z += v.z * DT;
}

#[inline(always)]
fn steer(tp: &Pos, p: &Pos, v: &mut Vel) {
    let (dx, dy, dz) = (tp.x - p.x, tp.y - p.y, tp.z - p.z);
    let s = STEER_GAIN * DT / (dx * dx + dy * dy + dz * dz + 1.0).sqrt();
    v.x += dx * s;
    v.y += dy * s;
    v.z += dz * s;
}

#[inline(always)]
fn flock(a: &[Pos; ANCHORS as usize], p: &Pos, v: &mut Vel) {
    let (mut best, mut bi) = (f32::INFINITY, 0);
    for (k, q) in a.iter().enumerate() {
        let (dx, dy, dz) = (q.x - p.x, q.y - p.y, q.z - p.z);
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 < best {
            best = d2;
            bi = k;
        }
    }
    let c = COHESION * DT;
    v.x += (a[bi].x - p.x) * c;
    v.y += (a[bi].y - p.y) * c;
    v.z += (a[bi].z - p.z) * c;
}

#[inline(always)]
fn bound(p: &mut f32, v: &mut f32) {
    if *p > BOUND {
        *p = BOUND;
        *v = -*v;
    } else if *p < -BOUND {
        *p = -BOUND;
        *v = -*v;
    }
}

#[inline(always)]
fn bounds(p: &mut Pos, v: &mut Vel) {
    bound(&mut p.x, &mut v.x);
    bound(&mut p.y, &mut v.y);
    bound(&mut p.z, &mut v.z);
}

#[inline(always)]
fn cull(p: &Pos, f: &mut Flags) {
    f.visible = (p.x * p.x + p.y * p.y + p.z * p.z < VIEW_R2) as u32;
}

#[inline(always)]
fn regen(h: &mut Health) {
    h.hp = (h.hp + h.regen * DT).max(0.0).min(h.max);
}

#[inline(always)]
fn cool(c: &mut Cooldown) {
    let mut t = c.t - DT;
    if t <= 0.0 {
        t += c.period;
    }
    c.t = t;
}

#[inline(always)]
fn counts(h: &Health, f: &Flags) -> bool {
    f.visible != 0 && h.hp < 0.5 * h.max
}

type Q<T> = QueryState<T>;

/// The Rust systems' typed queries.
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
    churn: Q<(Entity, &'static Pos, &'static Vel)>,
}

impl RustQ {
    fn new(w: &mut World) -> RustQ {
        RustQ {
            integ: w.query(),
            steer: w.query(),
            flock: w.query(),
            bounds: w.query(),
            cull: w.query(),
            regen: w.query(),
            cool: w.query(),
            count: w.query(),
            random: w.query(),
            send: w.query(),
            churn: w.query(),
        }
    }
}

/// One script system: its query and its terms' sizes and views.
struct ScriptSys {
    sys: u32,
    query: QueryState<()>,
    terms: Vec<(usize, View, bool)>,
}

/// How frames run.
pub enum Mode<'a> {
    /// The Rust systems, serially or with `par_for_each` on rayon's pool.
    Rust { par: bool },
    /// The script systems on one runtime, chunk by chunk.
    Script(&'a mut dyn Script),
    /// The script systems on rayon's pool, one runtime per worker made by the function.
    ScriptPar(fn() -> Box<dyn Script>),
}

pub struct Bench {
    world: World,
    ids: Ids,
    scen: Scenario,
    frame: u32,
    /// The sum of every system's result over every frame.
    results: f64,
    rq: RustQ,
    sq: Vec<ScriptSys>,
    cursor: EventCursor,
    events: Vec<u8>,
}

impl Bench {
    pub fn new(scen: Scenario, n: usize) -> Bench {
        let (mut world, ids) = build(scen, n);
        let rq = RustQ::new(&mut world);
        let sq = scen
            .systems()
            .iter()
            .filter(|&&s| s != READ)
            .map(|&sys| {
                let terms = ids.terms(&world, sys);
                let desc = QueryDesc {
                    terms: terms.iter().map(|t| t.0).collect(),
                    ..Default::default()
                };
                ScriptSys {
                    sys,
                    query: world.query_dynamic(desc).unwrap(),
                    terms: terms
                        .iter()
                        .map(|&(a, size, view)| (size, view, matches!(a, Access::Write(_))))
                        .collect(),
                }
            })
            .collect();
        let cursor = world.channel_cursor(ids.hit);
        Bench {
            world,
            ids,
            scen,
            frame: 0,
            results: 0.0,
            rq,
            sq,
            cursor,
            events: Vec::new(),
        }
    }

    /// Runs one frame.
    pub fn frame(&mut self, mode: &mut Mode) {
        self.frame += 1;
        let (frame, every) = (self.frame, self.scen.every());
        match mode {
            Mode::Rust { par: false } => self.rust_frame(),
            Mode::Rust { par: true } => self.rust_par_frame(),
            Mode::Script(rt) => {
                rt.set_frame(frame, every);
                for k in 0..self.scen.systems().len() {
                    self.results += self.script_sys(k, &mut **rt);
                }
            }
            Mode::ScriptPar(make) => {
                for k in 0..self.sq.len() {
                    self.results += self.script_sys_par(k, *make);
                }
            }
        }
    }

    fn reader(&self) -> HostCx {
        HostCx {
            world: &self.world,
            cmds: std::ptr::null_mut(),
            pos: self.ids.pos,
            hit: self.ids.hit,
        }
    }

    /// Runs the frame's `k`-th script system serially.
    fn script_sys(&mut self, k: usize, rt: &mut dyn Script) -> f64 {
        let sys = self.scen.systems()[k];
        if sys == READ {
            return self.script_read(rt);
        }
        let mut cmds = self.world.commands();
        CX.with(|c| {
            c.set(Some(HostCx {
                cmds: &mut cmds,
                ..self.reader()
            }))
        });
        let s = self.sq.iter_mut().find(|s| s.sys == sys).unwrap();
        let mut cols = Vec::with_capacity(3);
        let mut out = 0.0;
        s.query.for_each_chunk_raw(&mut self.world, |c| {
            cols.clear();
            cols.extend(
                c.columns
                    .iter()
                    .zip(&s.terms)
                    .map(|(&ptr, &(size, view, write))| Col {
                        ptr,
                        bytes: size * c.len,
                        view,
                        write,
                    }),
            );
            out += rt.chunk(sys, c.len, &cols);
        });
        CX.with(|c| c.set(None));
        if !cmds.is_empty() {
            cmds.apply(&mut self.world);
        }
        out
    }

    /// The event reader for scripts: the host copies every new record into one buffer (as the
    /// `read_events` host function does) and the script reads them as one chunk.
    fn script_read(&mut self, rt: &mut dyn Script) -> f64 {
        self.events.clear();
        if let Ok(it) = self.world.read_events(&mut self.cursor) {
            for ev in it {
                self.events.extend_from_slice(ev.record);
            }
        }
        let n = self.events.len() / size_of::<Hit>();
        if n == 0 {
            return 0.0;
        }
        let ptr = self.events.as_mut_ptr();
        let bytes = self.events.len();
        let cols = [
            Col {
                ptr,
                bytes,
                view: View::U32,
                write: false,
            },
            Col {
                ptr,
                bytes,
                view: View::F32,
                write: false,
            },
        ];
        rt.chunk(READ, n, &cols)
    }

    #[cfg(target_arch = "wasm32")]
    fn script_sys_par(&mut self, _: usize, _: fn() -> Box<dyn Script>) -> f64 {
        unreachable!("wasm32 runs single-threaded")
    }

    /// Runs the `k`-th script system on rayon's pool: chunks cut into parts of at most
    /// `PART_ROWS` rows, each part on a worker's own runtime. Only for systems without commands.
    #[cfg(not(target_arch = "wasm32"))]
    fn script_sys_par(&mut self, k: usize, make: fn() -> Box<dyn Script>) -> f64 {
        use rayon::prelude::*;
        thread_local! {
            static RT: std::cell::RefCell<Option<(Box<dyn Script>, u32)>> = const { std::cell::RefCell::new(None) };
        }
        struct Part(u32, usize, [(*mut u8, usize); 3]);
        // SAFETY: parts cover disjoint rows of tables nobody changes during the run.
        unsafe impl Send for Part {}
        unsafe impl Sync for Part {}
        let (frame, every) = (self.frame, self.scen.every());
        let reader = SendCx(self.reader());
        let s = &mut self.sq[k];
        let mut parts = Vec::new();
        s.query.for_each_chunk_raw(&mut self.world, |c| {
            for start in (0..c.len).step_by(PART_ROWS) {
                let mut cols = [(std::ptr::null_mut(), 0); 3];
                for (i, (&p, &(size, ..))) in c.columns.iter().zip(&s.terms).enumerate() {
                    cols[i] = (p.wrapping_add(start * size), size);
                }
                parts.push(Part(s.sys, (c.len - start).min(PART_ROWS), cols));
            }
        });
        let terms = &s.terms;
        let out: Vec<f64> = parts
            .par_iter()
            .map(|p| {
                CX.with(|c| c.set(Some(reader.get())));
                RT.with(|rt| {
                    let mut rt = rt.borrow_mut();
                    let (rt, at) = rt.get_or_insert_with(|| (make(), 0));
                    if *at != frame {
                        rt.set_frame(frame, every);
                        *at = frame;
                    }
                    let cols: Vec<Col> = terms
                        .iter()
                        .zip(p.2)
                        .map(|(&(_, view, write), (ptr, size))| Col {
                            ptr,
                            bytes: size * p.1,
                            view,
                            write,
                        })
                        .collect();
                    rt.chunk(p.0, p.1, &cols)
                })
            })
            .collect();
        out.iter().sum()
    }

    fn anchors(&self) -> [Pos; ANCHORS as usize] {
        std::array::from_fn(|k| *self.world.get::<Pos>(nth(k as u32)).unwrap())
    }

    fn rust_frame(&mut self) {
        let (frame, every) = (self.frame, self.scen.every());
        let w = &mut self.world;
        let q = &mut self.rq;
        let reader: *const World = w;
        let mut out = 0.0;
        for &sys in self.scen.systems() {
            match sys {
                INTEGRATE => q.integ.for_each_chunk(w, |(p, v)| {
                    for (p, v) in p.iter_mut().zip(v) {
                        integrate(p, v);
                    }
                }),
                STEER => q.steer.for_each_chunk(w, |(t, p, v)| {
                    for ((t, p), v) in t.iter().zip(p).zip(v) {
                        // SAFETY: the system reads `Pos` and writes only `Vel`, as the engine's
                        // chunk reads do.
                        if let Some(tp) = unsafe { (*reader).get::<Pos>(t.e) } {
                            steer(tp, p, v);
                        }
                    }
                }),
                FLOCK => q.flock.for_each_chunk(w, |(p, v)| {
                    // SAFETY: as above.
                    let a: [Pos; ANCHORS as usize] = std::array::from_fn(|k| {
                        *unsafe { (*reader).get::<Pos>(nth(k as u32)) }.unwrap()
                    });
                    for (p, v) in p.iter().zip(v) {
                        flock(&a, p, v);
                    }
                }),
                BOUNDS => q.bounds.for_each_chunk(w, |(p, v)| {
                    for (p, v) in p.iter_mut().zip(v) {
                        bounds(p, v);
                    }
                }),
                CULL => q.cull.for_each_chunk(w, |(p, f)| {
                    for (p, f) in p.iter().zip(f) {
                        cull(p, f);
                    }
                }),
                REGEN => q.regen.for_each_chunk(w, |h| h.iter_mut().for_each(regen)),
                COOLDOWN => q.cool.for_each_chunk(w, |c| c.iter_mut().for_each(cool)),
                COUNT => q.count.for_each_chunk(w, |(h, f)| {
                    out += h.iter().zip(f).filter(|(h, f)| counts(h, f)).count() as f64;
                }),
                RANDOM => q.random.for_each_chunk(w, |(t, a)| {
                    for (t, a) in t.iter().zip(a) {
                        // SAFETY: as above; the system writes only `Acc`.
                        if let Some(p) = unsafe { (*reader).get::<Pos>(t.e) } {
                            a.x += p.x;
                            a.y += p.y;
                            a.z += p.z;
                        }
                    }
                }),
                SEND => {
                    let mut cmds = w.commands();
                    let hit = self.ids.hit;
                    q.send.for_each_chunk(w, |(e, h)| {
                        for (e, h) in e.iter().zip(h) {
                            if (e.index() + frame) % every == 0 {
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
                READ => {
                    if let Ok(it) = w.read_events(&mut self.cursor) {
                        for ev in it {
                            out += f32::from_le_bytes(ev.record[8..12].try_into().unwrap()) as f64;
                        }
                    }
                }
                CHURN => {
                    let mut cmds = w.commands();
                    q.churn.for_each_chunk(w, |(e, p, v)| {
                        for ((e, p), v) in e.iter().zip(p).zip(v) {
                            if (e.index() + frame) % every == 0 {
                                cmds.despawn(*e);
                                let np = Pos {
                                    x: p.x + 1.0,
                                    y: p.y + 1.0,
                                    z: p.z + 1.0,
                                };
                                cmds.spawn((np, *v));
                            }
                        }
                    });
                    cmds.apply(w);
                }
                _ => unreachable!(),
            }
        }
        self.results += out;
    }

    /// The Rust systems with `par_for_each` (only the integrate and frame scenarios).
    fn rust_par_frame(&mut self) {
        assert!(matches!(self.scen, Scenario::Integrate | Scenario::Frame));
        let a = self.anchors();
        let w = &mut self.world;
        let q = &mut self.rq;
        let reader = SendCx(HostCx {
            world: w,
            cmds: std::ptr::null_mut(),
            pos: self.ids.pos,
            hit: self.ids.hit,
        });
        let mut out = 0.0;
        for &sys in self.scen.systems() {
            match sys {
                INTEGRATE => q.integ.par_for_each(w, |(mut p, v)| integrate(&mut p, v)),
                STEER => q.steer.par_for_each(w, |(t, p, mut v)| {
                    // SAFETY: as in `rust_frame`.
                    if let Some(tp) = unsafe { (*reader.get().world).get::<Pos>(t.e) } {
                        steer(tp, p, &mut v);
                    }
                }),
                FLOCK => q.flock.par_for_each(w, |(p, mut v)| flock(&a, p, &mut v)),
                BOUNDS => q
                    .bounds
                    .par_for_each(w, |(mut p, mut v)| bounds(&mut p, &mut v)),
                CULL => q.cull.par_for_each(w, |(p, mut f)| cull(p, &mut f)),
                REGEN => q.regen.par_for_each(w, |mut h| regen(&mut h)),
                COOLDOWN => q.cool.par_for_each(w, |mut c| cool(&mut c)),
                // A count has no parallel form in the typed API; it reads two columns only.
                COUNT => q.count.for_each_chunk(w, |(h, f)| {
                    out += h.iter().zip(f).filter(|(h, f)| counts(h, f)).count() as f64;
                }),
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
        s[6] = (
            self.results + w.entity_count() as f64,
            self.results.abs() + w.entity_count() as f64,
        );
        s
    }
}

#[derive(Clone, Copy)]
struct SendCx(HostCx);
// SAFETY: the World pointer is only read, while the run keeps the World borrowed.
unsafe impl Send for SendCx {}
unsafe impl Sync for SendCx {}
impl SendCx {
    fn get(&self) -> HostCx {
        self.0
    }
}

/// The largest relative difference between two checksums.
fn diff(a: &[(f64, f64)], b: &[(f64, f64)]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x.0 - y.0).abs() / y.1.max(1.0))
        .fold(0.0, f64::max)
}

/// Resident and peak resident memory of the process in KiB (Linux), else zeros.
pub fn rss_kib() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let get = |k: &str| {
        s.lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
            .unwrap_or(0)
    };
    (get("VmRSS:"), get("VmHWM:"))
}

/// Frame counts: warm-up frames, then timed frames until `budget_ms` (at least `min`, at
/// most `max`). The `gc` run takes 30 warm-up and exactly 300 timed frames.
pub struct Plan {
    pub warm: usize,
    pub min: usize,
    pub max: usize,
    pub budget_ms: f64,
}

impl Plan {
    pub fn for_run(gc: bool) -> Plan {
        if gc {
            Plan {
                warm: 30,
                min: 300,
                max: 300,
                budget_ms: 0.0,
            }
        } else {
            Plan {
                warm: 3,
                min: 5,
                max: 200,
                budget_ms: 2000.0,
            }
        }
    }
}

/// Times `path` on `scen` at `n` entities and checks it against the Rust systems. Returns one
/// JSON record.
pub fn measure(path: &str, scen_name: &str, n: usize, mode: &mut Mode) -> String {
    let scen = Scenario::parse(scen_name).expect("unknown scenario");
    let plan = Plan::for_run(scen_name == "gc");
    let t0 = now_ms();
    let mut b = Bench::new(scen, n);
    let build_ms = now_ms() - t0;
    for _ in 0..plan.warm {
        b.frame(mode);
    }
    let start = now_ms();
    let mut samples = Vec::new();
    while samples.len() < plan.max
        && (samples.len() < plan.min || now_ms() - start < plan.budget_ms)
    {
        let t = now_ms();
        b.frame(mode);
        samples.push(now_ms() - t);
    }
    let (rss, hwm) = rss_kib();
    let frames = b.frame;
    let got = b.checksum();
    drop(b);
    let (ok, err, reference) = if matches!(mode, Mode::Rust { par: false }) {
        (true, 0.0, "is the reference")
    } else {
        let mut r = Bench::new(scen, n);
        for _ in 0..frames {
            r.frame(&mut Mode::Rust { par: false });
        }
        let e = diff(&got, &r.checksum());
        (e < 1e-4, e, "checked against the Rust systems")
    };
    let list: Vec<String> = samples.iter().map(|s| format!("{s:.4}")).collect();
    format!(
        "{{\"path\":\"{path}\",\"scenario\":\"{scen_name}\",\"n\":{n},\"frames\":{frames},\"warm\":{},\
         \"ok\":{ok},\"err\":{err:e},\"note\":\"{reference}\",\"build_ms\":{build_ms:.1},\
         \"rss_kib\":{rss},\"hwm_kib\":{hwm},\"samples\":[{}]}}",
        plan.warm,
        list.join(",")
    )
}

/// Runs `scenario` at each scale in `scales` (comma-separated entity counts) and prints the
/// records. A native runtime binary's `main`: `<bin> <scenario> <scales>`.
#[cfg(not(target_arch = "wasm32"))]
pub fn main_for(path: &str, mut mode: Mode) {
    let args: Vec<String> = std::env::args().collect();
    let (scen, scales) = (&args[1], &args[2]);
    rayon::ThreadPoolBuilder::new()
        .num_threads(12)
        .build_global()
        .ok();
    for n in scales.split(',') {
        println!("{}", measure(path, scen, n.parse().unwrap(), &mut mode));
    }
}
