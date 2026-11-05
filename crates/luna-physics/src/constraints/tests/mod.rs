//! Constraint tests mirrored from the reference implementation, plus scenario tests.

mod basic;
mod path;
mod scenarios;
mod six_dof;
mod slider;
mod state;

use std::sync::Arc;

use crate::body::{Activation, BodyId, MotionQuality, MotionType};
use crate::constraints::{Constraint, ConstraintId, TwoBodyConstraintSettings};
use crate::layers::{CollisionGroup, GroupFilterTable};
use crate::math::{Quat, Vec3A};
use crate::shape::SphereShape;
use crate::step::tests::Ctx;

/// Creates a constraint between two bodies (`BodyId::INVALID` is the world) and adds it.
pub(crate) fn add(
    c: &mut Ctx,
    settings: &dyn TwoBodyConstraintSettings,
    b1: BodyId,
    b2: BodyId,
) -> ConstraintId {
    c.w.create_constraint(settings, b1, b2).unwrap()
}

/// The constraint as its concrete type.
pub(crate) fn get<T: Constraint>(c: &mut Ctx, id: ConstraintId) -> &mut T {
    c.w.constraint_as_mut::<T>(id).unwrap()
}

/// A dynamic sphere that sleeps never and has no damping.
pub(crate) fn sphere(c: &mut Ctx, position: Vec3A, radius: f32) -> BodyId {
    c.create_shape_body(
        Arc::new(SphereShape::new(radius)),
        position,
        Quat::IDENTITY,
        MotionType::Dynamic,
        MotionQuality::Discrete,
        crate::layers::tests::layers::MOVING,
        Activation::Activate,
    )
}

/// Puts bodies in one collision group whose sub groups do not collide with each other.
pub(crate) fn no_collision_between(c: &mut Ctx, ids: &[BodyId]) {
    let mut table = GroupFilterTable::new(ids.len() as u32);
    for a in 0..ids.len() as u32 {
        for b in 0..a {
            table.disable_collision(a, b);
        }
    }
    let table = Arc::new(table);
    for (i, &id) in ids.iter().enumerate() {
        c.body_mut(id).set_collision_group(CollisionGroup {
            group_filter: Some(table.clone()),
            group_id: 0,
            sub_group_id: i as u32,
        });
    }
}
