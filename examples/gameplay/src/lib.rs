//! `game.combat`, an example gameplay module: damage zones.
//!
//! A zone is a physics sensor with a [`DamageZone`] and a repeating `luna-logic::Timer`
//! (`damage_zone.scene.toml` is one as a scene file); the module gives it an [`Inside`]. Every
//! entity tagged `combat.damageable` with a [`Health`] that stands inside a zone loses `damage`
//! health each time the zone's timer fires, and a [`HitEvent`] records the hit.
//!
//! - `game.combat.track` (`Fixed`, after `luna.physics.events`) follows the step's
//!   `TriggerEvent`s into each zone's [`Inside`], adding it to a zone without one.
//! - `game.combat.apply_damage` (`Fixed`, at `fixed.gameplay`) reads the step's `TimerFired`
//!   records, damages what each firing zone holds and sends a [`HitEvent`] per hit.
//!
//! The hot module `luna-example-hot-gameplay` and the C program `gameplay.c` of `luna-capi`
//! register the same names and systems.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

use luna_app::{DocFile, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{
    ChannelDesc, Component, Entity, EventCursor, QueryState, Registry, Stage, SystemDesc, component,
};
use luna_logic::{Tags, TimerFired};
use luna_physics_module::TriggerEvent;

/// The tag that makes an entity take damage in zones.
pub const DAMAGEABLE: &str = "combat.damageable";
/// How many entities a zone's [`Inside`] holds.
pub const INSIDE_MAX: usize = 8;

component! {
    /// Health of a damageable entity; never below zero.
    pub struct Health { pub current: f32, pub max: f32 }
    flags: ROLLBACK
}

component! {
    /// Makes a sensor a damage zone: `damage` per firing of the zone's timer.
    pub struct DamageZone { pub damage: f32 }
}

component! {
    /// The damageable entities inside a zone, the first `count` of `entities`; `missed` counts
    /// those that entered while it was full and are not tracked.
    #[derive(Default)]
    pub struct Inside { pub count: u32, pub missed: u32, pub entities: [Option<Entity>; INSIDE_MAX] }
    flags: OUTPUT | ROLLBACK
}

component! {
    /// A zone hit `target` for `amount`, leaving it `health`.
    pub struct HitEvent { pub target: Entity, pub source: Entity, pub amount: f32, pub health: f32 }
}

impl Inside {
    pub fn iter(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entities[..self.count as usize]
            .iter()
            .flatten()
            .copied()
    }

    pub fn insert(&mut self, e: Entity) {
        if self.iter().any(|x| x == e) {
            return;
        }
        match self.entities.get_mut(self.count as usize) {
            Some(slot) => {
                *slot = Some(e);
                self.count += 1;
            }
            None => self.missed += 1,
        }
    }

    pub fn remove(&mut self, e: Entity) {
        let n = self.count as usize;
        if let Some(i) = self.entities[..n].iter().position(|&x| x == Some(e)) {
            self.entities.copy_within(i + 1..n, i);
            self.entities[n - 1] = None;
            self.count -= 1;
        }
    }
}

pub struct CombatModule;

#[cfg(feature = "module")]
impl Module for CombatModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("game.combat", env!("CARGO_PKG_VERSION"))
            .requires("luna.physics", "^0.1")
            .requires("luna.logic", "^0.1")
            .contract_components(&[Health::NAME, DamageZone::NAME, Inside::NAME])
            .contract_channels(&[HitEvent::NAME])
            .docs_dir("examples/gameplay/docs")
    }

    fn docs(&self) -> Vec<DocFile> {
        let mut files = luna_app::doc_files!(
            "examples/gameplay/docs/damage_zone.md",
            "examples/gameplay/docs/damage_zone.zh-Hans.md",
        );
        files.push((
            "examples/gameplay/docs/combat.luna",
            include_str!("../docs/combat.luna"),
        ));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let w = ctx.registry();
        let health = w.register::<Health>();
        let zone = w.register::<DamageZone>();
        let inside = w.register::<Inside>();
        let tags = w.component_id::<Tags>().expect("luna.logic registers Tags");
        let hits = w.register_channel(ChannelDesc {
            record: HitEvent::descriptor(),
            capacity: 4096,
            payload_bytes: 0,
        })?;
        let damageable = w.intern(DAMAGEABLE);
        let triggers = channel(w, TriggerEvent::NAME);
        let fired = channel(w, TimerFired::NAME);
        let mut trigger_cursor = w.channel_cursor(triggers);
        let mut fired_cursor = w.channel_cursor(fired);

        // Membership follows trigger edges, never a scan of all entities.
        let track = SystemDesc {
            after: vec!["luna.physics.events".into()],
            reads: vec![tags, zone],
            writes: vec![inside],
            reads_events: vec![triggers],
            ..SystemDesc::new("game.combat.track", Stage::Fixed)
        };
        ctx.system(track, move |w, _: &mut QueryState<()>| {
            for ev in records::<TriggerEvent>(w, &mut trigger_cursor) {
                let tagged = w.get::<Tags>(ev.other).is_some_and(|t| t.has(damageable));
                if !tagged || w.get::<DamageZone>(ev.sensor).is_none() {
                    continue;
                }
                let mut set = w.get::<Inside>(ev.sensor).copied().unwrap_or_default();
                if ev.kind == TriggerEvent::ENTERED {
                    set.insert(ev.other)
                } else {
                    set.remove(ev.other)
                }
                w.insert(ev.sensor, (set,));
            }
        })?;

        // Damage on the zone's timer; hits are intents, the applied damage is data.
        let apply = SystemDesc {
            reads: vec![zone, inside],
            writes: vec![health],
            reads_events: vec![fired],
            sends: vec![hits],
            ..SystemDesc::new("game.combat.apply_damage", Stage::Fixed)
        };
        ctx.system(apply, move |w, _: &mut QueryState<()>| {
            for ev in records::<TimerFired>(w, &mut fired_cursor) {
                let (Some(z), Some(&set)) =
                    (w.get::<DamageZone>(ev.entity), w.get::<Inside>(ev.entity))
                else {
                    continue;
                };
                let amount = z.damage * ev.count as f32;
                for target in set.iter() {
                    let Some(h) = w.get_mut::<Health>(target) else {
                        continue;
                    };
                    h.current = (h.current - amount).max(0.0);
                    let hit = HitEvent {
                        target,
                        source: ev.entity,
                        amount,
                        health: h.current,
                    };
                    w.send_event(hits, bytes_of(&hit), &[])
                        .expect("a hit fits its channel");
                }
            }
        })?;
        Ok(())
    }
}

fn channel(w: &Registry, name: &str) -> luna_ecs::ChannelId {
    w.channel_id(name)
        .unwrap_or_else(|| panic!("a required module registers the `{name}` channel"))
}

/// The records after `cursor`, which moves past them; dropped ones are skipped.
fn records<T: Component>(w: &Registry, cursor: &mut EventCursor) -> Vec<T> {
    let events = match w.read_events(cursor) {
        Ok(events) => events,
        Err(_) => w
            .read_events(cursor)
            .expect("the cursor is at the oldest event"),
    };
    // SAFETY: a channel's records are its record type's bytes.
    events
        .map(|e| unsafe { (e.record.as_ptr() as *const T).read_unaligned() })
        .collect()
}

/// The bytes of a record without padding.
fn bytes_of<T: Component>(v: &T) -> &[u8] {
    // SAFETY: `T` is plain `repr(C)` data; the records sent here have no padding bytes.
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}
