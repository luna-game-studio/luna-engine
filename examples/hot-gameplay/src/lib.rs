//! `game.combat` as a hot module: the data contract and systems of the static module
//! `luna-example-gameplay`, built against `luna-abi` only. Its manifest is
//! `combat.luna`.
//!
//! Both systems run once per fixed step on the one row of the `luna-ecs::FixedTime` query (the
//! `luna.core` singleton), read the step's records from their channels, look entities up with
//! `get` and write through commands. Its statics are caches: ids looked up again at every load,
//! and channel cursors that only skip records already read; a record counts only in the step it
//! was sent in, so a cursor lost to a reload reads nothing twice.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use luna_abi::{Chunk, Field, Host, HotModule, Query, System, Term, bytes_of, status};

const HEALTH: &str = "luna-example-gameplay::Health";
const ZONE: &str = "luna-example-gameplay::DamageZone";
const INSIDE: &str = "luna-example-gameplay::Inside";
const HIT: &str = "luna-example-gameplay::HitEvent";
const TAGS: &str = "luna-logic::Tags";
const TRIGGER: &str = "luna-physics-module::TriggerEvent";
const FIRED: &str = "luna-logic::TimerFired";

#[repr(C)]
#[derive(Clone, Copy)]
struct Health {
    current: f32,
    _max: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DamageZone {
    damage: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Inside {
    count: u32,
    missed: u32,
    entities: [u64; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HitEvent {
    target: u64,
    source: u64,
    amount: f32,
    health: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TriggerEvent {
    step: u64,
    sensor: u64,
    other: u64,
    _sub_shape_other: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TimerFired {
    entity: u64,
    count: u32,
    _fired: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Tags {
    count: u32,
    ids: [u32; 15],
}

/// The leading fields of `luna-ecs::FixedTime`; only row 0 of its column is read.
#[repr(C)]
#[derive(Clone, Copy)]
struct FixedTime {
    _dt: f64,
    step: u64,
}

const TRACK: u32 = 0;
const DAMAGE: u32 = 1;

static HEALTH_ID: AtomicU32 = AtomicU32::new(0);
static ZONE_ID: AtomicU32 = AtomicU32::new(0);
static INSIDE_ID: AtomicU32 = AtomicU32::new(0);
static TAGS_ID: AtomicU32 = AtomicU32::new(0);
static HIT_CH: AtomicU32 = AtomicU32::new(0);
static TRIGGER_CH: AtomicU32 = AtomicU32::new(0);
static FIRED_CH: AtomicU32 = AtomicU32::new(0);
static DAMAGEABLE: AtomicU32 = AtomicU32::new(0);
static TRIGGER_CURSOR: AtomicU64 = AtomicU64::new(0);
static FIRED_CURSOR: AtomicU64 = AtomicU64::new(0);

fn id(a: &AtomicU32) -> u32 {
    a.load(Ordering::Relaxed)
}

fn field<'a>(name: &'a str, offset: usize, kind: &'a str, count: u32) -> Field<'a> {
    Field {
        name,
        offset,
        kind,
        count,
        hint: "",
    }
}

fn component<T>(name: &str, fields: &[Field], flags: &[&str]) -> String {
    luna_abi::component_json_flags(name, size_of::<T>(), align_of::<T>(), fields, flags)
}

/// A plain value read from bytes of its size.
fn read<T: Copy>(bytes: &[u8]) -> T {
    assert_eq!(bytes.len(), size_of::<T>());
    // SAFETY: `T` is plain data and `bytes` holds exactly one.
    unsafe { (bytes.as_ptr() as *const T).read_unaligned() }
}

/// Component `c` of `e`; `None` if `e` lacks it.
fn get<T: Copy>(host: Host, e: u64, c: u32) -> Result<Option<T>, i32> {
    let mut buf = vec![0; size_of::<T>()];
    match host.get(e, c, &mut buf) {
        Ok(()) => Ok(Some(read(&buf))),
        Err(status::NOT_FOUND) => Ok(None),
        Err(s) => Err(s),
    }
}

/// The records of `channel` sent in fixed step `step`, from `cursor` on.
fn records<T: Copy>(
    host: Host,
    channel: u32,
    cursor: &AtomicU64,
    step: u64,
) -> Result<Vec<T>, i32> {
    let mut at = cursor.load(Ordering::Relaxed);
    let events = host.read_events(channel, &mut at)?;
    cursor.store(at, Ordering::Relaxed);
    Ok(events
        .iter()
        .filter(|e| e.step == step)
        .map(|e| read(&e.record))
        .collect())
}

/// Follows the step's trigger records into each zone's `Inside`.
fn track(host: Host, step: u64) -> Result<(), i32> {
    let damageable = id(&DAMAGEABLE);
    let mut changed: Vec<(u64, Inside)> = Vec::new();
    for ev in records::<TriggerEvent>(host, id(&TRIGGER_CH), &TRIGGER_CURSOR, step)? {
        let tagged = get::<Tags>(host, ev.other, id(&TAGS_ID))?
            .is_some_and(|t| t.ids[..t.count.min(15) as usize].contains(&damageable));
        if !tagged {
            continue;
        }
        let at = match changed.iter().position(|c| c.0 == ev.sensor) {
            Some(i) => i,
            None => {
                if get::<DamageZone>(host, ev.sensor, id(&ZONE_ID))?.is_none() {
                    continue;
                }
                // A zone without an `Inside` gets one.
                let set = get::<Inside>(host, ev.sensor, id(&INSIDE_ID))?;
                changed.push((ev.sensor, set.unwrap_or_default()));
                changed.len() - 1
            }
        };
        let set = &mut changed[at].1;
        let n = set.count as usize;
        let i = set.entities[..n].iter().position(|&e| e == ev.other);
        match (ev.kind == 0, i) {
            (true, None) if n < set.entities.len() => {
                set.entities[n] = ev.other;
                set.count += 1;
            }
            (true, None) => set.missed += 1,
            (false, Some(i)) => {
                set.entities.copy_within(i + 1..n, i);
                set.entities[n - 1] = 0;
                set.count -= 1;
            }
            _ => {}
        }
    }
    for (zone, set) in &changed {
        // SAFETY: `Inside` has no padding.
        host.insert(*zone, id(&INSIDE_ID), unsafe { bytes_of(set) })?;
    }
    Ok(())
}

/// Damages what each zone whose timer fired this step holds, one `HitEvent` per hit.
fn apply_damage(host: Host, step: u64) -> Result<(), i32> {
    let mut hurt: Vec<(u64, Health)> = Vec::new();
    for ev in records::<TimerFired>(host, id(&FIRED_CH), &FIRED_CURSOR, step)? {
        let zone = get::<DamageZone>(host, ev.entity, id(&ZONE_ID))?;
        let set = get::<Inside>(host, ev.entity, id(&INSIDE_ID))?;
        let (Some(zone), Some(set)) = (zone, set) else {
            continue;
        };
        let amount = zone.damage * ev.count as f32;
        for &target in &set.entities[..set.count as usize] {
            let at = match hurt.iter().position(|h| h.0 == target) {
                Some(i) => i,
                None => match get::<Health>(host, target, id(&HEALTH_ID))? {
                    Some(h) => {
                        hurt.push((target, h));
                        hurt.len() - 1
                    }
                    None => continue,
                },
            };
            let h = &mut hurt[at].1;
            h.current = (h.current - amount).max(0.0);
            let hit = HitEvent {
                target,
                source: ev.entity,
                amount,
                health: h.current,
            };
            // SAFETY: `HitEvent` has no padding.
            host.send_event(id(&HIT_CH), unsafe { bytes_of(&hit) }, &[])?;
        }
    }
    for (target, h) in &hurt {
        // SAFETY: `Health` has no padding.
        host.insert(*target, id(&HEALTH_ID), unsafe { bytes_of(h) })?;
    }
    Ok(())
}

/// One row per fixed step: the `luna.core` singleton, the only holder of `FixedTime`.
fn once_per_step() -> Query<'static> {
    Query {
        terms: &[Term::Read("luna-ecs::FixedTime")],
        ..Default::default()
    }
}

struct CombatModule;

impl HotModule for CombatModule {
    fn load(host: Host) -> Result<(), i32> {
        let f32s = |names: &'static [&'static str]| -> Vec<Field<'static>> {
            names
                .iter()
                .enumerate()
                .map(|(i, n)| field(n, 4 * i, "f32", 1))
                .collect()
        };
        let health = component::<Health>(HEALTH, &f32s(&["current", "max"]), &["rollback"]);
        HEALTH_ID.store(host.register_component(&health)?, Ordering::Relaxed);
        let zone = component::<DamageZone>(ZONE, &f32s(&["damage"]), &[]);
        ZONE_ID.store(host.register_component(&zone)?, Ordering::Relaxed);
        let inside = component::<Inside>(
            INSIDE,
            &[
                field("count", 0, "u32", 1),
                field("missed", 4, "u32", 1),
                field("entities", 8, "entity", 8),
            ],
            &["output", "rollback"],
        );
        INSIDE_ID.store(host.register_component(&inside)?, Ordering::Relaxed);
        let hit = component::<HitEvent>(
            HIT,
            &[
                field("target", 0, "entity", 1),
                field("source", 8, "entity", 1),
                field("amount", 16, "f32", 1),
                field("health", 20, "f32", 1),
            ],
            &[],
        );
        HIT_CH.store(
            host.register_channel(&luna_abi::channel_json(&hit, 4096, 0))?,
            Ordering::Relaxed,
        );
        TAGS_ID.store(host.component_id(TAGS)?, Ordering::Relaxed);
        TRIGGER_CH.store(host.channel_id(TRIGGER)?, Ordering::Relaxed);
        FIRED_CH.store(host.channel_id(FIRED)?, Ordering::Relaxed);
        DAMAGEABLE.store(host.intern("combat.damageable")?, Ordering::Relaxed);

        let track = System {
            name: "game.combat.track",
            stage: "fixed",
            after: &["luna.physics.events"],
            query: once_per_step(),
            reads: &[TAGS, ZONE, INSIDE],
            writes: &[INSIDE],
            reads_events: &[TRIGGER],
            ..Default::default()
        };
        host.register_system(&track.to_json(), TRACK)?;
        let damage = System {
            name: "game.combat.apply_damage",
            stage: "fixed",
            query: once_per_step(),
            reads: &[ZONE, INSIDE, HEALTH],
            writes: &[HEALTH],
            reads_events: &[FIRED],
            sends: &[HIT],
            ..Default::default()
        };
        host.register_system(&damage.to_json(), DAMAGE)
    }

    fn run_chunk(system: u32, chunk: Chunk<'_>) -> Result<(), i32> {
        // SAFETY: both queries are (`luna-ecs::FixedTime`), whose leading fields these are.
        let Some(time) = unsafe { chunk.column::<FixedTime>(0) }.first() else {
            return Ok(());
        };
        match system {
            TRACK => track(chunk.host, time.step),
            DAMAGE => apply_damage(chunk.host, time.step),
            _ => Err(status::NOT_FOUND),
        }
    }

    fn invoke(_: u32, _: Host, _: &str) -> Result<(), i32> {
        Err(status::NOT_FOUND)
    }
}

luna_abi::luna_module!(
    CombatModule,
    manifest = "combat.luna",
    docs = [
        "docs/combat.luna",
        "docs/damage_zone.md",
        "docs/damage_zone.zh-Hans.md"
    ]
);
