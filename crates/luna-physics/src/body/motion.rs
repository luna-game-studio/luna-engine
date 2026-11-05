use crate::body::{AllowedDofs, MotionQuality};
use crate::geometry::Sphere;
use crate::math::{Mat3A, Quat, RVec3, Vec3A, acos, to_vec3a};
use crate::shape::MassProperties;
use crate::stream::{StreamIn, StreamOut};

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
    /// Force and torque accumulated since the last step (world space).
    pub(crate) force: Vec3A,
    pub(crate) torque: Vec3A,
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
    /// Island of the last step (sorted position), `INACTIVE` when not in one.
    pub(crate) island_index: u32,
    /// The sleep test spheres are relative to this point, so far away bodies keep precision.
    sleep_test_offset: RVec3,
    /// Spheres around where the 3 sleep test points have been since the timer started.
    sleep_test_spheres: [Sphere; 3],
    /// How long the body has stayed within the sleep movement tolerance (s).
    pub(crate) sleep_test_timer: f32,
    /// Vertices and constraints when this is a soft body.
    pub(crate) soft: Option<Box<crate::soft_body::SoftBodyMotionProperties>>,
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
            force: Vec3A::ZERO,
            torque: Vec3A::ZERO,
            motion_quality: MotionQuality::Discrete,
            allowed_dofs: AllowedDofs::ALL,
            allow_sleeping: true,
            linear_damping: 0.0,
            angular_damping: 0.0,
            max_linear_velocity: 0.0,
            max_angular_velocity: 0.0,
            num_velocity_steps_override: 0,
            num_position_steps_override: 0,
            island_index: Self::INACTIVE,
            sleep_test_offset: RVec3::ZERO,
            sleep_test_spheres: [Sphere::new(Vec3A::ZERO, 0.0); 3],
            sleep_test_timer: 0.0,
            soft: None,
        }
    }

    /// Simulation island the body was solved in during the last step (islands are numbered
    /// largest first), `INACTIVE` while the body sleeps.
    pub fn island_index(&self) -> u32 {
        self.island_index
    }

    /// How long the body has stayed within the sleep movement tolerance (s).
    pub fn sleep_test_timer(&self) -> f32 {
        self.sleep_test_timer
    }

    /// The spheres the 3 sleep test points stayed in since the timer started, with centers
    /// relative to the returned offset.
    pub fn sleep_test_spheres(&self) -> (RVec3, [Sphere; 3]) {
        (self.sleep_test_offset, self.sleep_test_spheres)
    }

    pub fn allow_sleeping(&self) -> bool {
        self.allow_sleeping
    }

    /// Restarts the sleep test around the given test points.
    pub(crate) fn reset_sleep_test_spheres(&mut self, points: &[RVec3; 3]) {
        self.sleep_test_offset = points[0];
        for (sphere, &p) in self.sleep_test_spheres.iter_mut().zip(points) {
            *sphere = Sphere::new(to_vec3a(p - points[0]), 0.0);
        }
        self.sleep_test_timer = 0.0;
    }

    /// Grows the sleep test spheres to the new test points. Returns true when the body has been
    /// within `max_movement` for `time_before_sleep` seconds.
    pub(crate) fn update_sleep_state(
        &mut self,
        points: &[RVec3; 3],
        dt: f32,
        max_movement: f32,
        time_before_sleep: f32,
    ) -> bool {
        for (sphere, &p) in self.sleep_test_spheres.iter_mut().zip(points) {
            sphere.encapsulate_point(to_vec3a(p - self.sleep_test_offset));
            if sphere.radius > max_movement {
                self.reset_sleep_test_spheres(points);
                return false;
            }
        }
        self.sleep_test_timer += dt;
        self.sleep_test_timer >= time_before_sleep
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

    /// Sets the inverse mass directly (no allowed DOF masking).
    pub fn set_inverse_mass(&mut self, inv_mass: f32) {
        self.inv_mass = inv_mass;
    }

    /// Sets the body space inverse inertia directly (no allowed DOF masking).
    pub fn set_local_space_inverse_inertia(&mut self, inv_inertia: Mat3A) {
        self.inv_inertia = inv_inertia;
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

    /// Sets the velocity (locked axes zeroed), then clamps it to the max linear velocity.
    pub fn set_linear_velocity_clamped(&mut self, v: Vec3A) {
        self.set_linear_velocity(v);
        self.clamp_linear_velocity();
    }

    /// Sets the angular velocity (locked axes zeroed), then clamps it to the max angular velocity.
    pub fn set_angular_velocity_clamped(&mut self, w: Vec3A) {
        self.set_angular_velocity(w);
        self.clamp_angular_velocity();
    }

    pub fn clamp_linear_velocity(&mut self) {
        let len_sq = self.linear_velocity.length_squared();
        debug_assert!(len_sq.is_finite());
        if len_sq > self.max_linear_velocity * self.max_linear_velocity {
            self.linear_velocity *= self.max_linear_velocity / len_sq.sqrt();
        }
    }

    pub fn clamp_angular_velocity(&mut self) {
        let len_sq = self.angular_velocity.length_squared();
        debug_assert!(len_sq.is_finite());
        if len_sq > self.max_angular_velocity * self.max_angular_velocity {
            self.angular_velocity *= self.max_angular_velocity / len_sq.sqrt();
        }
    }

    /// Velocity of a point given relative to the center of mass (world space).
    pub fn point_velocity_com(&self, point_relative_to_com: Vec3A) -> Vec3A {
        self.linear_velocity + self.angular_velocity.cross(point_relative_to_com)
    }

    pub fn accumulated_force(&self) -> Vec3A {
        self.force
    }

    pub fn accumulated_torque(&self) -> Vec3A {
        self.torque
    }

    pub fn reset_force_and_torque(&mut self) {
        self.force = Vec3A::ZERO;
        self.torque = Vec3A::ZERO;
    }

    pub fn set_num_velocity_steps_override(&mut self, n: u32) {
        self.num_velocity_steps_override = n;
    }

    pub fn set_num_position_steps_override(&mut self, n: u32) {
        self.num_position_steps_override = n;
    }

    /// Scales mass and inertia so the body weighs `mass`.
    pub fn scale_to_mass(&mut self, mass: f32) {
        debug_assert!(self.inv_mass > 0.0 && mass > 0.0);
        let new_inv_mass = 1.0 / mass;
        self.inv_inertia *= new_inv_mass / self.inv_mass;
        self.inv_mass = new_inv_mass;
    }

    /// World space inverse inertia for a body at `rotation`; rows and columns of locked rotation
    /// axes are zero.
    pub fn inverse_inertia_for_rotation(&self, rotation: &Mat3A) -> Mat3A {
        let m = *rotation * self.inv_inertia * rotation.transpose();
        let mask = self.allowed_dofs.rotation_mask();
        Mat3A::from_cols(
            m.x_axis * mask * mask.x,
            m.y_axis * mask * mask.y,
            m.z_axis * mask * mask.z,
        )
    }

    /// `I^-1 v` in world space for a body at `rotation`, with locked rotation axes zeroed.
    pub fn multiply_world_space_inverse_inertia_by_vector(
        &self,
        rotation: Quat,
        v: Vec3A,
    ) -> Vec3A {
        let mask = self.allowed_dofs.rotation_mask();
        let local = rotation.inverse() * (v * mask);
        (rotation * (self.inv_inertia * local)) * mask
    }

    /// Sets the velocities that move the center of mass by `delta_position` and rotate by
    /// `delta_rotation` in `dt`.
    pub fn move_kinematic(&mut self, delta_position: Vec3A, delta_rotation: Quat, dt: f32) {
        self.linear_velocity = (delta_position / dt) * self.allowed_dofs.translation_mask();
        self.angular_velocity =
            angular_velocity_of(delta_rotation, dt) * self.allowed_dofs.rotation_mask();
    }

    /// Integrates gravity, accumulated force and torque, then damping and the velocity limits.
    pub(crate) fn apply_force_torque_and_drag(&mut self, rotation: Quat, gravity: Vec3A, dt: f32) {
        self.linear_velocity = (self.linear_velocity
            + dt * (self.gravity_factor * gravity + self.inv_mass * self.force))
            * self.allowed_dofs.translation_mask();
        self.angular_velocity +=
            dt * self.multiply_world_space_inverse_inertia_by_vector(rotation, self.torque);
        // dv/dt = -c v integrated with the first Taylor term of e^(-c dt).
        self.linear_velocity *= (1.0 - self.linear_damping * dt).max(0.0);
        self.angular_velocity *= (1.0 - self.angular_damping * dt).max(0.0);
        self.clamp_linear_velocity();
        self.clamp_angular_velocity();
    }

    /// Applies the torque `-w x I w`, keeping the angular momentum's magnitude so the explicit
    /// step adds no energy.
    pub(crate) fn apply_gyroscopic_force(&mut self, rotation: Quat, dt: f32) {
        if self.inv_inertia.determinant() == 0.0 {
            return; // every rotation axis is locked
        }
        let local_w = rotation.inverse() * self.angular_velocity;
        let momentum = self.inv_inertia.inverse() * local_w;
        let new_momentum = momentum - dt * local_w.cross(momentum);
        let len_sq = new_momentum.length_squared();
        let new_momentum = if len_sq > 0.0 {
            new_momentum * (momentum.length_squared() / len_sq).sqrt()
        } else {
            Vec3A::ZERO
        };
        self.angular_velocity = rotation * (self.inv_inertia * new_momentum);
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

    /// Writes what the simulation changes: velocities, accumulated force and torque, the sleep
    /// test and whether the body may sleep (plus the vertices of a soft body).
    pub fn save_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.linear_velocity);
        out.write(&self.angular_velocity);
        out.write(&self.force);
        out.write(&self.torque);
        out.write(&self.sleep_test_offset);
        for s in &self.sleep_test_spheres {
            out.write(&s.center);
            out.write(&s.radius);
        }
        out.write(&self.sleep_test_timer);
        out.write(&self.allow_sleeping);
        if let Some(soft) = &self.soft {
            soft.save_state(out);
        }
    }

    pub fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.linear_velocity);
        inp.read(&mut self.angular_velocity);
        inp.read(&mut self.force);
        inp.read(&mut self.torque);
        inp.read(&mut self.sleep_test_offset);
        for s in &mut self.sleep_test_spheres {
            inp.read(&mut s.center);
            inp.read(&mut s.radius);
        }
        inp.read(&mut self.sleep_test_timer);
        inp.read(&mut self.allow_sleeping);
        if let Some(soft) = &mut self.soft {
            soft.restore_state(inp);
        }
    }
}

/// Angular velocity that rotates by `q` in `dt` (shortest way round).
pub(crate) fn angular_velocity_of(q: Quat, dt: f32) -> Vec3A {
    let q = if q.w < 0.0 { -q } else { q };
    let xyz = Vec3A::new(q.x, q.y, q.z);
    let len_sq = xyz.length_squared();
    // Below this sin(x) ~ x is accurate to 7e-5 and acos(w) would lose precision.
    if len_sq < 4.0e-4 {
        return (2.0 / dt) * xyz;
    }
    let angle = 2.0 * acos(q.w);
    (xyz / (len_sq.sqrt() * dt)) * angle
}
