//! Physics objects that are not single `RigidBody` entities: constraints, characters, vehicles,
//! ragdolls and soft bodies. Each is an entity with POD components; the live object is kept here,
//! in [`Physics`], by entity. The module systems call the hooks below.

use std::collections::{BTreeMap, BTreeSet};

use luna_ecs::{Entity, Registry};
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
    pub(crate) vehicle_sync: vehicle::VehicleSync,
    pub(crate) ragdolls: BTreeMap<Entity, ragdoll::RagdollObject>,
    pub(crate) ragdoll_sync: ragdoll::RagdollSync,
    pub(crate) soft_bodies: BTreeMap<Entity, soft::SoftObject>,
    pub(crate) soft_sync: soft::SoftSync,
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

    /// The bodies of each character, ragdoll and soft body, in the order making it creates them.
    pub(crate) fn body_ids(&self) -> BTreeMap<Entity, Vec<BodyId>> {
        let characters = self.characters.iter().map(|(&e, c)| (e, vec![c.body()]));
        let ragdolls = self
            .ragdolls
            .iter()
            .map(|(&e, r)| (e, r.ragdoll.body_ids().to_vec()));
        let soft = self.soft_bodies.iter().map(|(&e, s)| (e, vec![s.id]));
        characters
            .filter(|(_, ids)| ids[0].is_valid())
            .chain(ragdolls)
            .chain(soft)
            .collect()
    }

    /// The states of each live joint's bodies when it was made.
    pub(crate) fn joints_made_at(&self) -> impl Iterator<Item = (Entity, &Vec<u8>)> {
        self.joints
            .iter()
            .filter(|(_, j)| j.id.is_some())
            .map(|(&e, j)| (e, &j.made_at))
    }

    /// The object of each constraint and the constraint's index among the object's.
    pub(crate) fn constraint_owners(&self) -> BTreeMap<ConstraintId, (Entity, u32)> {
        let joints = self
            .joints
            .iter()
            .filter_map(|(&e, j)| Some((j.id?, (e, 0))));
        let vehicles = self.vehicles.iter().map(|(&e, v)| (v.id, (e, 0)));
        let ragdolls = self.ragdolls.iter().flat_map(|(&e, r)| {
            (0..r.ragdoll.constraint_count())
                .filter_map(move |i| Some((r.ragdoll.constraint_id(i)?, (e, i as u32))))
        });
        joints.chain(vehicles).chain(ragdolls).collect()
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
        .registry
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

/// Detaches vehicles whose constraint was removed with a body.
pub(crate) fn prune(_registry: &mut Registry, physics: &mut Physics) {
    vehicle::prune(physics);
}

/// After bodies were synced: soft bodies, ragdolls (before the joints, which may join their
/// parts), joints, characters (`edited`: the shape entities whose blob changed, sorted) and
/// vehicles.
pub(crate) fn sync_after_bodies(registry: &mut Registry, physics: &mut Physics, edited: &[Entity]) {
    soft::sync_in(registry, physics);
    ragdoll::sync_in(registry, physics);
    joint::sync_in(registry, physics);
    character::sync_in(registry, physics, edited);
    vehicle::sync_in(registry, physics);
}

/// End of sync-out: writes the objects' state components.
pub(crate) fn sync_out(registry: &mut Registry, physics: &mut Physics) {
    character::sync_out(registry, physics);
    vehicle::sync_out(registry, physics);
    ragdoll::sync_out(registry, physics);
    soft::sync_out(registry, physics);
}

/// Makes the next [`sync_out`] write every ragdoll and soft body, asleep or not.
pub(crate) fn rewrite(physics: &mut Physics) {
    ragdoll::rewrite(physics);
    soft::rewrite(physics);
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
