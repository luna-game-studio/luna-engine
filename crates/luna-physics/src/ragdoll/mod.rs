//! Ragdolls, modeled on Jolt Physics: a skeleton whose joints are rigid bodies held together by
//! constraints. [`RagdollSettings`] describes one (and can be stabilized, prioritized, saved and
//! restored); [`Ragdoll`] is an instance in a world that can be posed, driven by kinematics or by
//! constraint motors, and pushed around as a whole.
//!
//! Ragdoll bodies and constraints are ordinary world bodies and constraints, so world state
//! recording, islands, sleeping and the parallel step cover them.

#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::body::{Activation, BodyCreationSettings, BodyId, angular_velocity_of};
use crate::collision::{
    ActiveEdgeMode, AnyHitCollector, BackFaceMode, CollideShapeResult, CollideShapeSettings,
    DefaultShapeFilter, collide_shape_vs_shape,
};
use crate::constraints::util::quat_from_mat;
use crate::constraints::{
    AnyConstraintSettings, Constraint, ConstraintId, ConstraintSubType, HingeConstraint,
    MotorState, SwingTwistConstraint, TwoBodyConstraintSettings,
};
use crate::geometry::AABox;
use crate::layers::{GroupFilter, GroupFilterTable};
use crate::math::{Affine3A, Mat3A, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::serialize::{GroupFilterToIdMap, MaterialToIdMap, RestoreError};
use crate::shape::{ShapeToIdMap, SubShapeIdCreator};
use crate::skeleton::{Skeleton, SkeletonPose};
use crate::stream::{StreamIn, StreamOut};
use crate::world::PhysicsWorld;

/// One body of a ragdoll and the constraint that attaches it to its parent body (`None` for the
/// root).
#[derive(Clone, Debug)]
pub struct RagdollPart {
    pub body: BodyCreationSettings,
    /// Body 1 of the constraint is the parent part, body 2 this part.
    pub to_parent: Option<AnyConstraintSettings>,
}

/// A constraint between two parts that are not parent and child.
#[derive(Clone, Debug)]
pub struct AdditionalConstraint {
    /// The part indices of body 1 and body 2.
    pub body_idx: [usize; 2],
    pub constraint: AnyConstraintSettings,
}

/// The description of a ragdoll: a skeleton and one part per joint.
#[derive(Clone, Debug, Default)]
pub struct RagdollSettings {
    pub skeleton: Arc<Skeleton>,
    /// One per joint of the skeleton, in the same order.
    pub parts: Vec<RagdollPart>,
    pub additional_constraints: Vec<AdditionalConstraint>,
    body_index_to_constraint_index: Vec<Option<usize>>,
    constraint_index_to_body_idx_pair: Vec<(usize, usize)>,
}

impl RagdollSettings {
    /// Makes the constraints more stable, after "Stop my Constraints from Blowing Up!" (Oliver
    /// Strunk): limits the mass ratio between a parent and a child to [0.8, 1.2] (keeping the
    /// total mass) and raises the inertia of a parent towards the sum of its children's (at most
    /// doubling it). Static parts are left alone and split the skeleton into separate chains.
    /// Afterwards every movable part has its mass and inertia provided. False when an inertia
    /// tensor cannot be decomposed.
    pub fn stabilize(&mut self) -> bool {
        let n = self.skeleton.joint_count();
        if n == 0 {
            return true;
        }
        let parent = |i: usize| self.skeleton.joint(i).parent_joint_index;

        let mut visited = vec![false; n];
        for (v, p) in visited.iter_mut().zip(&mut self.parts) {
            let has_mass = p.body.has_mass_properties();
            *v = !has_mass;
            if has_mass
                && p.body.override_mass_properties
                    != crate::body::OverrideMassProperties::MassAndInertiaProvided
            {
                p.body.mass_properties_override = p.body.mass_properties();
                p.body.override_mass_properties =
                    crate::body::OverrideMassProperties::MassAndInertiaProvided;
            }
        }

        for first in 0..n {
            if visited[first] || parent(first).is_some_and(|p| !visited[p]) {
                continue;
            }
            // The part and its descendants down to the next static parts, parents first.
            let mut indices = vec![first];
            visited[first] = true;
            let mut next = 0;
            while next < indices.len() {
                let p = indices[next];
                next += 1;
                for (child, seen) in visited.iter_mut().enumerate() {
                    if !*seen && parent(child) == Some(p) {
                        *seen = true;
                        indices.push(child);
                    }
                }
            }
            if indices.len() == 1 {
                continue;
            }

            let mass = |i: usize| self.parts[i].body.mass_properties_override.mass;
            let mut mass_ratios = vec![0.0f32; n];
            mass_ratios[first] = 1.0;
            let mut total_mass_ratio = 1.0;
            for &child in &indices[1..] {
                let p = parent(child).unwrap();
                let ratio = mass(child) / mass(p);
                mass_ratios[child] = mass_ratios[p] * ratio.clamp(0.8, 1.2);
                total_mass_ratio += mass_ratios[child];
            }
            let total_mass: f32 = indices.iter().map(|&i| mass(i)).sum();
            let ratio_to_mass = total_mass / total_mass_ratio;
            for &i in &indices {
                let m = &mut self.parts[i].body.mass_properties_override;
                let new_mass = mass_ratios[i] * ratio_to_mass;
                m.inertia *= new_mass / m.mass;
                m.mass = new_mass;
            }

            // Principal moments, and the sum of the largest moments of all descendants.
            let mut principals = vec![(Mat3A::IDENTITY, Vec3A::ZERO, 0.0f32); n];
            for &i in &indices {
                let Some((rotation, diagonal)) = self.parts[i]
                    .body
                    .mass_properties_override
                    .decompose_principal_moments_of_inertia()
                else {
                    debug_assert!(false, "failed to decompose the inertia tensor");
                    return false;
                };
                principals[i] = (rotation, diagonal, 0.0);
            }
            for &child in indices[1..].iter().rev() {
                let p = parent(child).unwrap();
                principals[p].2 += principals[child].1.x + principals[child].2;
            }
            for &i in &indices {
                let (rotation, diagonal, child_sum) = principals[i];
                if child_sum != 0.0 {
                    let minimum = (2.0 * diagonal.x).min(child_sum);
                    let diagonal = diagonal.max(Vec3A::splat(minimum));
                    self.parts[i].body.mass_properties_override.inertia =
                        rotation * Mat3A::from_diagonal(diagonal.into()) * rotation.inverse();
                }
            }
        }
        true
    }

    /// Gives constraints near the root a higher priority than those near the leaves: a part's
    /// priority is `base` plus the length of the longest path down to a leaf below it. An
    /// additional constraint takes the lower priority of its two parts. Joints must be ordered.
    pub fn calculate_constraint_priorities(&mut self, base: u32) {
        debug_assert!(self.skeleton.are_joints_correctly_ordered());
        let mut priorities = vec![base; self.parts.len()];
        for i in (0..self.parts.len()).rev() {
            let (mut cur, mut j) = (base, Some(i));
            while let Some(k) = j {
                priorities[k] = priorities[k].max(cur);
                cur += 1;
                j = self.skeleton.joint(k).parent_joint_index;
            }
        }
        for (part, &priority) in self.parts.iter_mut().zip(&priorities) {
            if let Some(c) = &mut part.to_parent {
                c.common_mut().constraint_priority = priority;
            }
        }
        for c in &mut self.additional_constraints {
            c.constraint.common_mut().constraint_priority =
                priorities[c.body_idx[0]].min(priorities[c.body_idx[1]]);
        }
    }

    /// Gives every part a shared [`GroupFilterTable`] with its joint index as sub group, and
    /// stops parents and children from colliding. With a model space pose (one matrix per
    /// joint), parts that touch or are closer than `min_separation_distance` in that pose stop
    /// colliding too (pairs where neither part can move are not tested). Give each ragdoll
    /// instance its own group id so different ragdolls still collide.
    pub fn disable_parent_child_collisions(
        &mut self,
        joint_matrices: Option<&[Affine3A]>,
        min_separation_distance: f32,
    ) {
        let n = self.skeleton.joint_count();
        debug_assert_eq!(n, self.parts.len());
        let mut table = GroupFilterTable::new(n as u32);
        for j in 0..n {
            if let Some(p) = self.skeleton.joint(j).parent_joint_index {
                table.disable_collision(j as u32, p as u32);
            }
        }

        if let Some(matrices) = joint_matrices {
            let settings = CollideShapeSettings {
                active_edge_mode: ActiveEdgeMode::CollideWithAll,
                back_face_mode: BackFaceMode::CollideWithBackFaces,
                max_separation_distance: min_separation_distance,
                ..Default::default()
            };
            // Center of mass transform and scale of a part in the pose.
            let com = |j: usize| {
                let shape = &self.parts[j].body.shape;
                let m = matrices[j] * Affine3A::from_translation(shape.center_of_mass().into());
                let (scale, rotation, translation) = m.to_scale_rotation_translation();
                (
                    Affine3A::from_rotation_translation(rotation, translation),
                    Vec3A::from(scale),
                )
            };
            for j1 in 0..n {
                for j2 in j1 + 1..n {
                    let (p1, p2) = (&self.parts[j1].body, &self.parts[j2].body);
                    if !table.is_collision_enabled(j1 as u32, j2 as u32)
                        || !(p1.has_mass_properties() || p2.has_mass_properties())
                    {
                        continue;
                    }
                    let ((com1, scale1), (com2, scale2)) = (com(j1), com(j2));
                    // The first shape is a movable one: convex vs mesh is supported, mesh vs
                    // convex is not.
                    let (a, b, sa, sb, ca, cb) = if p1.has_mass_properties() {
                        (&p1.shape, &p2.shape, scale1, scale2, com1, com2)
                    } else {
                        (&p2.shape, &p1.shape, scale2, scale1, com2, com1)
                    };
                    let mut collector = AnyHitCollector::<CollideShapeResult>::default();
                    collide_shape_vs_shape(
                        &**a,
                        &**b,
                        sa,
                        sb,
                        &ca,
                        &cb,
                        SubShapeIdCreator::new(),
                        SubShapeIdCreator::new(),
                        &settings,
                        &mut collector,
                        &DefaultShapeFilter,
                    );
                    if collector.hit.is_some() {
                        table.disable_collision(j1 as u32, j2 as u32);
                    }
                }
            }
        }

        let filter: Arc<dyn GroupFilter> = Arc::new(table);
        for (j, part) in self.parts.iter_mut().enumerate() {
            part.body.collision_group.sub_group_id = j as u32;
            part.body.collision_group.group_filter = Some(filter.clone());
        }
    }

    /// Writes the skeleton, every part with its shape, materials, group filter and constraint
    /// (shared shapes, materials and filters once), and the additional constraints.
    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        let mut shapes = ShapeToIdMap::new();
        let mut materials = MaterialToIdMap::new();
        let mut group_filters = GroupFilterToIdMap::new();
        self.skeleton.save_binary_state(out);
        out.write(&(self.parts.len() as u32));
        for p in &self.parts {
            p.body
                .save_with_children(out, &mut shapes, &mut materials, &mut group_filters);
            out.write(&p.to_parent.is_some());
            if let Some(c) = &p.to_parent {
                c.save_binary_state(out);
            }
        }
        out.write(&(self.additional_constraints.len() as u32));
        for c in &self.additional_constraints {
            out.write(&c.body_idx.map(|i| i as u32));
            c.constraint.save_binary_state(out);
        }
    }

    /// Reads what [`save_binary_state`](Self::save_binary_state) wrote and builds the lookup
    /// tables.
    pub fn restore_binary_state(inp: &mut dyn StreamIn) -> Result<Self, RestoreError> {
        let skeleton = Skeleton::restore_binary_state(inp)?;
        let (mut shapes, mut materials, mut group_filters) = (Vec::new(), Vec::new(), Vec::new());
        let num_parts: u32 = inp.read_value();
        let mut parts = Vec::new();
        for _ in 0..num_parts {
            if inp.is_failed() {
                break;
            }
            let body = BodyCreationSettings::restore_with_children(
                inp,
                &mut shapes,
                &mut materials,
                &mut group_filters,
            )?;
            let has_constraint: bool = inp.read_value();
            let to_parent = if has_constraint {
                Some(AnyConstraintSettings::restore_binary_state(inp)?)
            } else {
                None
            };
            parts.push(RagdollPart { body, to_parent });
        }
        let num_additional: u32 = inp.read_value();
        let mut additional_constraints = Vec::new();
        for _ in 0..num_additional {
            if inp.is_failed() {
                break;
            }
            let body_idx: [u32; 2] = inp.read_value();
            let constraint = AnyConstraintSettings::restore_binary_state(inp)?;
            if body_idx.iter().any(|&b| b as usize >= parts.len()) || body_idx[0] == body_idx[1] {
                return Err(RestoreError::new(
                    "Ragdoll constraint needs two different parts in range",
                ));
            }
            additional_constraints.push(AdditionalConstraint {
                body_idx: body_idx.map(|b| b as usize),
                constraint,
            });
        }
        if inp.is_failed() {
            return Err(RestoreError::new("Failed to read ragdoll from stream"));
        }
        // A constraint attaches a part to its parent, which comes before it.
        let parent_before = |i: usize| {
            skeleton
                .joints
                .get(i)
                .and_then(|j| j.parent_joint_index)
                .is_some_and(|p| p < i)
        };
        if (0..parts.len()).any(|i| parts[i].to_parent.is_some() && !parent_before(i)) {
            return Err(RestoreError::new("Ragdoll constraint has no parent part"));
        }
        let mut settings = Self {
            skeleton: Arc::new(skeleton),
            parts,
            additional_constraints,
            ..Default::default()
        };
        settings.calculate_body_index_to_constraint_index();
        settings.calculate_constraint_index_to_body_idx_pair();
        Ok(settings)
    }

    /// Creates the bodies (not added to the broadphase yet) and constraints of a ragdoll. Every
    /// body gets `group_id` as collision group id and `user_data`. `None`, with nothing left
    /// behind, when the world is out of bodies.
    pub fn create_ragdoll(
        self: &Arc<Self>,
        group_id: u32,
        user_data: u64,
        world: &mut PhysicsWorld,
    ) -> Option<Ragdoll> {
        let mut body_ids = Vec::with_capacity(self.parts.len());
        let mut constraints: Vec<Box<dyn Constraint>> =
            Vec::with_capacity(self.parts.len() + self.additional_constraints.len());
        for (i, part) in self.parts.iter().enumerate() {
            let Some(id) = world.create_body(&part.body) else {
                world.destroy_bodies(&body_ids);
                return None;
            };
            let body = world.body_mut(id).unwrap();
            let mut group = body.collision_group().clone();
            group.group_id = group_id;
            body.set_collision_group(group);
            body.set_user_data(user_data);
            if let Some(c) = &part.to_parent {
                let parent = self
                    .skeleton
                    .joint(i)
                    .parent_joint_index
                    .expect("a part with a constraint has a parent");
                constraints.push(create(world, c, body_ids[parent], id));
            }
            body_ids.push(id);
        }
        for c in &self.additional_constraints {
            let [b1, b2] = c.body_idx.map(|b| body_ids[b]);
            constraints.push(create(world, &c.constraint, b1, b2));
        }
        Some(Ragdoll {
            settings: self.clone(),
            body_ids,
            detached: constraints,
            constraint_ids: Vec::new(),
        })
    }

    /// Fills the table [`body_index_to_constraint_index`](Self::body_index_to_constraint_index)
    /// reads.
    pub fn calculate_body_index_to_constraint_index(&mut self) {
        let mut next = 0;
        self.body_index_to_constraint_index = self
            .parts
            .iter()
            .map(|p| {
                p.to_parent.as_ref().map(|_| {
                    next += 1;
                    next - 1
                })
            })
            .collect();
    }

    /// For each part, the index of the constraint to its parent (additional constraints are not
    /// listed).
    pub fn body_index_to_constraint_index(&self) -> &[Option<usize>] {
        &self.body_index_to_constraint_index
    }

    pub fn constraint_index_for_body_index(&self, body_index: usize) -> Option<usize> {
        self.body_index_to_constraint_index[body_index]
    }

    /// Fills the table
    /// [`constraint_index_to_body_idx_pair`](Self::constraint_index_to_body_idx_pair) reads.
    pub fn calculate_constraint_index_to_body_idx_pair(&mut self) {
        let parent_constraints = self.parts.iter().enumerate().filter_map(|(j, p)| {
            p.to_parent.as_ref().map(|_| {
                let parent = self.skeleton.joint(j).parent_joint_index;
                (parent.expect("a part with a constraint has a parent"), j)
            })
        });
        let additional = self
            .additional_constraints
            .iter()
            .map(|c| (c.body_idx[0], c.body_idx[1]));
        self.constraint_index_to_body_idx_pair = parent_constraints.chain(additional).collect();
    }

    /// For each constraint of a ragdoll, the part indices of its two bodies.
    pub fn constraint_index_to_body_idx_pair(&self) -> &[(usize, usize)] {
        &self.constraint_index_to_body_idx_pair
    }

    pub fn body_indices_for_constraint_index(&self, constraint_index: usize) -> (usize, usize) {
        self.constraint_index_to_body_idx_pair[constraint_index]
    }
}

fn create(
    world: &PhysicsWorld,
    settings: &AnyConstraintSettings,
    body1: BodyId,
    body2: BodyId,
) -> Box<dyn Constraint> {
    let (b1, b2) = (world.body(body1).unwrap(), world.body(body2).unwrap());
    settings.create(b1, b2)
}

/// A ragdoll in a world: its bodies, in part order, and its constraints, the parent constraints
/// in part order followed by the additional constraints.
///
/// The ragdoll does not own a world: every call takes the world that holds its bodies. Its
/// constraints live in the ragdoll until it is added and in the world while it is. Call
/// [`destroy`](Self::destroy) to remove and destroy its bodies; dropping it leaves them in the
/// world.
#[derive(Debug)]
pub struct Ragdoll {
    settings: Arc<RagdollSettings>,
    body_ids: Vec<BodyId>,
    /// The constraints while the ragdoll is not in the world.
    detached: Vec<Box<dyn Constraint>>,
    /// The constraints while it is.
    constraint_ids: Vec<ConstraintId>,
}

impl Ragdoll {
    /// A ragdoll that is in the world already: its bodies in part order and its constraints in
    /// the order `create_ragdoll` makes them (parent constraints, then additional ones), e.g. when
    /// a world is rebuilt from saved bodies and constraints.
    pub fn from_parts(
        settings: Arc<RagdollSettings>,
        body_ids: Vec<BodyId>,
        constraint_ids: Vec<ConstraintId>,
    ) -> Self {
        Ragdoll {
            settings,
            body_ids,
            detached: Vec::new(),
            constraint_ids,
        }
    }

    pub fn settings(&self) -> &Arc<RagdollSettings> {
        &self.settings
    }

    pub fn body_count(&self) -> usize {
        self.body_ids.len()
    }

    pub fn body_id(&self, body_index: usize) -> BodyId {
        self.body_ids[body_index]
    }

    pub fn body_ids(&self) -> &[BodyId] {
        &self.body_ids
    }

    pub fn constraint_count(&self) -> usize {
        self.detached.len().max(self.constraint_ids.len())
    }

    /// A constraint of the ragdoll, wherever it lives.
    pub fn constraint<'a>(&'a self, world: &'a PhysicsWorld, index: usize) -> &'a dyn Constraint {
        if self.constraint_ids.is_empty() {
            &*self.detached[index]
        } else {
            world
                .constraint(self.constraint_ids[index])
                .expect("ragdoll constraints stay in the world while it is added")
        }
    }

    pub fn constraint_mut<'a>(
        &'a mut self,
        world: &'a mut PhysicsWorld,
        index: usize,
    ) -> &'a mut dyn Constraint {
        if self.constraint_ids.is_empty() {
            &mut *self.detached[index]
        } else {
            world
                .constraint_mut(self.constraint_ids[index])
                .expect("ragdoll constraints stay in the world while it is added")
        }
    }

    /// The id of a constraint while the ragdoll is in the world.
    pub fn constraint_id(&self, index: usize) -> Option<ConstraintId> {
        self.constraint_ids.get(index).copied()
    }

    /// Adds the bodies to the broadphase as one batch, optionally waking them, and the
    /// constraints to the world.
    pub fn add_to_physics_system(&mut self, world: &mut PhysicsWorld, activation: Activation) {
        debug_assert!(
            self.constraint_ids.is_empty(),
            "the ragdoll is already added"
        );
        let state = world.add_bodies_prepare(&self.body_ids);
        world.add_bodies_finalize(state, activation);
        self.constraint_ids = self
            .detached
            .drain(..)
            .map(|c| world.add_constraint(c))
            .collect();
    }

    /// Takes the constraints out of the world, then the bodies out of the broadphase.
    pub fn remove_from_physics_system(&mut self, world: &mut PhysicsWorld) {
        for id in self.constraint_ids.drain(..) {
            let c = world
                .remove_constraint(id)
                .expect("ragdoll constraints stay in the world while it is added");
            self.detached.push(c);
        }
        world.remove_bodies(&self.body_ids);
    }

    /// Removes the ragdoll if it is added and destroys its bodies.
    pub fn destroy(mut self, world: &mut PhysicsWorld) {
        if !self.constraint_ids.is_empty() || self.body_ids.iter().any(|&id| world.is_added(id)) {
            self.remove_from_physics_system(world);
        }
        world.destroy_bodies(&self.body_ids);
    }

    /// Wakes every body.
    pub fn activate(&self, world: &mut PhysicsWorld) {
        world.activate_bodies(&self.body_ids);
    }

    /// True when a body is awake. A body activation listener that counts the ragdoll's bodies
    /// is cheaper when asked often.
    pub fn is_active(&self, world: &PhysicsWorld) -> bool {
        self.body_ids.iter().any(|&id| world.is_active(id))
    }

    pub fn set_group_id(&self, world: &mut PhysicsWorld, group_id: u32) {
        for &id in &self.body_ids {
            if let Some(body) = world.body_mut(id) {
                let mut group = body.collision_group().clone();
                group.group_id = group_id;
                body.set_collision_group(group);
            }
        }
    }

    /// Moves every body to its joint matrix in `pose` (offset by the root offset), without
    /// waking them.
    pub fn set_pose(&self, world: &mut PhysicsWorld, pose: &SkeletonPose) {
        debug_assert!(Arc::ptr_eq(pose.skeleton(), &self.settings.skeleton));
        self.set_pose_matrices(world, pose.root_offset(), &pose.joint_matrices);
    }

    /// `set_pose` with the model space joint matrices.
    pub fn set_pose_matrices(
        &self,
        world: &mut PhysicsWorld,
        root_offset: RVec3,
        joint_matrices: &[Affine3A],
    ) {
        for (&id, m) in self.body_ids.iter().zip(joint_matrices) {
            let position = root_offset + to_rvec3(m.translation);
            world.set_position_and_rotation(
                id,
                position,
                quat_from_mat(&m.matrix3),
                Activation::DontActivate,
            );
        }
    }

    /// The pose of the bodies: the root body's position becomes the root offset, every joint
    /// matrix is relative to it.
    pub fn get_pose(&self, world: &PhysicsWorld, pose: &mut SkeletonPose) {
        debug_assert!(Arc::ptr_eq(pose.skeleton(), &self.settings.skeleton));
        let offset = self.get_pose_matrices(world, &mut pose.joint_matrices);
        pose.set_root_offset(offset);
    }

    /// `get_pose` into model space joint matrices; returns the root offset.
    pub fn get_pose_matrices(
        &self,
        world: &PhysicsWorld,
        joint_matrices: &mut [Affine3A],
    ) -> RVec3 {
        let Some(&root) = self.body_ids.first() else {
            return RVec3::ZERO;
        };
        let root_offset = world.body(root).map_or(RVec3::ZERO, |b| b.position());
        for (&id, m) in self.body_ids.iter().zip(joint_matrices) {
            if let Some(b) = world.body(id) {
                let translation = to_vec3a(b.position() - root_offset);
                *m = Affine3A::from_rotation_translation(b.rotation(), translation.into());
            }
        }
        root_offset
    }

    /// Forgets the impulses of the last step in every constraint (after a `set_pose`).
    pub fn reset_warm_start(&mut self, world: &mut PhysicsWorld) {
        for i in 0..self.constraint_count() {
            self.constraint_mut(world, i).reset_warm_start();
        }
    }

    /// Sets the velocities of the bodies so they reach `pose` in `dt`.
    pub fn drive_to_pose_using_kinematics(
        &self,
        world: &mut PhysicsWorld,
        pose: &SkeletonPose,
        dt: f32,
    ) {
        debug_assert!(Arc::ptr_eq(pose.skeleton(), &self.settings.skeleton));
        self.drive_to_pose_using_kinematics_matrices(
            world,
            pose.root_offset(),
            &pose.joint_matrices,
            dt,
        );
    }

    /// `drive_to_pose_using_kinematics` with the model space joint matrices.
    pub fn drive_to_pose_using_kinematics_matrices(
        &self,
        world: &mut PhysicsWorld,
        root_offset: RVec3,
        joint_matrices: &[Affine3A],
        dt: f32,
    ) {
        for (&id, m) in self.body_ids.iter().zip(joint_matrices) {
            let position = root_offset + to_rvec3(m.translation);
            world.move_kinematic(id, position, quat_from_mat(&m.matrix3), dt);
        }
    }

    /// Turns on the position motors of the parent constraints (swing twist and hinge) with the
    /// joint rotations of `pose` (relative to the parent) as targets.
    pub fn drive_to_pose_using_motors(&mut self, world: &mut PhysicsWorld, pose: &SkeletonPose) {
        debug_assert!(Arc::ptr_eq(pose.skeleton(), &self.settings.skeleton));
        let settings = self.settings.clone();
        for (i, joint) in pose.joints.iter().enumerate() {
            let Some(ci) = settings.constraint_index_for_body_index(i) else {
                continue;
            };
            let c = self.constraint_mut(world, ci);
            match c.sub_type() {
                ConstraintSubType::SwingTwist => {
                    let st = c.downcast_mut::<SwingTwistConstraint>().unwrap();
                    st.set_swing_motor_state(MotorState::Position);
                    st.set_twist_motor_state(MotorState::Position);
                    st.set_target_orientation_bs(joint.rotation);
                }
                ConstraintSubType::Hinge => {
                    let h = c.downcast_mut::<HingeConstraint>().unwrap();
                    h.set_motor_state(MotorState::Position);
                    h.set_target_orientation_bs(joint.rotation);
                }
                _ => debug_assert!(
                    false,
                    "only swing twist and hinge constraints have pose motors"
                ),
            }
        }
    }

    /// Like `drive_to_pose_using_motors`, but the motors also aim for the angular velocity that
    /// takes each joint from `prev_pose` to `pose` in `dt`.
    pub fn drive_to_pose_using_motors_with_velocity(
        &mut self,
        world: &mut PhysicsWorld,
        prev_pose: &SkeletonPose,
        pose: &SkeletonPose,
        dt: f32,
    ) {
        debug_assert!(Arc::ptr_eq(pose.skeleton(), &self.settings.skeleton));
        debug_assert!(Arc::ptr_eq(prev_pose.skeleton(), &self.settings.skeleton));
        debug_assert!(dt > 0.0);
        let settings = self.settings.clone();
        for (i, (prev, joint)) in prev_pose.joints.iter().zip(&pose.joints).enumerate() {
            let Some(ci) = settings.constraint_index_for_body_index(i) else {
                continue;
            };
            // From the previous to the current pose, in body 1 space.
            let angular_velocity =
                angular_velocity_of(joint.rotation * prev.rotation.conjugate(), dt);
            let c = self.constraint(world, ci);
            let rotation = |id| {
                world
                    .body_or_world(id)
                    .map_or(Quat::IDENTITY, |b| b.rotation())
            };
            let body1_to_body2 = rotation(c.body2()).conjugate() * rotation(c.body1());
            let c = self.constraint_mut(world, ci);
            match c.sub_type() {
                ConstraintSubType::SwingTwist => {
                    let st = c.downcast_mut::<SwingTwistConstraint>().unwrap();
                    st.set_swing_motor_state(MotorState::PositionAndVelocity);
                    st.set_twist_motor_state(MotorState::PositionAndVelocity);
                    st.set_target_angular_velocity_bs(body1_to_body2 * angular_velocity);
                    st.set_target_orientation_bs(joint.rotation);
                }
                ConstraintSubType::Hinge => {
                    let h = c.downcast_mut::<HingeConstraint>().unwrap();
                    h.set_motor_state(MotorState::PositionAndVelocity);
                    h.set_target_angular_velocity(
                        h.local_space_hinge_axis1().dot(angular_velocity),
                    );
                    h.set_target_orientation_bs(joint.rotation);
                }
                _ => debug_assert!(
                    false,
                    "only swing twist and hinge constraints have pose motors"
                ),
            }
        }
    }

    pub fn set_linear_and_angular_velocity(
        &self,
        world: &mut PhysicsWorld,
        linear: Vec3A,
        angular: Vec3A,
    ) {
        for &id in &self.body_ids {
            world.set_linear_and_angular_velocity(id, linear, angular);
        }
    }

    pub fn set_linear_velocity(&self, world: &mut PhysicsWorld, linear: Vec3A) {
        for &id in &self.body_ids {
            world.set_linear_velocity(id, linear);
        }
    }

    /// Adds a world space velocity to every body.
    pub fn add_linear_velocity(&self, world: &mut PhysicsWorld, linear: Vec3A) {
        for &id in &self.body_ids {
            world.add_linear_velocity(id, linear);
        }
    }

    /// Applies `impulse` at the center of mass of every body.
    pub fn add_impulse(&self, world: &mut PhysicsWorld, impulse: Vec3A) {
        for &id in &self.body_ids {
            world.add_impulse(id, impulse);
        }
    }

    /// Position and rotation of the root body (origin and identity when it is gone).
    pub fn root_transform(&self, world: &PhysicsWorld) -> (RVec3, Quat) {
        self.body_ids
            .first()
            .and_then(|&id| world.body(id))
            .map_or((RVec3::ZERO, Quat::IDENTITY), |b| {
                (b.position(), b.rotation())
            })
    }

    /// World space bounds of all bodies.
    pub fn world_space_bounds(&self, world: &PhysicsWorld) -> AABox {
        let mut bounds = AABox::EMPTY;
        for b in self.body_ids.iter().filter_map(|&id| world.body(id)) {
            bounds.encapsulate_box(b.world_space_bounds());
        }
        bounds
    }
}
