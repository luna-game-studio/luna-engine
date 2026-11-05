//! How a constraint sees its two bodies while it is solved.

use std::ops::Deref;

use crate::body::{Body, BodyId};
use crate::disjoint::BodySlots;
use crate::math::{Mat3A, Vec3A, to_vec3a};

/// One body of a constraint during the warm start and the solve. Only dynamic bodies can be
/// changed; static and kinematic bodies are shared read-only between the islands solved in
/// parallel, so the velocity and position steps leave them alone.
pub enum ConstraintBody<'a> {
    Dynamic(&'a mut Body),
    Fixed(&'a Body),
}

impl Deref for ConstraintBody<'_> {
    type Target = Body;

    fn deref(&self) -> &Body {
        match self {
            Self::Dynamic(b) => b,
            Self::Fixed(b) => b,
        }
    }
}

impl ConstraintBody<'_> {
    pub fn add_linear_velocity_step(&mut self, delta: Vec3A) {
        if let Self::Dynamic(b) = self {
            let mp = b.motion_properties_mut().unwrap();
            mp.set_linear_velocity(mp.linear_velocity() + delta);
        }
    }

    pub fn sub_linear_velocity_step(&mut self, delta: Vec3A) {
        self.add_linear_velocity_step(-delta);
    }

    pub fn add_angular_velocity_step(&mut self, delta: Vec3A) {
        if let Self::Dynamic(b) = self {
            let mp = b.motion_properties_mut().unwrap();
            mp.set_angular_velocity(mp.angular_velocity() + delta);
        }
    }

    pub fn sub_angular_velocity_step(&mut self, delta: Vec3A) {
        self.add_angular_velocity_step(-delta);
    }

    /// Moves the center of mass (position solve).
    pub fn add_position_step(&mut self, delta: Vec3A) {
        if let Self::Dynamic(b) = self {
            b.add_position_step(delta);
        }
    }

    pub fn sub_position_step(&mut self, delta: Vec3A) {
        self.add_position_step(-delta);
    }

    /// Rotates by an axis-angle vector (position solve).
    pub fn add_rotation_step(&mut self, delta: Vec3A) {
        if let Self::Dynamic(b) = self {
            b.add_rotation_step(delta);
        }
    }

    pub fn sub_rotation_step(&mut self, delta: Vec3A) {
        self.add_rotation_step(-delta);
    }
}

/// The bodies a constraint acts on besides body 1 and body 2 ([`Constraint::other_bodies`]),
/// handed to it while it is solved.
///
/// [`Constraint::other_bodies`]: crate::constraints::Constraint::other_bodies
pub struct OtherBodies<'a> {
    bodies: BodySlots<'a>,
}

impl<'a> OtherBodies<'a> {
    pub(crate) fn new(bodies: BodySlots<'a>) -> Self {
        Self { bodies }
    }

    /// One of the other bodies; dynamic bodies are writable.
    ///
    /// # Safety
    /// `id` is one of the solved constraint's `other_bodies` (which share its island) and is
    /// neither body 1 nor body 2.
    pub(crate) unsafe fn body(&mut self, id: BodyId) -> ConstraintBody<'_> {
        // SAFETY: forwarded to the caller; `&mut self` keeps one body out at a time.
        unsafe { constraint_body(self.bodies, id) }
    }
}

/// A body as a constraint sees it while solving: dynamic bodies writable, the others read only.
///
/// # Safety
/// A dynamic body is only passed to the task that owns its island, once at a time.
pub(crate) unsafe fn constraint_body(bodies: BodySlots<'_>, id: BodyId) -> ConstraintBody<'_> {
    if !id.is_valid() {
        return ConstraintBody::Fixed(Body::fixed_to_world());
    }
    // SAFETY: reading the motion type; nothing changes it during the solve.
    let dynamic = unsafe { bodies.get(id.index()) }.is_dynamic();
    if dynamic {
        // SAFETY: forwarded to the caller.
        ConstraintBody::Dynamic(unsafe { bodies.get_mut(id.index()) })
    } else {
        // SAFETY: static and kinematic bodies are only read while solving.
        ConstraintBody::Fixed(unsafe { bodies.get(id.index()) })
    }
}

/// Inverse mass of a body (0 unless dynamic).
pub(crate) fn inverse_mass(b: &Body) -> f32 {
    if b.is_dynamic() {
        b.motion_properties().unwrap().inverse_mass()
    } else {
        0.0
    }
}

/// World space inverse inertia of a body at `rotation` (zero unless dynamic).
pub(crate) fn inverse_inertia(b: &Body, rotation: &Mat3A) -> Mat3A {
    if b.is_dynamic() {
        b.motion_properties()
            .unwrap()
            .inverse_inertia_for_rotation(rotation)
    } else {
        Mat3A::ZERO
    }
}

/// `I^-1 v` in world space (zero unless dynamic).
pub(crate) fn inverse_inertia_times(b: &Body, v: Vec3A) -> Vec3A {
    if b.is_dynamic() {
        b.motion_properties()
            .unwrap()
            .multiply_world_space_inverse_inertia_by_vector(b.rotation(), v)
    } else {
        Vec3A::ZERO
    }
}

/// A world space point in the center of mass space of `body`.
pub(crate) fn to_local_point(body: &Body, point: crate::math::RVec3) -> Vec3A {
    body.rotation().inverse() * to_vec3a(point - body.center_of_mass_position())
}

/// A world space direction in the space of `body`.
pub(crate) fn to_local_dir(body: &Body, dir: Vec3A) -> Vec3A {
    body.rotation().inverse() * dir
}

/// A center of mass space point of `body` in world space.
pub(crate) fn to_world_point(body: &Body, local: Vec3A) -> crate::math::RVec3 {
    body.center_of_mass_position() + crate::math::to_rvec3(body.rotation() * local)
}

/// `b.com - a.com` in single precision.
pub(crate) fn com_delta(a: &Body, b: &Body) -> Vec3A {
    to_vec3a(b.center_of_mass_position() - a.center_of_mass_position())
}

/// Rotation of a body as a matrix.
pub(crate) fn rotation_matrix(b: &Body) -> Mat3A {
    Mat3A::from_quat(b.rotation())
}
