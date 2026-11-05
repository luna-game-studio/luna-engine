//! Run time state of a soft body and its sub-stepped XPBD update.

use std::sync::Arc;

use super::SoftBodyCreationSettings;
use super::shared_settings::{
    DihedralBend, Edge, Face, Lra, RodBendTwist, RodStretchShear, SoftBodySharedSettings,
    UpdateGroup, Volume, acos_approximate, sign,
};
use crate::body::MotionProperties;
use crate::geometry::AABox;
use crate::material::MaterialRef;
use crate::math::{Mat3A, PI, Quat, Vec3A, Vec4, square};
use crate::settings::PhysicsSettings;
use crate::shape::MassProperties;
use crate::stream::{StreamIn, StreamOut};

/// A simulated particle; positions and velocities are relative to the body's center of mass
/// transform. Change the velocity or inverse mass to drive it; moving it directly can skip
/// collisions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoftBodyVertex {
    pub(crate) previous_position: Vec3A,
    pub position: Vec3A,
    pub velocity: Vec3A,
    pub inv_mass: f32,
}

/// Orientation of a Cosserat rod, relative to the body.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RodState {
    rotation: Quat,
    angular_velocity: Vec3A,
    /// The rotation at the start of the current sub step.
    previous_rotation: Quat,
}

/// The soft body part of a body's motion properties: shared settings plus per body vertices
/// and rods.
#[derive(Clone, Debug)]
pub struct SoftBodyMotionProperties {
    settings: Arc<SoftBodySharedSettings>,
    vertices: Vec<SoftBodyVertex>,
    rod_states: Vec<RodState>,
    local_bounds: AABox,
    /// Bounds after one more step at the current velocities (for finding colliders early).
    local_predicted_bounds: AABox,
    num_iterations: u32,
    pressure: f32,
    vertex_radius: f32,
    update_position: bool,
    faces_double_sided: bool,
}

/// What one update hands back to the world.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SoftBodyStepResult {
    /// World space movement of the body origin that recenters it on its vertices.
    pub delta_position: Vec3A,
    pub can_sleep: bool,
}

/// `(v, 0) * q`.
fn multiply_imaginary(v: Vec3A, q: Quat) -> Quat {
    Quat::from_xyzw(v.x, v.y, v.z, 0.0) * q
}

impl SoftBodyMotionProperties {
    /// Writes the vertex positions and velocities, rod rotations and the bounds.
    pub fn save_state(&self, out: &mut dyn StreamOut) {
        for v in &self.vertices {
            out.write(&v.position);
            out.write(&v.velocity);
        }
        for r in &self.rod_states {
            out.write(&r.rotation);
            out.write(&r.angular_velocity);
        }
        for b in [&self.local_bounds, &self.local_predicted_bounds] {
            out.write(&b.min);
            out.write(&b.max);
        }
    }

    pub fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        for v in &mut self.vertices {
            inp.read(&mut v.position);
            inp.read(&mut v.velocity);
        }
        for r in &mut self.rod_states {
            inp.read(&mut r.rotation);
            inp.read(&mut r.angular_velocity);
        }
        for b in [&mut self.local_bounds, &mut self.local_predicted_bounds] {
            inp.read(&mut b.min);
            inp.read(&mut b.max);
        }
    }

    pub(crate) fn new(s: &SoftBodyCreationSettings) -> Self {
        assert!(
            s.settings.is_optimized(),
            "call optimize() on the shared settings before creating a soft body"
        );
        let rotation = if s.make_rotation_identity {
            s.rotation
        } else {
            Quat::IDENTITY
        };
        let mut local_bounds = AABox::EMPTY;
        let vertices = s
            .settings
            .vertices
            .iter()
            .map(|v| {
                let position = rotation * Vec3A::from(v.position);
                local_bounds.encapsulate(position);
                SoftBodyVertex {
                    previous_position: position,
                    position,
                    velocity: rotation * Vec3A::from(v.velocity),
                    inv_mass: v.inv_mass,
                }
            })
            .collect();
        let rod_states = s
            .settings
            .rod_stretch_shear_constraints
            .iter()
            .map(|r| RodState {
                rotation: rotation * r.bishop,
                angular_velocity: Vec3A::ZERO,
                previous_rotation: Quat::IDENTITY,
            })
            .collect();
        debug_assert!(s.vertex_radius >= 0.0);
        Self {
            settings: s.settings.clone(),
            vertices,
            rod_states,
            local_bounds,
            local_predicted_bounds: local_bounds,
            num_iterations: s.num_iterations,
            pressure: s.pressure,
            vertex_radius: s.vertex_radius,
            update_position: s.update_position,
            faces_double_sided: s.faces_double_sided,
        }
    }

    pub fn settings(&self) -> &Arc<SoftBodySharedSettings> {
        &self.settings
    }

    pub fn vertices(&self) -> &[SoftBodyVertex] {
        &self.vertices
    }

    pub fn vertices_mut(&mut self) -> &mut [SoftBodyVertex] {
        &mut self.vertices
    }

    pub fn vertex(&self, index: usize) -> &SoftBodyVertex {
        &self.vertices[index]
    }

    pub fn vertex_mut(&mut self, index: usize) -> &mut SoftBodyVertex {
        &mut self.vertices[index]
    }

    /// Orientation of rod `index`, relative to the body.
    pub fn rod_rotation(&self, index: usize) -> Quat {
        self.rod_states[index].rotation
    }

    pub fn rod_angular_velocity(&self, index: usize) -> Vec3A {
        self.rod_states[index].angular_velocity
    }

    pub fn faces(&self) -> &[Face] {
        &self.settings.faces
    }

    pub fn materials(&self) -> &[MaterialRef] {
        &self.settings.materials
    }

    /// Solver sub steps per collision step.
    pub fn num_iterations(&self) -> u32 {
        self.num_iterations
    }

    pub fn set_num_iterations(&mut self, n: u32) {
        self.num_iterations = n;
    }

    /// n·R·T of the enclosed gas (0 disables pressure).
    pub fn pressure(&self) -> f32 {
        self.pressure
    }

    pub fn set_pressure(&mut self, pressure: f32) {
        self.pressure = pressure;
    }

    /// Whether the body follows its vertices (off for things attached to the static world).
    pub fn update_position(&self) -> bool {
        self.update_position
    }

    pub fn set_update_position(&mut self, on: bool) {
        self.update_position = on;
    }

    pub fn faces_double_sided(&self) -> bool {
        self.faces_double_sided
    }

    pub fn set_faces_double_sided(&mut self, on: bool) {
        self.faces_double_sided = on;
    }

    /// Particle radius, keeps vertices this far from what they collide with.
    pub fn vertex_radius(&self) -> f32 {
        self.vertex_radius
    }

    pub fn set_vertex_radius(&mut self, radius: f32) {
        debug_assert!(radius >= 0.0);
        self.vertex_radius = radius;
    }

    /// Bounds of the vertices as of the last update, relative to the body.
    pub fn local_bounds(&self) -> &AABox {
        &self.local_bounds
    }

    /// Volume enclosed by the faces (negative when the surface is inside out).
    pub fn volume(&self) -> f32 {
        self.volume_times_six() / 6.0
    }

    fn volume_times_six(&self) -> f32 {
        // The origin is near the center of the bounds, which keeps this accurate.
        self.settings
            .faces
            .iter()
            .map(|f| {
                let [x1, x2, x3] = f.vertex.map(|v| self.vertices[v as usize].position);
                x1.cross(x2).dot(x3)
            })
            .sum()
    }

    /// Mass and inertia of the vertices (infinite when any vertex is kinematic).
    pub(crate) fn mass_properties(&self) -> Option<MassProperties> {
        let mut mp = MassProperties {
            mass: 0.0,
            inertia: Mat3A::ZERO,
        };
        for v in &self.vertices {
            if v.inv_mass <= 0.0 {
                return None;
            }
            let (p, mass) = (v.position, 1.0 / v.inv_mass);
            mp.mass += mass;
            let cols = [
                &mut mp.inertia.x_axis,
                &mut mp.inertia.y_axis,
                &mut mp.inertia.z_axis,
            ];
            for (j, col) in cols.into_iter().enumerate() {
                for i in 0..3 {
                    col[i] += if i == j {
                        mass * (square(p[(i + 1) % 3]) + square(p[(i + 2) % 3]))
                    } else {
                        -mass * p[i] * p[j]
                    };
                }
            }
        }
        Some(mp)
    }

    /// Advances the soft body by `dt` (sub stepped `num_iterations` times). `mp` is the body's
    /// motion properties (damping, force, velocity limits, sleep state); `rotation` the body's
    /// rotation; `gravity` the world gravity.
    pub(crate) fn update(
        &mut self,
        mp: &mut MotionProperties,
        rotation: Quat,
        gravity: Vec3A,
        settings: &PhysicsSettings,
        dt: f32,
    ) -> SoftBodyStepResult {
        let gravity = rotation.inverse() * (mp.gravity_factor * gravity);
        let n = self.num_iterations;
        let sub_dt = dt / n as f32;
        // Our integrator moves Sum(i * g * dt^2, i = 1..n) under gravity, more than g t^2 / 2.
        let displacement_due_to_gravity = (0.5 * (n * (n + 1)) as f32 * square(sub_dt)) * gravity;

        // shortcut: no colliding bodies are gathered yet, so vertices never get collision
        // planes; the rigid body coupling collects them (per shape collide_soft_body_vertices)
        // before the iterations.

        // The first iteration always runs.
        for _ in 0..n.max(1) {
            self.apply_pressure(sub_dt);
            self.integrate_positions(mp, gravity, sub_dt);
            // Groups touch disjoint vertices, so their order does not change the result.
            for group in 0..self.settings.update_groups.len() {
                self.process_group(group, sub_dt);
            }
            self.update_velocities(sub_dt);
        }
        self.update_state(mp, rotation, settings, dt, displacement_due_to_gravity)
    }

    fn apply_pressure(&mut self, dt: f32) {
        if self.pressure <= 0.0 {
            return;
        }
        let six_volume = self.volume_times_six();
        if six_volume <= 0.0 {
            return;
        }
        // p = n R T / V, impulse = p A dt; 6 V and twice the area cancel the factors below.
        let coefficient = self.pressure * dt / six_volume;
        for f in &self.settings.faces {
            let [x1, x2, x3] = f.vertex.map(|v| self.vertices[v as usize].position);
            let impulse = coefficient * (x2 - x1).cross(x3 - x1);
            for &i in &f.vertex {
                let v = &mut self.vertices[i as usize];
                v.velocity += v.inv_mass * impulse;
            }
        }
    }

    fn integrate_positions(&mut self, mp: &MotionProperties, gravity: Vec3A, dt: f32) {
        let damping = (1.0 - mp.linear_damping * dt).max(0.0);
        let sub_step_gravity = gravity * dt;
        // The body force is spread over all vertices.
        let sub_step_impulse = mp.force * dt / (self.vertices.len() as f32).max(1.0);
        for v in &mut self.vertices {
            if v.inv_mass > 0.0 {
                v.velocity += sub_step_gravity + sub_step_impulse * v.inv_mass;
                v.velocity *= damping;
            }
            v.previous_position = v.position;
            v.position += v.velocity * dt;
        }
        let half_dt = 0.5 * dt;
        for r in &mut self.rod_states {
            r.angular_velocity *= damping;
            let rotation = r.rotation;
            r.previous_rotation = rotation;
            r.rotation =
                (rotation + multiply_imaginary(r.angular_velocity, rotation) * half_dt).normalize();
        }
    }

    fn process_group(&mut self, group: usize, dt: f32) {
        let s = &*self.settings;
        let start = if group > 0 {
            s.update_groups[group - 1]
        } else {
            UpdateGroup::default()
        };
        let end = s.update_groups[group];
        let inv_dt_sq = 1.0 / square(dt);
        let range = |a: u32, b: u32| a as usize..b as usize;
        let v = &mut self.vertices;
        apply_volume(
            &s.volume_constraints[range(start.volume_end, end.volume_end)],
            v,
            inv_dt_sq,
        );
        apply_dihedral_bend(
            &s.dihedral_bend_constraints[range(start.dihedral_bend_end, end.dihedral_bend_end)],
            v,
            inv_dt_sq,
        );
        // Skinned constraints are solved here once skinning exists.
        apply_edges(
            &s.edge_constraints[range(start.edge_end, end.edge_end)],
            v,
            inv_dt_sq,
        );
        let rods = range(start.rod_stretch_shear_end, end.rod_stretch_shear_end);
        apply_rod_stretch_shear(
            &s.rod_stretch_shear_constraints[rods.clone()],
            &mut self.rod_states[rods],
            v,
            inv_dt_sq,
        );
        apply_rod_bend_twist(
            &s.rod_bend_twist_constraints[range(start.rod_bend_twist_end, end.rod_bend_twist_end)],
            &s.rod_stretch_shear_constraints,
            &mut self.rod_states,
            inv_dt_sq,
        );
        apply_lra(&s.lra_constraints[range(start.lra_end, end.lra_end)], v);
    }

    /// The XPBD velocity update: velocity is the distance moved this sub step.
    fn update_velocities(&mut self, dt: f32) {
        for v in &mut self.vertices {
            if v.inv_mass > 0.0 {
                v.velocity = (v.position - v.previous_position) / dt;
            }
        }
        let two_div_dt = 2.0 / dt;
        for r in &mut self.rod_states {
            let q = r.rotation * r.previous_rotation.conjugate();
            r.angular_velocity = two_div_dt * Vec3A::new(q.x, q.y, q.z);
        }
    }

    /// Clamps velocities, sets the body velocity to the vertex average, recenters the body on
    /// its vertices, updates the bounds and runs the sleep test.
    fn update_state(
        &mut self,
        mp: &mut MotionProperties,
        rotation: Quat,
        settings: &PhysicsSettings,
        dt: f32,
        displacement_due_to_gravity: Vec3A,
    ) -> SoftBodyStepResult {
        let max_linear_velocity_sq = square(mp.max_linear_velocity);
        let mut max_v_sq = 0.0f32;
        let (mut linear, mut angular) = (Vec3A::ZERO, Vec3A::ZERO);
        self.local_bounds = AABox::EMPTY;
        self.local_predicted_bounds = AABox::EMPTY;
        for v in &mut self.vertices {
            let v_sq = v.velocity.length_squared();
            max_v_sq = max_v_sq.max(v_sq);
            if v_sq > max_linear_velocity_sq {
                v.velocity *= (max_linear_velocity_sq / v_sq).sqrt();
            }
            linear += v.velocity;
            angular += v.position.cross(v.velocity);
            self.local_bounds.encapsulate(v.position);
            self.local_predicted_bounds
                .encapsulate(v.position + v.velocity * dt + displacement_due_to_gravity);
        }
        let divider = self.vertices.len().max(1) as f32;
        mp.set_linear_velocity_clamped(rotation * (linear / divider));
        mp.set_angular_velocity(rotation * (angular / divider));

        let mut delta_position = Vec3A::ZERO;
        if self.update_position {
            let delta = self.local_bounds.center();
            delta_position = rotation * delta;
            for v in &mut self.vertices {
                v.position -= delta;
            }
            self.local_bounds.translate(-delta);
            self.local_predicted_bounds.translate(-delta);
        }

        // The squared speed is compared to the unsquared threshold, as the reference does.
        let can_sleep = if !mp.allow_sleeping {
            false
        } else if max_v_sq > settings.point_velocity_sleep_threshold {
            mp.sleep_test_timer = 0.0;
            false
        } else {
            mp.sleep_test_timer += dt;
            mp.sleep_test_timer >= settings.time_before_sleep
        };
        mp.force = Vec3A::ZERO;
        SoftBodyStepResult {
            delta_position,
            can_sleep,
        }
    }
}

fn apply_volume(constraints: &[Volume], v: &mut [SoftBodyVertex], inv_dt_sq: f32) {
    for c in constraints {
        let [i1, i2, i3, i4] = c.vertex.map(|i| i as usize);
        let (x1, x2, x3, x4) = (
            v[i1].position,
            v[i2].position,
            v[i3].position,
            v[i4].position,
        );
        let (x1x2, x1x3, x1x4) = (x2 - x1, x3 - x1, x4 - x1);
        let constraint = x1x2.cross(x1x3).dot(x1x4).abs() - c.six_rest_volume;
        let d1c = (x4 - x2).cross(x3 - x2);
        let d2c = x1x3.cross(x1x4);
        let d3c = x1x4.cross(x1x2);
        let d4c = x1x2.cross(x1x3);
        let (w1, w2, w3, w4) = (
            v[i1].inv_mass,
            v[i2].inv_mass,
            v[i3].inv_mass,
            v[i4].inv_mass,
        );
        let denom = w1 * d1c.length_squared()
            + w2 * d2c.length_squared()
            + w3 * d3c.length_squared()
            + w4 * d4c.length_squared()
            + c.compliance * inv_dt_sq;
        if denom < 1.0e-12 {
            continue;
        }
        let minus_lambda = constraint / denom;
        v[i1].position = x1 - minus_lambda * w1 * d1c;
        v[i2].position = x2 - minus_lambda * w2 * d2c;
        v[i3].position = x3 - minus_lambda * w3 * d3c;
        v[i4].position = x4 - minus_lambda * w4 * d4c;
    }
}

fn apply_dihedral_bend(constraints: &[DihedralBend], v: &mut [SoftBodyVertex], inv_dt_sq: f32) {
    for b in constraints {
        let [i0, i1, i2, i3] = b.vertex.map(|i| i as usize);
        let (x0, x1, x2, x3) = (
            v[i0].position,
            v[i1].position,
            v[i2].position,
            v[i3].position,
        );
        //    x2
        //   /  \
        //  x0--x1   triangles (x0, x1, x2) and (x0, x1, x3) share the edge x0-x1
        //   \  /
        //    x3
        let e = x1 - x0;
        let e_len = e.length();
        if e_len < 1.0e-6 {
            continue;
        }
        let (x1x2, x1x3) = (x2 - x1, x3 - x1);
        let mut n1 = (x2 - x0).cross(x1x2);
        let mut n2 = x1x3.cross(x3 - x0);
        let (n1_len_sq, n2_len_sq) = (n1.length_squared(), n2.length_squared());
        let n1_len_sq_n2_len_sq = n1_len_sq * n2_len_sq;
        if n1_len_sq_n2_len_sq < 1.0e-24 {
            continue;
        }
        // The sign makes the constraint correct where the gradients would need negating.
        let d = n1.dot(n2) / n1_len_sq_n2_len_sq.sqrt();
        let mut c = sign(n2.cross(n1).dot(e)) * acos_approximate(d) - b.initial_angle;
        if c > PI {
            c -= 2.0 * PI;
        } else if c < -PI {
            c += 2.0 * PI;
        }
        // Gradients from strain based dynamics; they sum to zero.
        n1 /= n1_len_sq;
        n2 /= n2_len_sq;
        let d0c = (x1x2.dot(e) * n1 + x1x3.dot(e) * n2) / e_len;
        let d2c = e_len * n1;
        let d3c = e_len * n2;
        let d1c = -d0c - d2c - d3c;
        let (w0, w1, w2, w3) = (
            v[i0].inv_mass,
            v[i1].inv_mass,
            v[i2].inv_mass,
            v[i3].inv_mass,
        );
        let denom = w0 * d0c.length_squared()
            + w1 * d1c.length_squared()
            + w2 * d2c.length_squared()
            + w3 * d3c.length_squared()
            + b.compliance * inv_dt_sq;
        if denom < 1.0e-12 {
            continue;
        }
        let minus_lambda = c / denom;
        v[i0].position = x0 - minus_lambda * w0 * d0c;
        v[i1].position = x1 - minus_lambda * w1 * d1c;
        v[i2].position = x2 - minus_lambda * w2 * d2c;
        v[i3].position = x3 - minus_lambda * w3 * d3c;
    }
}

fn apply_edges(constraints: &[Edge], v: &mut [SoftBodyVertex], inv_dt_sq: f32) {
    for e in constraints {
        let [i0, i1] = e.vertex.map(|i| i as usize);
        let (x0, x1) = (v[i0].position, v[i1].position);
        let delta = x1 - x0;
        let length = delta.length();
        let denom = length * (v[i0].inv_mass + v[i1].inv_mass + e.compliance * inv_dt_sq);
        if denom < 1.0e-12 {
            continue;
        }
        let correction = delta * (length - e.rest_length) / denom;
        v[i0].position = x0 + v[i0].inv_mass * correction;
        v[i1].position = x1 - v[i1].inv_mass * correction;
    }
}

fn apply_rod_stretch_shear(
    rods: &[RodStretchShear],
    states: &mut [RodState],
    v: &mut [SoftBodyVertex],
    inv_dt_sq: f32,
) {
    for (r, state) in rods.iter().zip(states) {
        let [i0, i1] = r.vertex.map(|i| i as usize);
        let denom = v[i0].inv_mass
            + v[i1].inv_mass
            + 4.0 * r.inv_mass * square(r.length)
            + r.compliance * inv_dt_sq;
        if denom < 1.0e-12 {
            continue;
        }
        let (x0, x1) = (v[i0].position, v[i1].position);
        let rotation = state.rotation;
        let d3 = rotation * Vec3A::Z;
        let delta = (x1 - x0 - d3 * r.length) / denom;
        v[i0].position = x0 + v[i0].inv_mass * delta;
        v[i1].position = x1 - v[i1].inv_mass * delta;
        // q * (0, 0, -1, 0)
        let q_e3_bar = Quat::from_xyzw(-rotation.y, rotation.x, -rotation.w, rotation.z);
        let rotation =
            rotation + multiply_imaginary(delta, q_e3_bar) * (2.0 * r.inv_mass * r.length);
        state.rotation = rotation.normalize();
    }
}

fn apply_rod_bend_twist(
    constraints: &[RodBendTwist],
    rods: &[RodStretchShear],
    states: &mut [RodState],
    inv_dt_sq: f32,
) {
    for c in constraints {
        let [r1, r2] = c.rod.map(|r| r as usize);
        let (rod1, rod2) = (&rods[r1], &rods[r2]);
        let denom = rod1.inv_mass + rod2.inv_mass + c.compliance * inv_dt_sq;
        if denom < 1.0e-12 {
            continue;
        }
        let (rotation1, rotation2) = (states[r1].rotation, states[r2].rotation);
        let omega = Vec4::from(rotation1.conjugate() * rotation2);
        let omega0 = Vec4::from(c.omega0);
        let (minus, plus) = (omega - omega0, omega + omega0);
        // The shortest of the two rotations; the real part of the Darboux vector is dropped.
        let mut delta = if plus.dot(plus) < minus.dot(minus) {
            plus
        } else {
            minus
        } / denom;
        delta.w = 0.0;
        let delta = Quat::from_vec4(delta);
        let delta_rod2 = (rotation1 * delta) * rod2.inv_mass;
        states[r1].rotation = (rotation1 + (rotation2 * delta) * rod1.inv_mass).normalize();
        states[r2].rotation = (rotation2 - delta_rod2).normalize();
    }
}

fn apply_lra(constraints: &[Lra], v: &mut [SoftBodyVertex]) {
    for l in constraints {
        let x0 = v[l.vertex[0] as usize].position;
        let v1 = &mut v[l.vertex[1] as usize];
        let delta = v1.position - x0;
        let delta_len_sq = delta.length_squared();
        if delta_len_sq > square(l.max_distance) {
            v1.position = x0 + delta * (l.max_distance / delta_len_sq.sqrt());
        }
    }
}
