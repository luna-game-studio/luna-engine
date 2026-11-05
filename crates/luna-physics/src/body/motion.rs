use crate::body::{AllowedDofs, MotionQuality};
use crate::math::{Mat3A, Vec3A};
use crate::shape::MassProperties;

/// Motion state of a kinematic or dynamic body (static bodies have none unless created with
/// `allow_dynamic_or_kinematic`).
///
/// Laid out hot first: the fields the solver and integrator touch every step fill the first
/// cache line pair, settings read once per step follow.
#[derive(Clone, Debug)]
#[repr(C, align(64))]
pub struct MotionProperties {
    // Hot: velocities, mass and the active-list bookkeeping.
    pub(crate) linear_velocity: Vec3A,
    pub(crate) angular_velocity: Vec3A,
    /// Inverse inertia in body space around the center of mass.
    // shortcut: a full matrix instead of Jolt's principal axes (diagonal + rotation); switch when the solver needs the smaller form.
    pub(crate) inv_inertia: Mat3A,
    pub(crate) inv_mass: f32,
    pub(crate) gravity_factor: f32,
    /// Position in the active body list, `INACTIVE` when sleeping or not added.
    pub(crate) index_in_active_bodies: u32,
    pub(crate) motion_quality: MotionQuality,
    pub(crate) allowed_dofs: AllowedDofs,
    pub(crate) allow_sleeping: bool,
    // Cold: per-body limits and overrides.
    pub(crate) linear_damping: f32,
    pub(crate) angular_damping: f32,
    pub(crate) max_linear_velocity: f32,
    pub(crate) max_angular_velocity: f32,
    pub(crate) num_velocity_steps_override: u32,
    pub(crate) num_position_steps_override: u32,
}

impl MotionProperties {
    /// Marks a body that is not in the active list.
    pub const INACTIVE: u32 = u32::MAX;

    pub(crate) fn new() -> Self {
        Self {
            linear_velocity: Vec3A::ZERO,
            angular_velocity: Vec3A::ZERO,
            inv_inertia: Mat3A::ZERO,
            inv_mass: 0.0,
            gravity_factor: 1.0,
            index_in_active_bodies: Self::INACTIVE,
            motion_quality: MotionQuality::Discrete,
            allowed_dofs: AllowedDofs::ALL,
            allow_sleeping: true,
            linear_damping: 0.0,
            angular_damping: 0.0,
            max_linear_velocity: 0.0,
            max_angular_velocity: 0.0,
            num_velocity_steps_override: 0,
            num_position_steps_override: 0,
        }
    }

    pub fn linear_velocity(&self) -> Vec3A {
        self.linear_velocity
    }

    pub fn angular_velocity(&self) -> Vec3A {
        self.angular_velocity
    }

    /// Sets the velocity with locked translation axes zeroed.
    pub fn set_linear_velocity(&mut self, v: Vec3A) {
        self.linear_velocity = v * self.allowed_dofs.translation_mask();
    }

    /// Sets the angular velocity with locked rotation axes zeroed.
    pub fn set_angular_velocity(&mut self, w: Vec3A) {
        self.angular_velocity = w * self.allowed_dofs.rotation_mask();
    }

    pub fn inverse_mass(&self) -> f32 {
        self.inv_mass
    }

    /// Body space inverse inertia around the center of mass.
    pub fn local_space_inverse_inertia(&self) -> Mat3A {
        self.inv_inertia
    }

    pub fn gravity_factor(&self) -> f32 {
        self.gravity_factor
    }

    pub fn set_gravity_factor(&mut self, f: f32) {
        self.gravity_factor = f;
    }

    pub fn motion_quality(&self) -> MotionQuality {
        self.motion_quality
    }

    pub fn allowed_dofs(&self) -> AllowedDofs {
        self.allowed_dofs
    }

    pub fn linear_damping(&self) -> f32 {
        self.linear_damping
    }

    pub fn set_linear_damping(&mut self, d: f32) {
        self.linear_damping = d;
    }

    pub fn angular_damping(&self) -> f32 {
        self.angular_damping
    }

    pub fn set_angular_damping(&mut self, d: f32) {
        self.angular_damping = d;
    }

    pub fn max_linear_velocity(&self) -> f32 {
        self.max_linear_velocity
    }

    pub fn set_max_linear_velocity(&mut self, v: f32) {
        self.max_linear_velocity = v;
    }

    pub fn max_angular_velocity(&self) -> f32 {
        self.max_angular_velocity
    }

    pub fn set_max_angular_velocity(&mut self, w: f32) {
        self.max_angular_velocity = w;
    }

    pub fn num_velocity_steps_override(&self) -> u32 {
        self.num_velocity_steps_override
    }

    pub fn num_position_steps_override(&self) -> u32 {
        self.num_position_steps_override
    }

    /// Stores inverse mass and inertia; locked translation zeroes the inverse mass, locked
    /// rotation the inverse inertia. A singular inertia falls back to a unit sphere's.
    pub fn set_mass_properties(&mut self, dofs: AllowedDofs, m: &MassProperties) {
        self.allowed_dofs = dofs;
        self.inv_mass = if dofs.translation_mask() == Vec3A::ZERO {
            0.0
        } else {
            debug_assert!(
                m.mass > 0.0,
                "invalid mass; provide mass properties for shapes without volume"
            );
            1.0 / m.mass
        };
        self.inv_inertia = if dofs.rotation_mask() == Vec3A::ZERO {
            Mat3A::ZERO
        } else {
            let diagonal = Vec3A::new(m.inertia.x_axis.x, m.inertia.y_axis.y, m.inertia.z_axis.z);
            let det = m.inertia.determinant();
            if diagonal.length_squared() > 1.0e-12 && det.is_finite() && det != 0.0 {
                m.inertia.inverse()
            } else {
                Mat3A::from_diagonal(glam::Vec3::splat(2.5 * self.inv_mass))
            }
        };
        debug_assert!(
            self.inv_mass != 0.0 || self.inv_inertia != Mat3A::ZERO,
            "all axes locked; use a static body"
        );
    }

    /// Mass and inertia recovered from the stored inverses (infinite when locked).
    pub fn mass_properties(&self) -> MassProperties {
        let mass = if self.inv_mass != 0.0 {
            1.0 / self.inv_mass
        } else {
            f32::MAX
        };
        let inertia = if self.inv_inertia.determinant() != 0.0 {
            self.inv_inertia.inverse()
        } else {
            let d = Vec3A::new(
                self.inv_inertia.x_axis.x,
                self.inv_inertia.y_axis.y,
                self.inv_inertia.z_axis.z,
            )
            .max(Vec3A::splat(f32::MIN_POSITIVE));
            Mat3A::from_diagonal(d.recip().into())
        };
        MassProperties { mass, inertia }
    }
}
