//! Run time state of a soft body and its sub-stepped XPBD update.

use std::sync::Arc;

use glam::Mat4;
use rayon::prelude::*;

use super::collision::{CollidingShape, SoftBodyCollisions, ccd_contact_index};
use super::shared_settings::{
    DihedralBend, Edge, Face, Lra, RodBendTwist, RodStretchShear, Skinned, SoftBodySharedSettings,
    UpdateGroup, Volume, acos_approximate, sign,
};
use super::{SoftBodyCreationSettings, SoftBodyVertex};
use crate::body::{BodyId, MotionProperties, MotionType};
use crate::disjoint::DisjointSlice;
use crate::geometry::{AABox, Plane};
use crate::material::MaterialRef;
use crate::math::{Mat3A, PI, Quat, RVec3, Vec3A, Vec4, square, to_rvec3};
use crate::settings::PhysicsSettings;
use crate::shape::MassProperties;
use crate::stream::{StreamIn, StreamOut};

/// Orientation of a Cosserat rod, relative to the body.
#[derive(Clone, Copy, Debug, PartialEq)]
struct RodState {
    rotation: Quat,
    angular_velocity: Vec3A,
    /// The rotation at the start of the current sub step.
    previous_rotation: Quat,
}

/// Where the skinning puts a vertex, relative to the skin transform.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SkinState {
    /// The skinned position of the previous skinning; the solver moves from it to `position`.
    previous_position: Vec3A,
    position: Vec3A,
    normal: Vec3A,
}

impl Default for SkinState {
    fn default() -> Self {
        Self {
            previous_position: Vec3A::ZERO,
            position: Vec3A::NAN,
            normal: Vec3A::NAN,
        }
    }
}

/// The soft body part of a body's motion properties: shared settings plus per body vertices,
/// rods and skinned positions.
#[derive(Clone, Debug)]
pub struct SoftBodyMotionProperties {
    settings: Arc<SoftBodySharedSettings>,
    vertices: Vec<SoftBodyVertex>,
    rod_states: Vec<RodState>,
    /// One per vertex when there are skinned constraints (only skinned vertices are filled in).
    skin_state: Vec<SkinState>,
    /// Places the skinned positions in the world (center of mass position and rotation).
    skin_state_transform: (RVec3, Quat),
    local_bounds: AABox,
    /// Bounds after one more step at the current velocities (for finding colliders early).
    local_predicted_bounds: AABox,
    num_iterations: u32,
    pressure: f32,
    skinned_max_distance_multiplier: f32,
    vertex_radius: f32,
    update_position: bool,
    faces_double_sided: bool,
    enable_skin_constraints: bool,
    /// The skinning ran since the last update, so the solver can interpolate from the previous
    /// skinned positions.
    skin_state_previous_position_valid: bool,
    /// Something touched a vertex this step (the contact listener hears about it).
    pub(crate) need_contact_callback: bool,
    /// Bodies whose sweep hit this soft body this step (see `ccd_contact_index`).
    pub(crate) ccd_contacts: Vec<BodyId>,
    /// The parallel update groups touch disjoint vertices and rods (checked on creation).
    parallel_groups: bool,
}

/// What one update hands back to the world.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SoftBodyStepResult {
    /// World space movement of the body origin that recenters it on its vertices.
    pub delta_position: Vec3A,
    pub can_sleep: bool,
}

/// Per update constants, in the space of the soft body.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UpdateContext {
    /// Rotation of the soft body (to bring velocities to world space).
    pub rotation: Quat,
    pub gravity: Vec3A,
    pub dt: f32,
    pub sub_dt: f32,
    /// How far gravity moves a vertex over all sub steps.
    pub displacement_due_to_gravity: Vec3A,
}

impl UpdateContext {
    pub fn new(
        mp: &MotionProperties,
        num_iterations: u32,
        rotation: Quat,
        gravity: Vec3A,
        dt: f32,
    ) -> Self {
        let gravity = rotation.inverse() * (mp.gravity_factor * gravity);
        let n = num_iterations;
        let sub_dt = dt / n as f32;
        // Our integrator moves Sum(i * g * dt^2, i = 1..n) under gravity, more than g t^2 / 2.
        let displacement_due_to_gravity = (0.5 * (n * (n + 1)) as f32 * square(sub_dt)) * gravity;
        Self {
            rotation,
            gravity,
            dt,
            sub_dt,
            displacement_due_to_gravity,
        }
    }
}

/// `(v, 0) * q`.
fn multiply_imaginary(v: Vec3A, q: Quat) -> Quat {
    Quat::from_xyzw(v.x, v.y, v.z, 0.0) * q
}

/// Vertices that the parallel update groups share: each group touches only its own vertices,
/// and every access is a short read or write of one element.
#[derive(Clone, Copy)]
struct Particles<'a>(DisjointSlice<'a, SoftBodyVertex>);

impl Particles<'_> {
    fn x(&self, i: u32) -> Vec3A {
        // SAFETY: no other group touches vertex `i` (checked when the body was created).
        unsafe { self.0.get(i as usize) }.position
    }
    fn w(&self, i: u32) -> f32 {
        // SAFETY: as above.
        unsafe { self.0.get(i as usize) }.inv_mass
    }
    fn set_x(&self, i: u32, p: Vec3A) {
        // SAFETY: as above, and no reference to the vertex is held across this write.
        unsafe { self.0.get_mut(i as usize) }.position = p;
    }
}

/// Rod states shared by the parallel update groups like [`Particles`].
#[derive(Clone, Copy)]
struct Rods<'a>(DisjointSlice<'a, RodState>);

impl Rods<'_> {
    fn rotation(&self, i: u32) -> Quat {
        // SAFETY: no other group touches rod `i` (checked when the body was created).
        unsafe { self.0.get(i as usize) }.rotation
    }
    fn set_rotation(&self, i: u32, q: Quat) {
        // SAFETY: as above, and no reference to the rod is held across this write.
        unsafe { self.0.get_mut(i as usize) }.rotation = q;
    }
}

/// True when the parallel update groups (all but the last) touch disjoint, existing vertices
/// and rods, so they can be solved at the same time.
fn groups_are_disjoint(s: &SoftBodySharedSettings) -> bool {
    let n = s.update_groups.len().saturating_sub(1);
    let mut vertex_group = vec![u32::MAX; s.vertices.len()];
    let mut rod_group = vec![u32::MAX; s.rod_stretch_shear_constraints.len()];
    let claim = |owner: &mut [u32], i: u32, g: u32| match owner.get_mut(i as usize) {
        Some(o) if *o == u32::MAX || *o == g => {
            *o = g;
            true
        }
        _ => false,
    };
    let mut start = UpdateGroup::default();
    for (g, end) in s.update_groups[..n].iter().enumerate() {
        let g = g as u32;
        let r = |a: u32, b: u32| a as usize..b as usize;
        // Out of range groups panic in the solver anyway.
        let vertices = s.volume_constraints[r(start.volume_end, end.volume_end)]
            .iter()
            .flat_map(|c| c.vertex)
            .chain(
                s.dihedral_bend_constraints[r(start.dihedral_bend_end, end.dihedral_bend_end)]
                    .iter()
                    .flat_map(|c| c.vertex),
            )
            .chain(
                s.skinned_constraints[r(start.skinned_end, end.skinned_end)]
                    .iter()
                    .map(|c| c.vertex),
            )
            .chain(
                s.edge_constraints[r(start.edge_end, end.edge_end)]
                    .iter()
                    .flat_map(|c| c.vertex),
            )
            .chain(
                s.rod_stretch_shear_constraints
                    [r(start.rod_stretch_shear_end, end.rod_stretch_shear_end)]
                .iter()
                .flat_map(|c| c.vertex),
            )
            .chain(
                s.lra_constraints[r(start.lra_end, end.lra_end)]
                    .iter()
                    .flat_map(|c| c.vertex),
            );
        let rods = (start.rod_stretch_shear_end..end.rod_stretch_shear_end).chain(
            s.rod_bend_twist_constraints[r(start.rod_bend_twist_end, end.rod_bend_twist_end)]
                .iter()
                .flat_map(|c| c.rod),
        );
        for v in vertices {
            if !claim(&mut vertex_group, v, g) {
                return false;
            }
        }
        for rod in rods {
            if !claim(&mut rod_group, rod, g) {
                return false;
            }
        }
        start = *end;
    }
    true
}

impl SoftBodyMotionProperties {
    /// Writes the vertex positions and velocities, rod rotations, skinned positions and the
    /// bounds.
    pub fn save_state(&self, out: &mut dyn StreamOut) {
        for v in &self.vertices {
            out.write(&v.position);
            out.write(&v.velocity);
        }
        for r in &self.rod_states {
            out.write(&r.rotation);
            out.write(&r.angular_velocity);
        }
        for s in &self.skin_state {
            out.write(&s.previous_position);
            out.write(&s.position);
            out.write(&s.normal);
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
        // Read as bits: NaN marks a vertex that was not skinned yet.
        let mut read_bits = |v: &mut Vec3A| {
            let mut bits = v.to_array().map(f32::to_bits);
            inp.read(&mut bits);
            *v = Vec3A::from_array(bits.map(f32::from_bits));
        };
        for s in &mut self.skin_state {
            read_bits(&mut s.previous_position);
            read_bits(&mut s.position);
            read_bits(&mut s.normal);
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
                    velocity: rotation * Vec3A::from(v.velocity),
                    ..SoftBodyVertex::new(position, v.inv_mass)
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
        let skin_state = if s.settings.skinned_constraints.is_empty() {
            Vec::new()
        } else {
            vec![SkinState::default(); s.settings.vertices.len()]
        };
        debug_assert!(s.vertex_radius >= 0.0);
        Self {
            settings: s.settings.clone(),
            vertices,
            rod_states,
            skin_state,
            skin_state_transform: (RVec3::ZERO, Quat::IDENTITY),
            local_bounds,
            local_predicted_bounds: local_bounds,
            num_iterations: s.num_iterations,
            pressure: s.pressure,
            skinned_max_distance_multiplier: 1.0,
            vertex_radius: s.vertex_radius,
            update_position: s.update_position,
            faces_double_sided: s.faces_double_sided,
            enable_skin_constraints: true,
            skin_state_previous_position_valid: false,
            need_contact_callback: false,
            ccd_contacts: Vec::new(),
            parallel_groups: groups_are_disjoint(&s.settings),
        }
    }

    pub fn settings(&self) -> &Arc<SoftBodySharedSettings> {
        &self.settings
    }

    pub fn vertices(&self) -> &[SoftBodyVertex] {
        &self.vertices
    }

    /// The vertices, to change velocities or inverse masses. Positions changed here reach
    /// queries of the soft body at its next update.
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

    /// Whether queries (rays, shape collision and casts) hit the faces from behind too.
    pub fn faces_double_sided(&self) -> bool {
        self.faces_double_sided
    }

    pub fn set_faces_double_sided(&mut self, on: bool) {
        self.faces_double_sided = on;
    }

    /// Whether skinned constraints are solved (off: skinning only moves hard skinned vertices).
    pub fn enable_skin_constraints(&self) -> bool {
        self.enable_skin_constraints
    }

    pub fn set_enable_skin_constraints(&mut self, on: bool) {
        self.enable_skin_constraints = on;
    }

    /// Scales every skinned constraint's max distance; 0 hard skins all skinned vertices.
    pub fn skinned_max_distance_multiplier(&self) -> f32 {
        self.skinned_max_distance_multiplier
    }

    pub fn set_skinned_max_distance_multiplier(&mut self, multiplier: f32) {
        self.skinned_max_distance_multiplier = multiplier;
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

    /// Where the vertices are expected after the next update.
    pub(crate) fn local_predicted_bounds(&self) -> &AABox {
        &self.local_predicted_bounds
    }

    /// Volume enclosed by the faces (negative when the surface is inside out).
    pub fn volume(&self) -> f32 {
        self.volume_times_six() / 6.0
    }

    /// The world position and rotation that the skinned positions and normals are relative to.
    pub fn skinned_vertex_transform(&self) -> (RVec3, Quat) {
        self.skin_state_transform
    }

    /// Skinned positions of the previous skinning, one per vertex (only skinned vertices are
    /// meaningful). The solver moves the skin from these to the current positions.
    pub fn skinned_vertex_previous_positions(&self) -> impl Iterator<Item = Vec3A> + '_ {
        self.skin_state.iter().map(|s| s.previous_position)
    }

    /// Current skinned positions, one per vertex (only skinned vertices are meaningful).
    pub fn skinned_vertex_positions(&self) -> impl Iterator<Item = Vec3A> + '_ {
        self.skin_state.iter().map(|s| s.position)
    }

    /// Current skinned normals, one per vertex (only skinned vertices are meaningful).
    pub fn skinned_vertex_normals(&self) -> impl Iterator<Item = Vec3A> + '_ {
        self.skin_state.iter().map(|s| s.normal)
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

    /// Skins the vertices to `joint_matrices` (relative to the body's center of mass transform
    /// `com_position`/`com_rotation`) for the skinned constraints. `hard_skin_all` puts every
    /// skinned vertex on its skinned position and stops it (for teleports).
    pub fn skin_vertices(
        &mut self,
        com_position: RVec3,
        com_rotation: Quat,
        joint_matrices: &[Mat4],
        hard_skin_all: bool,
    ) {
        let s = &*self.settings;
        let skin_matrices: Vec<Mat4> = s
            .inv_bind_matrices
            .iter()
            .map(|b| joint_matrices[b.joint_index as usize] * b.inv_bind)
            .collect();
        self.skin_state_transform = (com_position, com_rotation);
        for c in &s.skinned_constraints {
            let bind_position = Vec3A::from(s.vertices[c.vertex as usize].position);
            let mut position = Vec3A::ZERO;
            // The first zero weight ends the list.
            for w in c.weights.iter().take_while(|w| w.weight != 0.0) {
                position += w.weight
                    * skin_matrices[w.inv_bind_index as usize].transform_point3a(bind_position);
            }
            let state = &mut self.skin_state[c.vertex as usize];
            state.previous_position = state.position;
            state.position = position;
        }
        for c in &s.skinned_constraints {
            let num_faces = (c.normal_info >> 24) as usize;
            let mut normal = Vec3A::ZERO;
            if num_faces > 0 {
                let start = (c.normal_info & 0xff_ffff) as usize;
                for &f in &s.skinned_constraint_normals[start..start + num_faces] {
                    let [v0, v1, v2] = s.faces[f as usize]
                        .vertex
                        .map(|v| self.skin_state[v as usize].position);
                    normal += (v1 - v0).cross(v2 - v0).normalize_or_zero();
                }
                normal = normal.normalize_or_zero();
            }
            self.skin_state[c.vertex as usize].normal = normal;
        }
        if hard_skin_all {
            for c in &s.skinned_constraints {
                let state = &mut self.skin_state[c.vertex as usize];
                state.previous_position = state.position;
                let vertex = &mut self.vertices[c.vertex as usize];
                vertex.position = state.position;
                vertex.velocity = Vec3A::ZERO;
            }
        } else if !self.enable_skin_constraints {
            // The constraints will not be solved, so only the hard skinned vertices follow.
            for c in s
                .skinned_constraints
                .iter()
                .filter(|c| c.max_distance == 0.0)
            {
                self.vertices[c.vertex as usize].position =
                    self.skin_state[c.vertex as usize].position;
            }
        }
        self.skin_state_previous_position_valid = true;
    }

    /// Finds the collision plane of every vertex against the colliding shapes, and which
    /// sensors contain a vertex.
    pub(crate) fn determine_collisions(&mut self, collisions: &mut SoftBodyCollisions) {
        for (i, cs) in collisions.shapes.iter().enumerate() {
            for leaf in collisions.leaves(cs.leaves) {
                leaf.shape.collide_soft_body_vertices(
                    &leaf.transform,
                    leaf.scale,
                    &mut self.vertices,
                    i as i32,
                );
            }
        }
        let SoftBodyCollisions {
            sensors,
            leaves,
            sensor_vertices,
            ..
        } = collisions;
        for sensor in sensors.iter_mut() {
            sensor_vertices.clear();
            sensor_vertices.extend(self.vertices.iter().map(|v| {
                let mut v = *v;
                v.reset_collision();
                v
            }));
            for leaf in &leaves[sensor.leaves.0 as usize..sensor.leaves.1 as usize] {
                leaf.shape.collide_soft_body_vertices(
                    &leaf.transform,
                    leaf.scale,
                    sensor_vertices,
                    0,
                );
            }
            sensor.has_contact = sensor_vertices.iter().any(|v| v.largest_penetration > 0.0);
            self.need_contact_callback |= sensor.has_contact;
        }
    }

    /// The solver iterations of one update (`num_iterations` sub steps; at least one).
    pub(crate) fn iterate(
        &mut self,
        mp: &MotionProperties,
        ctx: &UpdateContext,
        shapes: &mut [CollidingShape],
    ) {
        let n = self.num_iterations.max(1);
        for iteration in 1..=n {
            self.apply_pressure(ctx.sub_dt);
            self.integrate_positions(mp, ctx.gravity, ctx.sub_dt);
            self.apply_constraints(iteration, ctx.sub_dt);
            self.apply_collision_constraints_and_update_velocities(ctx, shapes);
        }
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

    /// Every update group: the parallel ones (on all threads when there are several), then the
    /// last, non-parallel one.
    fn apply_constraints(&mut self, iteration: u32, dt: f32) {
        let num_groups = self.settings.update_groups.len();
        let skin = SkinPass {
            enabled: self.enable_skin_constraints && !self.settings.skinned_constraints.is_empty(),
            // The skin moves from its previous to its current position over the iterations, so
            // the first one does not jump.
            factor: if self.skin_state_previous_position_valid {
                iteration as f32 / self.num_iterations as f32
            } else {
                1.0
            },
            max_distance_multiplier: self.skinned_max_distance_multiplier,
            states: &self.skin_state,
        };
        let s = &*self.settings;
        let particles = Particles(DisjointSlice::new(&mut self.vertices));
        let rods = Rods(DisjointSlice::new(&mut self.rod_states));
        let process = |g: usize| process_group(s, g, particles, rods, &skin, dt);
        let parallel = num_groups.saturating_sub(1);
        if self.parallel_groups && parallel > 1 {
            (0..parallel).into_par_iter().for_each(process);
        } else {
            (0..parallel).for_each(process);
        }
        if num_groups > 0 {
            process(num_groups - 1);
        }
    }

    /// Pushes vertices out of their collision planes (with friction and restitution, and the
    /// reaction on dynamic bodies), after the XPBD velocity update.
    fn apply_collision_constraints_and_update_velocities(
        &mut self,
        ctx: &UpdateContext,
        shapes: &mut [CollidingShape],
    ) {
        let dt = ctx.sub_dt;
        let restitution_threshold = -2.0 * ctx.gravity.length() * dt;
        let vertex_radius = self.vertex_radius;
        for v in &mut self.vertices {
            if v.inv_mass <= 0.0 {
                continue;
            }
            let prev_v = v.velocity;
            v.velocity = (v.position - v.previous_position) / dt;
            // Swept contacts (negative) have no shape to push against.
            if v.colliding_shape_index < 0 {
                continue;
            }
            let projected_distance = -v.collision_plane.signed_distance(v.position) + vertex_radius;
            if projected_distance <= 0.0 {
                continue;
            }
            v.has_contact = true;
            self.need_contact_callback = true;
            let cs = &mut shapes[v.colliding_shape_index as usize];
            let n = v.collision_plane.normal();
            // The velocity is already known, so this does not change it.
            v.position += n * projected_distance;

            // Friction after "Detailed Rigid Body Simulation with Extended Position Based
            // Dynamics" (Mueller et al., 3.6), with the mass term the paper misses:
            // dv = -vt * min(friction * penetration / (|vt| dt), 1), impulse p = dv / (w1 + w2).
            if cs.motion_type == MotionType::Dynamic {
                let r2 = v.position - cs.com_transform.translation;
                let v2 = cs.point_velocity(r2);
                let relative_velocity = v.velocity - v2;
                let v_normal = n * n.dot(relative_velocity);
                let v_tangential = relative_velocity - v_normal;
                let v_tangential_length = v_tangential.length();
                let vertex_inv_mass = cs.soft_body_inv_mass_scale * v.inv_mass;
                let r2_cross_n = r2.cross(n);
                let w2 = cs.inv_mass + r2_cross_n.dot(cs.inv_inertia * r2_cross_n);
                let w1_plus_w2 = vertex_inv_mass + w2;
                if w1_plus_w2 > 0.0 {
                    let mut dv = if v_tangential_length > 0.0 {
                        v_tangential
                            * (cs.friction * projected_distance / (v_tangential_length * dt))
                                .min(1.0)
                    } else {
                        Vec3A::ZERO
                    };
                    dv += v_normal;
                    let prev_v_normal = (prev_v - v2).dot(n);
                    if prev_v_normal < restitution_threshold {
                        dv += cs.restitution * prev_v_normal * n;
                    }
                    let p = dv / w1_plus_w2;
                    v.velocity -= p * vertex_inv_mass;
                    cs.linear_velocity += p * cs.inv_mass;
                    cs.angular_velocity += cs.inv_inertia * r2.cross(p);
                    cs.update_velocities = true;
                }
            } else if cs.soft_body_inv_mass_scale > 0.0 {
                // The body does not move (its velocity is ignored).
                let v_normal = n * n.dot(v.velocity);
                let v_tangential = v.velocity - v_normal;
                let v_tangential_length = v_tangential.length();
                if v_tangential_length > 0.0 {
                    v.velocity -= v_tangential
                        * (cs.friction * projected_distance / (v_tangential_length * dt)).min(1.0);
                }
                v.velocity -= v_normal;
                let prev_v_normal = prev_v.dot(n);
                if prev_v_normal < restitution_threshold {
                    v.velocity -= cs.restitution * prev_v_normal * n;
                }
            }
        }
        let two_div_dt = 2.0 / dt;
        for r in &mut self.rod_states {
            let q = r.rotation * r.previous_rotation.conjugate();
            r.angular_velocity = two_div_dt * Vec3A::new(q.x, q.y, q.z);
        }
    }

    /// Marks the vertices of `face` as touched by the swept body `body`, at `plane` (relative to
    /// the soft body), for the contact listener.
    pub(crate) fn mark_ccd_contact(&mut self, face: usize, body: BodyId, plane: Plane) {
        let k = match self.ccd_contacts.iter().position(|&b| b == body) {
            Some(k) => k,
            None => {
                self.ccd_contacts.push(body);
                self.ccd_contacts.len() - 1
            }
        };
        for i in self.settings.faces[face].vertex {
            let v = &mut self.vertices[i as usize];
            v.collision_plane = plane;
            v.colliding_shape_index = ccd_contact_index(k);
            v.has_contact = true;
        }
        self.need_contact_callback = true;
    }

    /// Clamps velocities, sets the body velocity to the vertex average, recenters the body on
    /// its vertices, updates the bounds and runs the sleep test.
    pub(crate) fn update_state(
        &mut self,
        mp: &mut MotionProperties,
        ctx: &UpdateContext,
        settings: &PhysicsSettings,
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
                .encapsulate(v.position + v.velocity * ctx.dt + ctx.displacement_due_to_gravity);
            v.reset_collision();
        }
        self.ccd_contacts.clear();
        let divider = self.vertices.len().max(1) as f32;
        mp.set_linear_velocity_clamped(ctx.rotation * (linear / divider));
        mp.set_angular_velocity(ctx.rotation * (angular / divider));

        let mut delta_position = Vec3A::ZERO;
        if self.update_position {
            let delta = self.local_bounds.center();
            delta_position = ctx.rotation * delta;
            for v in &mut self.vertices {
                v.position -= delta;
            }
            // The skin keeps up, since its position is the previous one of the next update.
            for s in &mut self.skin_state {
                s.position -= delta;
            }
            self.skin_state_transform.0 += to_rvec3(delta_position);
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
            mp.sleep_test_timer += ctx.dt;
            mp.sleep_test_timer >= settings.time_before_sleep
        };
        // Without another skinning before the next update the skin stands still.
        self.skin_state_previous_position_valid = false;
        mp.force = Vec3A::ZERO;
        SoftBodyStepResult {
            delta_position,
            can_sleep,
        }
    }
}

/// What the skinned constraints of an iteration need.
struct SkinPass<'a> {
    enabled: bool,
    factor: f32,
    max_distance_multiplier: f32,
    states: &'a [SkinState],
}

fn process_group(
    s: &SoftBodySharedSettings,
    group: usize,
    v: Particles,
    rods: Rods,
    skin: &SkinPass,
    dt: f32,
) {
    let start = if group > 0 {
        s.update_groups[group - 1]
    } else {
        UpdateGroup::default()
    };
    let end = s.update_groups[group];
    let inv_dt_sq = 1.0 / square(dt);
    let range = |a: u32, b: u32| a as usize..b as usize;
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
    if skin.enabled {
        apply_skin(
            &s.skinned_constraints[range(start.skinned_end, end.skinned_end)],
            v,
            skin,
        );
    }
    apply_edges(
        &s.edge_constraints[range(start.edge_end, end.edge_end)],
        v,
        inv_dt_sq,
    );
    apply_rod_stretch_shear(
        &s.rod_stretch_shear_constraints,
        start.rod_stretch_shear_end..end.rod_stretch_shear_end,
        rods,
        v,
        inv_dt_sq,
    );
    apply_rod_bend_twist(
        &s.rod_bend_twist_constraints[range(start.rod_bend_twist_end, end.rod_bend_twist_end)],
        &s.rod_stretch_shear_constraints,
        rods,
        inv_dt_sq,
    );
    apply_lra(&s.lra_constraints[range(start.lra_end, end.lra_end)], v);
}

fn apply_volume(constraints: &[Volume], v: Particles, inv_dt_sq: f32) {
    for c in constraints {
        let [i1, i2, i3, i4] = c.vertex;
        let (x1, x2, x3, x4) = (v.x(i1), v.x(i2), v.x(i3), v.x(i4));
        let (x1x2, x1x3, x1x4) = (x2 - x1, x3 - x1, x4 - x1);
        let constraint = x1x2.cross(x1x3).dot(x1x4).abs() - c.six_rest_volume;
        let d1c = (x4 - x2).cross(x3 - x2);
        let d2c = x1x3.cross(x1x4);
        let d3c = x1x4.cross(x1x2);
        let d4c = x1x2.cross(x1x3);
        let (w1, w2, w3, w4) = (v.w(i1), v.w(i2), v.w(i3), v.w(i4));
        let denom = w1 * d1c.length_squared()
            + w2 * d2c.length_squared()
            + w3 * d3c.length_squared()
            + w4 * d4c.length_squared()
            + c.compliance * inv_dt_sq;
        if denom < 1.0e-12 {
            continue;
        }
        let minus_lambda = constraint / denom;
        v.set_x(i1, x1 - minus_lambda * w1 * d1c);
        v.set_x(i2, x2 - minus_lambda * w2 * d2c);
        v.set_x(i3, x3 - minus_lambda * w3 * d3c);
        v.set_x(i4, x4 - minus_lambda * w4 * d4c);
    }
}

fn apply_dihedral_bend(constraints: &[DihedralBend], v: Particles, inv_dt_sq: f32) {
    for b in constraints {
        let [i0, i1, i2, i3] = b.vertex;
        let (x0, x1, x2, x3) = (v.x(i0), v.x(i1), v.x(i2), v.x(i3));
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
        let (w0, w1, w2, w3) = (v.w(i0), v.w(i1), v.w(i2), v.w(i3));
        let denom = w0 * d0c.length_squared()
            + w1 * d1c.length_squared()
            + w2 * d2c.length_squared()
            + w3 * d3c.length_squared()
            + b.compliance * inv_dt_sq;
        if denom < 1.0e-12 {
            continue;
        }
        let minus_lambda = c / denom;
        v.set_x(i0, x0 - minus_lambda * w0 * d0c);
        v.set_x(i1, x1 - minus_lambda * w1 * d1c);
        v.set_x(i2, x2 - minus_lambda * w2 * d2c);
        v.set_x(i3, x3 - minus_lambda * w3 * d3c);
    }
}

/// Keeps skinned vertices outside their back stop sphere and within their max distance of the
/// skinned position; a max distance of 0 puts the vertex on it.
fn apply_skin(constraints: &[Skinned], v: Particles, skin: &SkinPass) {
    let prev_factor = 1.0 - skin.factor;
    for c in constraints {
        let state = &skin.states[c.vertex as usize];
        let max_distance = c.max_distance * skin.max_distance_multiplier;
        let skin_position = prev_factor * state.previous_position + skin.factor * state.position;
        if max_distance <= 0.0 {
            v.set_x(c.vertex, skin_position);
            continue;
        }
        if c.back_stop_distance < max_distance {
            // A sphere behind the skinned surface that the vertex may not enter.
            let center = skin_position - state.normal * (c.back_stop_distance + c.back_stop_radius);
            let delta = v.x(c.vertex) - center;
            let delta_len_sq = delta.length_squared();
            if delta_len_sq < square(c.back_stop_radius) {
                let delta_len = delta_len_sq.sqrt();
                let p = if delta_len > 0.0 {
                    center + delta * (c.back_stop_radius / delta_len)
                } else {
                    center + state.normal * c.back_stop_radius
                };
                v.set_x(c.vertex, p);
            }
        }
        if max_distance < f32::MAX {
            let delta = v.x(c.vertex) - skin_position;
            let delta_len_sq = delta.length_squared();
            let max_distance_sq = square(max_distance);
            if delta_len_sq > max_distance_sq {
                v.set_x(
                    c.vertex,
                    skin_position + delta * (max_distance_sq / delta_len_sq).sqrt(),
                );
            }
        }
    }
}

fn apply_edges(constraints: &[Edge], v: Particles, inv_dt_sq: f32) {
    for e in constraints {
        let [i0, i1] = e.vertex;
        let (x0, x1) = (v.x(i0), v.x(i1));
        let (w0, w1) = (v.w(i0), v.w(i1));
        let delta = x1 - x0;
        let length = delta.length();
        let denom = length * (w0 + w1 + e.compliance * inv_dt_sq);
        if denom < 1.0e-12 {
            continue;
        }
        let correction = delta * (length - e.rest_length) / denom;
        v.set_x(i0, x0 + w0 * correction);
        v.set_x(i1, x1 - w1 * correction);
    }
}

fn apply_rod_stretch_shear(
    all_rods: &[RodStretchShear],
    range: std::ops::Range<u32>,
    states: Rods,
    v: Particles,
    inv_dt_sq: f32,
) {
    for index in range {
        let r = &all_rods[index as usize];
        let [i0, i1] = r.vertex;
        let (w0, w1) = (v.w(i0), v.w(i1));
        let denom = w0 + w1 + 4.0 * r.inv_mass * square(r.length) + r.compliance * inv_dt_sq;
        if denom < 1.0e-12 {
            continue;
        }
        let (x0, x1) = (v.x(i0), v.x(i1));
        let rotation = states.rotation(index);
        let d3 = rotation * Vec3A::Z;
        let delta = (x1 - x0 - d3 * r.length) / denom;
        v.set_x(i0, x0 + w0 * delta);
        v.set_x(i1, x1 - w1 * delta);
        // q * (0, 0, -1, 0)
        let q_e3_bar = Quat::from_xyzw(-rotation.y, rotation.x, -rotation.w, rotation.z);
        let rotation =
            rotation + multiply_imaginary(delta, q_e3_bar) * (2.0 * r.inv_mass * r.length);
        states.set_rotation(index, rotation.normalize());
    }
}

fn apply_rod_bend_twist(
    constraints: &[RodBendTwist],
    rods: &[RodStretchShear],
    states: Rods,
    inv_dt_sq: f32,
) {
    for c in constraints {
        let [r1, r2] = c.rod;
        let (rod1, rod2) = (&rods[r1 as usize], &rods[r2 as usize]);
        let denom = rod1.inv_mass + rod2.inv_mass + c.compliance * inv_dt_sq;
        if denom < 1.0e-12 {
            continue;
        }
        let (rotation1, rotation2) = (states.rotation(r1), states.rotation(r2));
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
        states.set_rotation(
            r1,
            (rotation1 + (rotation2 * delta) * rod1.inv_mass).normalize(),
        );
        states.set_rotation(r2, (rotation2 - delta_rod2).normalize());
    }
}

fn apply_lra(constraints: &[Lra], v: Particles) {
    for l in constraints {
        let [i0, i1] = l.vertex;
        let x0 = v.x(i0);
        let delta = v.x(i1) - x0;
        let delta_len_sq = delta.length_squared();
        if delta_len_sq > square(l.max_distance) {
            v.set_x(i1, x0 + delta * (l.max_distance / delta_len_sq.sqrt()));
        }
    }
}
