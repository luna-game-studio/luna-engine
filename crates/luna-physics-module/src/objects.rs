//! Physics objects that are not single `RigidBody` entities: constraints, characters, vehicles,
//! ragdolls and soft bodies. Each is an entity with POD components; the live object is kept here,
//! in [`Physics`], by entity. The module systems call the hooks below.

use std::collections::{BTreeMap, BTreeSet};

use luna_ecs::{Entity, World};
use luna_physics::body::BodyId;
use luna_physics::constraints::ConstraintId;

use crate::{Physics, character, joint, ragdoll, soft, vehicle};

/// The live objects, by entity.
#[derive(Default)]
pub struct Objects {
    pub(crate) joints: BTreeMap<Entity, joint::Joint>,
    pub(crate) joint_sync: joint::JointSync,
    pub(crate) characters: BTreeMap<Entity, character::CharacterObject>,
    pub(crate) character_sync: character::CharacterSync,
    pub(crate) vehicles: BTreeMap<Entity, vehicle::VehicleObject>,
    pub(crate) ragdolls: BTreeMap<Entity, ragdoll::RagdollObject>,
    pub(crate) soft_bodies: BTreeMap<Entity, soft::SoftObject>,
}

impl Objects {
    /// Replaces constraint ids after the constraints were added to a new world.
    pub(crate) fn remap(&mut self, map: &BTreeMap<ConstraintId, ConstraintId>) {
        for j in self.joints.values_mut() {
            // A constraint removed with its body since the last sync-in is missing from `map`.
            j.id = j.id.and_then(|id| map.get(&id).copied());
        }
        self.joint_sync.lost = true;
        for v in self.vehicles.values_mut() {
            v.id = map[&v.id];
        }
        for r in self.ragdolls.values_mut() {
            r.remap(map);
        }
    }
}

/// Removes bodies from the world: first every constraint on them, then the bodies; forgets their
/// entities. Objects whose constraint went with them are dropped by [`prune`].
pub(crate) fn destroy_bodies(physics: &mut Physics, ids: &[BodyId]) {
    if ids.is_empty() {
        return;
    }
    let set: BTreeSet<BodyId> = ids.iter().copied().collect();
    let doomed: Vec<ConstraintId> = physics
        .world
        .constraints()
        .iter()
        .filter(|(_, c)| set.contains(&c.body1()) || set.contains(&c.body2()))
        .map(|(id, _)| id)
        .collect();
    physics.objects.joint_sync.lost |= !doomed.is_empty();
    for id in doomed {
        physics.world.remove_constraint(id);
    }
    for &id in ids {
        if let Some(e) = physics.entity(id)
            && physics.owners.get(&e) == Some(&id)
        {
            physics.owners.remove(&e);
        }
        physics.set_applied(id, None);
    }
    physics.world.remove_bodies(ids);
    physics.world.destroy_bodies(ids);
}

/// Drops vehicles whose entity is gone or whose constraint was removed with a body.
pub(crate) fn prune(world: &mut World, physics: &mut Physics) {
    vehicle::prune(world, physics);
}

/// Start of sync-in: removes objects of despawned entities and applies component inputs. Joints,
/// characters and vehicles sync after the bodies ([`sync_after_bodies`]).
pub(crate) fn sync_in(world: &mut World, physics: &mut Physics) {
    ragdoll::sync_in(world, physics);
    soft::sync_in(world, physics);
    prune(world, physics);
    vehicle::sync_in(world, physics);
}

/// After bodies were synced: joints, characters (`edited`: the shape entities whose blob changed,
/// sorted) and vehicles.
pub(crate) fn sync_after_bodies(world: &mut World, physics: &mut Physics, edited: &[Entity]) {
    joint::sync_in(world, physics);
    character::sync_in(world, physics, edited);
}

/// End of sync-out: writes the objects' state components.
pub(crate) fn sync_out(world: &mut World, physics: &mut Physics) {
    character::sync_out(world, physics);
    vehicle::sync_out(world, physics);
    ragdoll::sync_out(world, physics);
    soft::sync_out(world, physics);
}

/// Before each fixed step.
pub(crate) fn pre_step(physics: &mut Physics, dt: f32) {
    character::pre_step(physics, dt);
    ragdoll::pre_step(physics, dt);
}

/// After each fixed step.
pub(crate) fn post_step(physics: &mut Physics) {
    character::post_step(physics);
}
