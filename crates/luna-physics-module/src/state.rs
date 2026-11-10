//! The simulation state as Registry data. A state is the bytes of [`save_state`]: the settings the
//! world was made with, how to make the cache again so the state fits it (each object's body ids,
//! the body poses each joint was made at, the constraint and vehicle orders), the contact pairs
//! that began and did not end, then `PhysicsWorld::save_state` and the characters' states.
//!
//! The module leaves its state as the blob [`STATE_BLOB`] on the `luna.physics` singleton when it
//! unloads and on `physics.state.save` (until the next step); loading it, or finding the Registry
//! restored with that blob, makes the cache again from the components and restores the state:
//! the simulation continues bit for bit. Without the blob the cache is made from the components
//! alone (cold). Named states are child entities of the singleton.

use std::collections::BTreeMap;

use luna_ecs::{Entity, Registry, component};
use luna_physics::body::BodyId;
use luna_physics::constraints::Constraint;
use luna_physics::math::Vec3A;
use luna_physics::settings::PhysicsSettings;
use luna_physics::state::{StateRecorder, StateRecorderState};
use luna_physics::stream::{StreamIn, StreamOut, StreamReader};
use luna_platform::log;

use crate::events::Open;
use crate::{
    MAX_BODIES, PHYSICS, Physics, PhysicsLayerTable, character, objects, sync_in, vehicle,
};

/// The blob holding a state: on the `luna.physics` singleton while the module is unloaded (and
/// after `physics.state.save` until the next step), and on each named state's entity.
pub const STATE_BLOB: &str = "luna-physics-module::state";

const FORMAT: u32 = 1;

component! {
    /// A state saved by `physics.state.save` under a name: a child entity of the `luna.physics`
    /// singleton holding the state as the blob [`STATE_BLOB`]. `name` is the name's symbol.
    pub struct PhysicsSavedState {
        pub name: u32,
    }
}

component! {
    /// On the `luna.physics` singleton while the module's cache was made from this Registry. It is
    /// transient, so a Registry restore drops it and the module makes its cache again.
    pub struct PhysicsCacheMark {}
    flags: TRANSIENT
}

/// A state read back.
pub(crate) struct Saved {
    max_bodies: u32,
    collision_steps: u32,
    paused: bool,
    steps: u64,
    gravity: Vec3A,
    settings: PhysicsSettings,
    /// The body ids each object had, in the order making it creates them.
    ids: BTreeMap<Entity, Vec<BodyId>>,
    /// The states of each joint's bodies when the joint was made.
    made_at: BTreeMap<Entity, Vec<u8>>,
    /// The constraints in list order, as (object entity, index among its constraints).
    constraints: Vec<(u64, u32)>,
    /// The vehicles in step listener order.
    vehicles: Vec<u64>,
    open: Open,
    /// `PhysicsWorld::save_state` and the characters' states.
    sim: Vec<u8>,
}

/// The integer settings, whose values decide how much work a step does.
fn settings_fit(s: &PhysicsSettings) -> bool {
    (1..=255).contains(&s.num_velocity_steps)
        && s.num_position_steps <= 255
        && (1..=1 << 20).contains(&s.max_in_flight_body_pairs)
        && (1..=1 << 16).contains(&s.step_listeners_batch_size)
        && (1..=1 << 16).contains(&s.step_listener_batches_per_job)
}

macro_rules! settings_fields {
    ($m:ident, $s:expr, $io:expr) => {
        $m!(
            $s,
            $io,
            max_in_flight_body_pairs,
            step_listeners_batch_size,
            step_listener_batches_per_job,
            baumgarte,
            speculative_contact_distance,
            penetration_slop,
            linear_cast_threshold,
            linear_cast_max_penetration,
            manifold_tolerance,
            max_penetration_distance,
            body_pair_cache_max_delta_position_sq,
            body_pair_cache_cos_max_delta_rotation_div2,
            contact_normal_cos_max_delta_rotation,
            contact_point_preserve_lambda_max_dist_sq,
            internal_edge_removal_vertex_tolerance_sq,
            num_velocity_steps,
            num_position_steps,
            min_velocity_for_restitution,
            time_before_sleep,
            point_velocity_sleep_threshold,
            constraint_warm_start,
            use_body_pair_contact_cache,
            use_manifold_reduction,
            use_large_island_splitter,
            allow_sleeping,
            check_active_edges
        )
    };
}

macro_rules! write_fields {
    ($s:expr, $out:expr, $($f:ident),*) => { $($out.write(&$s.$f);)* };
}

macro_rules! read_fields {
    ($s:expr, $inp:expr, $($f:ident),*) => { $($inp.read(&mut $s.$f);)* };
}

/// The state of the running module, as [`restore_state`] and loading take it back.
pub(crate) fn save(physics: &Physics) -> Vec<u8> {
    let mut data = Vec::new();
    let out: &mut dyn StreamOut = &mut data;
    out.write(&FORMAT);
    out.write(&physics.world.max_bodies());
    out.write(&physics.collision_steps);
    out.write(&physics.paused);
    out.write(&physics.steps);
    out.write(&physics.world.gravity());
    settings_fields!(write_fields, physics.world.settings(), out);
    let mut ids: BTreeMap<Entity, Vec<BodyId>> = physics
        .owners
        .iter()
        .map(|(&e, &id)| (e, vec![id]))
        .collect();
    ids.extend(physics.objects.body_ids());
    out.write(&(ids.len() as u32));
    for (e, ids) in &ids {
        out.write(&e.to_bits());
        out.write(ids);
    }
    let made_at: Vec<_> = physics.objects.joints_made_at().collect();
    out.write(&(made_at.len() as u32));
    for (e, states) in made_at {
        out.write(&e.to_bits());
        out.write(states);
    }
    let owners = physics.objects.constraint_owners();
    let list = physics.world.constraints().ids();
    out.write(&(list.len() as u32));
    for id in list {
        let (e, i) = owners.get(id).map_or((0, 0), |&(e, i)| (e.to_bits(), i));
        out.write(&e);
        out.write(&i);
    }
    let vehicles: Vec<u64> = vehicle::listener_order(physics)
        .iter()
        .map(|e| e.to_bits())
        .collect();
    out.write(&vehicles);
    physics.contacts.save_open(out);
    let mut recorder = StateRecorder::new();
    physics
        .registry
        .save_state(&mut recorder, StateRecorderState::ALL, None);
    character::save_states(physics, &mut recorder);
    data.extend(recorder.into_data());
    data
}

/// Reads a state; fails for another format and for cut off or out of range values.
pub(crate) fn read(data: &[u8]) -> Result<Saved, String> {
    let mut reader = StreamReader::new(data);
    let inp: &mut dyn StreamIn = &mut reader;
    let cut = || "the physics state is cut off or corrupt".to_string();
    if inp.read_value::<u32>() != FORMAT {
        return Err("this is no physics state of this version".into());
    }
    let (max_bodies, collision_steps, paused, steps) = (
        inp.read_value::<u32>(),
        inp.read_value::<u32>(),
        inp.read_value::<bool>(),
        inp.read_value::<u64>(),
    );
    let gravity: Vec3A = inp.read_value();
    let mut settings = PhysicsSettings::default();
    settings_fields!(read_fields, settings, inp);
    let mut ids = BTreeMap::new();
    for _ in 0..inp.read_value::<u32>() {
        let e = Entity::from_bits(inp.read_value());
        let list: Vec<BodyId> = inp.read_value();
        if inp.is_failed() {
            return Err(cut());
        }
        ids.insert(e.ok_or_else(cut)?, list);
    }
    let mut made_at = BTreeMap::new();
    for _ in 0..inp.read_value::<u32>() {
        let e = Entity::from_bits(inp.read_value());
        let states: Vec<u8> = inp.read_value();
        if inp.is_failed() {
            return Err(cut());
        }
        made_at.insert(e.ok_or_else(cut)?, states);
    }
    let mut constraints = Vec::new();
    for _ in 0..inp.read_value::<u32>() {
        constraints.push((inp.read_value::<u64>(), inp.read_value::<u32>()));
        if inp.is_failed() {
            return Err(cut());
        }
    }
    let vehicles: Vec<u64> = inp.read_value();
    let open = crate::events::Contacts::read_open(inp).ok_or_else(cut)?;
    let floats = [
        settings.baumgarte,
        settings.speculative_contact_distance,
        settings.penetration_slop,
        settings.time_before_sleep,
        settings.point_velocity_sleep_threshold,
    ];
    let fits = (1..1 << 24).contains(&max_bodies)
        && (1..=16).contains(&collision_steps)
        && gravity.is_finite()
        && floats.iter().all(|f| f.is_finite())
        && settings_fit(&settings);
    if inp.is_failed() || !fits {
        return Err(cut());
    }
    Ok(Saved {
        max_bodies,
        collision_steps,
        paused,
        steps,
        gravity,
        settings,
        ids,
        made_at,
        constraints,
        vehicles,
        open,
        sim: reader.remaining().to_vec(),
    })
}

/// The simulation state of the running module (every body's pose, velocity and sleep state, the
/// contact cache, constraints, characters, the open contact pairs and gravity, with what loading
/// needs to make the cache again) as bytes for [`restore_state`] and the blob [`STATE_BLOB`].
pub fn save_state(registry: &Registry) -> Result<Vec<u8>, String> {
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    Ok(save(&physics))
}

/// Rolls the simulation back to a state from [`save_state`] and writes every body's pose and
/// velocity into its entity. Fails and changes nothing when the data is cut off, holds values
/// the bodies and characters cannot take or names a body that no longer exists; bodies created
/// since keep their state.
pub fn restore_state(registry: &mut Registry, data: &[u8]) -> Result<(), String> {
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    let saved = read(data)?;
    sync_in(registry);
    apply(registry, &saved)
}

/// Restores the simulation state of `saved` (and the step count) into the bodies and objects
/// there are.
fn apply(registry: &mut Registry, saved: &Saved) -> Result<(), String> {
    let backup = save(&crate::physics_of(registry).unwrap());
    let mut physics = crate::take_physics(registry).unwrap();
    let mut recorder = StateRecorder::from_data(saved.sim.clone());
    let ok = physics.world.restore_state(&mut recorder, None)
        && character::restore_states(&mut physics, &mut recorder);
    if !ok {
        // The world restore undoes itself; the characters are put back with it.
        let backup = read(&backup).expect("a state just saved reads back");
        let mut recorder = StateRecorder::from_data(backup.sim);
        let restored = physics.world.restore_state(&mut recorder, None)
            && character::restore_states(&mut physics, &mut recorder);
        debug_assert!(restored, "the state saved before restoring restores");
        crate::put_physics(registry, physics);
        return Err(
            "the state does not match the bodies (cut off, corrupt, or a body was removed since)"
                .into(),
        );
    }
    physics.contacts.set_open(saved.open.clone());
    physics.steps = saved.steps;
    physics.kinematic_targets.clear();
    let entities: Vec<Entity> = physics
        .registry
        .bodies()
        .iter()
        .filter_map(|b| Entity::from_bits(b.user_data()))
        .collect();
    for e in entities {
        physics.write_back(registry, e);
    }
    objects::rewrite(&mut physics);
    objects::sync_out(registry, &mut physics);
    physics.awake = physics.world.active_bodies().to_vec();
    crate::put_physics(registry, physics);
    Ok(())
}

/// Ids planned for an object the state does not know, more than any object creates.
const SPARE: u32 = 64;

/// Before an object creates its bodies: during a rebuild, they take the ids they had, and the
/// bodies of objects the state does not know take slots above every saved one, so they cannot
/// take a slot an object made after them needs.
pub(crate) fn plan(physics: &mut Physics, e: Entity) {
    if physics.plan.is_empty() {
        return;
    }
    let ids = physics.plan.remove(&e).unwrap_or_else(|| {
        let bodies = physics.world.bodies();
        while bodies.get_by_index(physics.spare).is_some() {
            physics.spare += 1;
        }
        let spare = physics.spare;
        (spare..spare + SPARE).map(|i| BodyId::new(i, 1)).collect()
    });
    physics.world.plan_body_ids(&ids);
}

/// The states of joint `e`'s bodies (`BodyId::INVALID` for the world) as it is made, kept so a
/// rebuild makes it the same way. During a rebuild the bodies are first put back where they were
/// when the joint was first made, since world-space joint settings are read at the bodies' poses.
pub(crate) fn joint_bodies(physics: &mut Physics, e: Entity, bodies: [BodyId; 2]) -> Vec<u8> {
    let bodies = bodies.into_iter().filter(|b| b.is_valid());
    if let Some(states) = physics.made_at.remove(&e) {
        let mut inp = StreamReader::new(&states);
        for b in bodies.clone() {
            physics.world.restore_body_state(b, &mut inp);
        }
    }
    let mut out = Vec::new();
    for b in bodies {
        physics.world.save_body_state(b, &mut out);
    }
    out
}

pub(crate) fn mark(registry: &mut Registry) {
    let single = registry.singleton(PHYSICS);
    registry.insert(single, (PhysicsCacheMark {},));
}

/// Whether the cache was made from this Registry (it was not restored since).
pub(crate) fn marked(registry: &Registry) -> bool {
    registry
        .find_singleton(PHYSICS)
        .is_some_and(|s| registry.get::<PhysicsCacheMark>(s).is_some())
}

/// Whether the singleton holds a state.
pub(crate) fn on_singleton(registry: &Registry) -> bool {
    let single = registry.find_singleton(PHYSICS);
    let blob = registry.blob_id(STATE_BLOB);
    single
        .zip(blob)
        .is_some_and(|(s, b)| registry.blob(s, b).is_some())
}

/// Writes the running module's state on the singleton, until the next step.
pub(crate) fn show(registry: &mut Registry, data: Vec<u8>) {
    let single = registry.singleton(PHYSICS);
    let blob = registry.register_blob(STATE_BLOB);
    registry.set_blob(single, blob, data);
}

/// Takes the state off the singleton.
pub(crate) fn take(registry: &mut Registry) -> Option<Vec<u8>> {
    let single = registry.find_singleton(PHYSICS)?;
    let blob = registry.blob_id(STATE_BLOB)?;
    let data = registry.blob(single, blob)?.to_vec();
    registry.remove_blob(single, blob);
    Some(data)
}

/// Makes the cache again from the Registry: a new physics world with the running module's
/// settings, or with those of the state on the singleton, which is then taken off and restored
/// so the simulation continues exactly. A state that cannot be restored leaves the cold cache.
pub(crate) fn rebuild(registry: &mut Registry) {
    let old = crate::take_physics(registry);
    let saved = take(registry).and_then(|data| {
        read(&data)
            .inspect_err(|e| log::warn!("luna.physics: the saved state is not used: {e}"))
            .ok()
    });
    let single = registry.singleton(PHYSICS);
    let capacity = match (&saved, &old) {
        (Some(s), _) => s.max_bodies,
        (None, Some(o)) => o.world.max_bodies(),
        (None, None) => MAX_BODIES,
    };
    let running = old.as_ref().map(|o| o.layers).unwrap_or_default();
    let mut fresh = registry
        .get::<PhysicsLayerTable>(single)
        .and_then(|&t| Physics::with_capacity(t, capacity).ok())
        .unwrap_or_else(|| {
            Physics::with_capacity(running, capacity).expect("the running layers are valid")
        });
    match (&saved, &old) {
        (Some(s), _) => {
            fresh.registry.set_settings(s.settings);
            fresh.registry.set_gravity(s.gravity);
            (fresh.collision_steps, fresh.paused, fresh.steps) =
                (s.collision_steps, s.paused, s.steps);
        }
        (None, Some(o)) => {
            fresh.registry.set_settings(*o.world.settings());
            fresh.registry.set_gravity(o.world.gravity());
            (fresh.collision_steps, fresh.paused, fresh.steps) =
                (o.collision_steps, o.paused, o.steps);
        }
        (None, None) => {}
    }
    if registry.get::<PhysicsLayerTable>(single) != Some(&fresh.layers) {
        registry.insert(single, (fresh.layers,));
    }
    crate::put_physics(registry, fresh);
    mark(registry);
    let Some(mut saved) = saved else {
        return;
    };
    let mut physics = crate::physics_of_mut(registry).unwrap();
    physics.plan = std::mem::take(&mut saved.ids);
    let top = physics
        .plan
        .values()
        .flatten()
        .map(|id| id.index() + 1)
        .max();
    physics.spare = top.unwrap_or(0);
    physics.made_at = std::mem::take(&mut saved.made_at);
    drop(physics);
    sync_in(registry);
    let mut physics = crate::physics_of_mut(registry).unwrap();
    physics.plan.clear();
    physics.made_at.clear();
    physics.world.plan_body_ids(&[]);
    reorder(&mut physics, &saved.constraints, &saved.vehicles);
    drop(physics);
    if let Err(e) = apply(registry, &saved) {
        log::warn!("luna.physics: continuing from the components alone: {e}");
    }
}

/// Puts the constraints in the saved list order (others after them in their order) and the
/// vehicles' step listeners in the saved order.
fn reorder(physics: &mut Physics, order: &[(u64, u32)], vehicles: &[u64]) {
    let owners = physics.objects.constraint_owners();
    let rank: BTreeMap<(u64, u32), usize> = order
        .iter()
        .enumerate()
        .filter(|(_, (e, _))| *e != 0)
        .map(|(i, &k)| (k, i))
        .collect();
    let ids = physics.world.constraints().ids().to_vec();
    let mut sorted = ids.clone();
    sorted.sort_by_key(|id| {
        owners
            .get(id)
            .and_then(|&(e, i)| rank.get(&(e.to_bits(), i)))
            .copied()
            .unwrap_or(usize::MAX)
    });
    if sorted != ids {
        let mut taken: BTreeMap<_, Box<dyn Constraint>> = ids
            .iter()
            .rev()
            .map(|&id| (id, physics.world.remove_constraint(id).unwrap()))
            .collect();
        let map = sorted
            .iter()
            .map(|&old| {
                let c = taken.remove(&old).unwrap();
                (old, physics.world.add_constraint(c))
            })
            .collect();
        physics.objects.remap(&map);
    }
    let vehicles: Vec<Entity> = vehicles
        .iter()
        .filter_map(|&e| Entity::from_bits(e))
        .collect();
    vehicle::listen_in_order(physics, &vehicles);
}

/// The named states, as (name, entity), in child order.
pub(crate) fn slots(registry: &Registry) -> Vec<(String, Entity)> {
    let Some(single) = registry.find_singleton(PHYSICS) else {
        return Vec::new();
    };
    registry
        .children(single)
        .filter_map(|c| {
            let s = registry.get::<PhysicsSavedState>(c)?;
            let name = registry.symbol_name(luna_ecs::Symbol(s.name))?;
            Some((name.to_owned(), c))
        })
        .collect()
}

/// The entity of the state named `name`.
pub(crate) fn slot(registry: &Registry, name: &str) -> Option<Entity> {
    slots(registry)
        .into_iter()
        .find_map(|(n, e)| (n == name).then_some(e))
}

/// Saves `data` as the state named `name` (replacing one of that name) and on the singleton
/// until the next step; returns the named state's entity.
pub(crate) fn save_slot(registry: &mut Registry, name: &str, data: Vec<u8>) -> Entity {
    let e = slot(registry, name).unwrap_or_else(|| {
        let single = registry.singleton(PHYSICS);
        let name = registry.intern(name).0;
        let e = registry.spawn((PhysicsSavedState { name },));
        registry
            .attach(e, single, None)
            .expect("a new entity attaches under a live one");
        e
    });
    let blob = registry.register_blob(STATE_BLOB);
    registry.set_blob(e, blob, data.clone());
    show(registry, data);
    if let Some(mut p) = crate::physics_of_mut(registry) {
        p.shown = true;
    }
    e
}
