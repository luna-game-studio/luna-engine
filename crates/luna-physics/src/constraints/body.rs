//! How a constraint sees its two bodies while it is solved.

use std::ops::Deref;

use crate::body::Body;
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
