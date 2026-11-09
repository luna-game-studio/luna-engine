//! Contacts between bodies: manifolds, the settings a listener can change, the listener itself,
//! the double-buffered contact cache and the contact constraints the solver works on.

mod cache;
pub(crate) mod constraint;
mod estimate;
pub(crate) mod manager;

pub use estimate::{CollisionEstimationResult, estimate_collision_response};
pub use manager::ContactInfo;
pub(crate) use manager::{ContactBatch, ContactConstraintManager, ContactWriter, StepInfo};

use crate::body::{Body, BodyId};
use crate::collision::{CollideShapeResult, ContactPoints};
use crate::math::{RVec3, Vec3A, to_rvec3};
use crate::shape::SubShapeId;

/// Contact points between two (sub) shapes, relative to `base_offset` (body 1's center of mass).
#[derive(Clone, Copy, Debug, Default)]
pub struct ContactManifold {
    pub base_offset: RVec3,
    /// Direction to move body 2 out of collision along the shortest path.
    pub world_space_normal: Vec3A,
    /// How far to move body 2 to resolve the collision; negative for a speculative contact.
    pub penetration_depth: f32,
    /// Sub shapes that formed this manifold (only one pair is kept when coplanar manifolds of
    /// different sub shapes are merged).
    pub sub_shape_id1: SubShapeId,
    pub sub_shape_id2: SubShapeId,
    /// Contact points on the surface of shape 1, relative to `base_offset`.
    pub relative_contact_points_on1: ContactPoints,
    /// Contact points on the surface of shape 2, relative to `base_offset` (equal to the points
    /// on 1 when not penetrating).
    pub relative_contact_points_on2: ContactPoints,
}

impl ContactManifold {
    /// The same manifold seen from body 2.
    pub fn swap_shapes(&self) -> Self {
        Self {
            base_offset: self.base_offset,
            world_space_normal: -self.world_space_normal,
            penetration_depth: self.penetration_depth,
            sub_shape_id1: self.sub_shape_id2,
            sub_shape_id2: self.sub_shape_id1,
            relative_contact_points_on1: self.relative_contact_points_on2,
            relative_contact_points_on2: self.relative_contact_points_on1,
        }
    }

    pub fn world_space_contact_point_on1(&self, index: usize) -> RVec3 {
        self.base_offset + to_rvec3(self.relative_contact_points_on1[index])
    }

    pub fn world_space_contact_point_on2(&self, index: usize) -> RVec3 {
        self.base_offset + to_rvec3(self.relative_contact_points_on2[index])
    }
}

/// How a contact responds; a listener may change it when the contact is added or persists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactSettings {
    pub combined_friction: f32,
    pub combined_restitution: f32,
    /// Scales the inverse mass of body 1 (0 = infinite mass, 2 = half the mass).
    pub inv_mass_scale1: f32,
    pub inv_inertia_scale1: f32,
    pub inv_mass_scale2: f32,
    pub inv_inertia_scale2: f32,
    /// Report the contact but give no collision response.
    pub is_sensor: bool,
    /// Surface velocity of body 2 minus that of body 1 (conveyor belts), world space.
    pub relative_linear_surface_velocity: Vec3A,
    /// Angular surface velocity of body 2 minus that of body 1, around body 1's center of mass.
    pub relative_angular_surface_velocity: Vec3A,
}

impl Default for ContactSettings {
    fn default() -> Self {
        Self {
            combined_friction: 0.0,
            combined_restitution: 0.0,
            inv_mass_scale1: 1.0,
            inv_inertia_scale1: 1.0,
            inv_mass_scale2: 1.0,
            inv_inertia_scale2: 1.0,
            is_sensor: false,
            relative_linear_surface_velocity: Vec3A::ZERO,
            relative_angular_surface_velocity: Vec3A::ZERO,
        }
    }
}

/// Answer of [`ContactListener::on_contact_validate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidateResult {
    /// Accept this contact and every further one of this body pair (no more validate calls).
    AcceptAllContactsForThisBodyPair,
    /// Accept this contact; keep validating the others.
    AcceptContact,
    /// Reject this contact; keep validating the others.
    RejectContact,
    /// Reject this and every further contact of this body pair.
    RejectAllContactsForThisBodyPair,
}

/// Identifies one contact: two bodies (lower id first) and a sub shape of each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SubShapeIdPair {
    pub body1: BodyId,
    pub sub_shape_id1: SubShapeId,
    pub body2: BodyId,
    pub sub_shape_id2: SubShapeId,
}

impl SubShapeIdPair {
    /// A stable 64-bit hash (FNV-1a) used to order contacts deterministically. Body ids are
    /// hashed in a compact 32-bit form (23 bits of index, 8 bits of generation), the layout of the
    /// reference engine's body ids, so contacts get solved in the same order there and here.
    pub fn hash64(&self) -> u64 {
        let compact = |id: BodyId| ((id.generation() & 0xff) << 23) | (id.index() & 0x7f_ffff);
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |bytes: &[u8]| {
            for &b in bytes {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        eat(&compact(self.body1).to_le_bytes());
        eat(&self.sub_shape_id1.value().to_le_bytes());
        eat(&compact(self.body2).to_le_bytes());
        eat(&self.sub_shape_id2.value().to_le_bytes());
        h
    }
}

/// Receives contact events during a step.
///
/// Call order per body pair: `on_contact_validate` for each hit (body 1 has the higher or equal
/// motion type; the narrow phase breaks ties by lower id, a linear cast sweep passes the swept
/// body first), then `on_contact_added` or `on_contact_persisted` once per
/// sub shape pair (body 1 has the lower id). `on_contact_removed` fires when the cache is
/// swapped for contacts of the previous step that were not seen again. Callbacks must not assume
/// any order between different body pairs.
pub trait ContactListener: Send + Sync {
    /// Called after the narrow phase found a hit and before a contact is made from it.
    fn on_contact_validate(
        &self,
        _body1: &Body,
        _body2: &Body,
        _base_offset: RVec3,
        _result: &CollideShapeResult,
    ) -> ValidateResult {
        ValidateResult::AcceptAllContactsForThisBodyPair
    }

    /// A sub shape pair started touching; `settings` may be changed.
    fn on_contact_added(
        &self,
        _body1: &Body,
        _body2: &Body,
        _manifold: &ContactManifold,
        _settings: &mut ContactSettings,
    ) {
    }

    /// A sub shape pair that touched last step still touches; `settings` may be changed.
    fn on_contact_persisted(
        &self,
        _body1: &Body,
        _body2: &Body,
        _manifold: &ContactManifold,
        _settings: &mut ContactSettings,
    ) {
    }

    /// A sub shape pair stopped touching (or one of the bodies went to sleep or was removed).
    fn on_contact_removed(&self, _pair: &SubShapeIdPair) {}
}

/// Combines a material property (friction or restitution) of two touching sub shapes.
pub type CombineFunction = fn(&Body, SubShapeId, &Body, SubShapeId) -> f32;

/// Default friction: the geometric mean.
pub fn default_combine_friction(b1: &Body, _: SubShapeId, b2: &Body, _: SubShapeId) -> f32 {
    (b1.friction() * b2.friction()).sqrt()
}

/// Default restitution: the larger one.
pub fn default_combine_restitution(b1: &Body, _: SubShapeId, b2: &Body, _: SubShapeId) -> f32 {
    b1.restitution().max(b2.restitution())
}

/// Things that went wrong during a step because a fixed capacity was exceeded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysicsUpdateError(pub u32);

impl PhysicsUpdateError {
    pub const NONE: Self = Self(0);
    /// More manifolds than the contact cache can hold; some contacts were dropped.
    pub const MANIFOLD_CACHE_FULL: Self = Self(1);
    /// More body pairs than the contact cache can hold; some pairs were not collided.
    pub const BODY_PAIR_CACHE_FULL: Self = Self(2);
    /// More contact constraints than `max_contact_constraints`; some contacts were ignored.
    pub const CONTACT_CONSTRAINTS_FULL: Self = Self(4);

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0 && other.0 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for PhysicsUpdateError {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for PhysicsUpdateError {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}
