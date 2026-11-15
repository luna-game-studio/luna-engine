//! The `luna.logic` module: gameplay building blocks as POD data.
//!
//! - **Timers** ([`Timer`]): ticked by `luna.logic.timers` in `Fixed`, before `fixed.gameplay`;
//!   firing sends [`TimerFired`].
//! - **State machines** ([`StateMachine`], [`StateMachineDef`], [`Transition`]): evaluated by
//!   `luna.logic.states` in `Fixed`, after the timers and before `fixed.gameplay`; every change
//!   sends [`StateChanged`].
//! - **App states**: the state machine on the `luna.logic` singleton, evaluated by
//!   `luna.logic.app_state` in `PreUpdate` ([`set_app_state`], [`app_state`]); leaving a state
//!   despawns the entities [`StateScoped`] to it.
//! - **Tags** ([`Tags`], [`TagQuery`]): symbols on an entity, queried by subtree.
//! - **Randomness** ([`Rng`]): xoshiro128** on the `luna.logic` singleton or on an entity.
//!
//! Everything is POD components and channel records with descriptors, so C, hot modules and
//! agents use it through the Registry.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

mod rng;
mod state;
mod tags;
mod timer;

pub use rng::*;
pub use state::*;
pub use tags::*;
pub use timer::*;

use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{
    CORE, ChannelDesc, Component, Entity, FIXED_ANCHOR, FixedTime, QueryState, Registry, Stage,
    SystemDesc,
};

/// Name of the logic module and of its singleton.
pub const LOGIC: &str = "luna.logic";

/// Records each channel keeps.
const CHANNEL_CAPACITY: u32 = 1 << 16;

pub struct LogicModule;

#[cfg(feature = "module")]
impl Module for LogicModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(LOGIC, env!("CARGO_PKG_VERSION")).docs_dir("crates/luna-logic/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let mut files = luna_app::doc_files!(
            "crates/luna-logic/docs/state_machine.md",
            "crates/luna-logic/docs/state_machine.zh-Hans.md",
            "crates/luna-logic/docs/timer.md",
            "crates/luna-logic/docs/timer.zh-Hans.md",
        );
        files.push((
            "crates/luna-logic/docs/logic.luna",
            include_str!("../docs/logic.luna"),
        ));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let w = ctx.registry();
        w.register::<Timer>();
        w.register::<StateMachine>();
        w.register::<StateMachineDef>();
        w.register::<Transition>();
        w.register::<StateScoped>();
        w.register::<Tags>();
        w.register_blob(TAGS_BLOB);
        w.register::<Rng>();
        let fixed_time = w.register::<FixedTime>();
        let fired = w.register_channel(channel::<TimerFired>())?;
        let changed = w.register_channel(channel::<StateChanged>())?;
        let mut watch = Watch::new(w, STATE_CURSORS_BLOB);
        let mut machines = w.query::<(Entity, &StateMachine)>();

        let timers = SystemDesc {
            labels: vec!["luna.logic.timers".into()],
            before: vec![FIXED_ANCHOR.into()],
            reads: vec![fixed_time],
            sends: vec![fired],
            parallel: true,
            ..SystemDesc::new("luna.logic.timers", Stage::Fixed)
        };
        ctx.system(
            timers,
            move |w, q: &mut QueryState<(Entity, &mut Timer)>| {
                let dt = fixed_dt(w);
                q.for_each_sys_with_commands(w, |cmds, (entity, mut t)| {
                    // Checked through a read so idle timers are not marked changed.
                    if t.flags & (TIMER_PAUSED | TIMER_DONE) != 0 {
                        return;
                    }
                    let count = t.tick(dt);
                    if count > 0 {
                        let rec = TimerFired {
                            entity,
                            count,
                            fired: t.fired,
                        };
                        cmds.send_event(fired, record_bytes(&rec), &[]);
                    }
                });
            },
        )?;

        // Exclusive: definitions name the channels it reads, so they cannot be declared.
        let states = SystemDesc {
            labels: vec!["luna.logic.states".into()],
            after: vec!["luna.logic.timers".into()],
            before: vec![FIXED_ANCHOR.into()],
            parallel: true,
            exclusive: true,
            ..SystemDesc::new("luna.logic.states", Stage::Fixed)
        };
        ctx.system(
            states,
            move |w, q: &mut QueryState<(Entity, &mut StateMachine)>| {
                let mut seen = watch.gather(w);
                let step = fixed_step(w);
                let app = w.find_singleton(LOGIC);
                if seen.reads_entities() {
                    // Tag and field conditions read the Registry, which the row ranges cannot.
                    let mut probe = Vec::new();
                    machines.for_each(w, |(e, &m)| {
                        if Some(e) != app && seen.wants_probe(&m) {
                            probe.push((e, m));
                        }
                    });
                    seen.probe(w, &probe);
                }
                q.for_each_sys_with_commands(w, |cmds, (entity, mut m)| {
                    if Some(entity) == app {
                        return;
                    }
                    if let Some(to) = seen.choose(entity, &m) {
                        let from = m.enter(to, step);
                        let rec = StateChanged { entity, from, to };
                        cmds.send_event(changed, record_bytes(&rec), &[]);
                    }
                });
            },
        )?;

        let w = ctx.registry();
        let logic = w.singleton(LOGIC);
        if w.get::<StateMachine>(logic).is_none() {
            w.insert(logic, (StateMachine::default(),));
        }
        if w.get::<Rng>(logic).is_none() {
            w.insert(logic, (Rng::seeded(0),));
        }
        let mut watch = Watch::new(w, APP_STATE_CURSORS_BLOB);
        let mut scoped = w.query::<(Entity, &StateScoped)>();
        let app_state = SystemDesc {
            labels: vec!["luna.logic.app_state".into()],
            exclusive: true,
            ..SystemDesc::new("luna.logic.app_state", Stage::PreUpdate)
        };
        ctx.system(app_state, move |w, _: &mut QueryState<()>| {
            let mut seen = watch.gather(w);
            let Some(logic) = w.find_singleton(LOGIC) else {
                return;
            };
            let Some(&m) = w.get::<StateMachine>(logic) else {
                return;
            };
            seen.probe(w, &[(logic, m)]);
            let Some(to) = seen.choose(logic, &m) else {
                return;
            };
            let step = fixed_step(w);
            let from = w.get_mut::<StateMachine>(logic).unwrap().enter(to, step);
            let rec = StateChanged {
                entity: logic,
                from,
                to,
            };
            w.send_event(changed, record_bytes(&rec), &[])
                .expect("StateChanged records fit their channel");
            let mut left = Vec::new();
            scoped.for_each(w, |(e, s)| {
                if s.state == from {
                    left.push(e)
                }
            });
            for e in left {
                w.despawn(e);
            }
        })?;
        Ok(())
    }
}

fn channel<T: Component>() -> ChannelDesc {
    ChannelDesc {
        record: T::descriptor(),
        capacity: CHANNEL_CAPACITY,
        payload_bytes: 0,
    }
}

/// The current fixed step.
fn fixed_step(registry: &Registry) -> u64 {
    registry
        .find_singleton(CORE)
        .and_then(|c| registry.get::<FixedTime>(c))
        .map_or(0, |f| f.step)
}

/// The fixed step's length in seconds.
fn fixed_dt(registry: &Registry) -> f32 {
    registry
        .find_singleton(CORE)
        .and_then(|c| registry.get::<FixedTime>(c))
        .map_or(FixedTime::default().dt, |f| f.dt) as f32
}

/// The bytes of a channel record. Only for records without padding.
fn record_bytes<T: Component>(v: &T) -> &[u8] {
    // SAFETY: `T` is plain `repr(C)` data and the records passed here have no padding bytes.
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}

/// A record read back from its channel bytes.
fn read_record<T: Component>(b: &[u8]) -> T {
    assert_eq!(b.len(), size_of::<T>(), "record size of `{}`", T::NAME);
    // SAFETY: `T` is plain data valid for the bytes of a record of its own channel.
    unsafe { (b.as_ptr() as *const T).read_unaligned() }
}
