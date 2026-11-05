//! World-level dynamics: gravity, listeners, contact settings and the velocity, force and
//! impulse setters that wake bodies when needed.

use std::sync::Arc;

use super::PhysicsWorld;
use crate::body::{Activation, Body, BodyActivationListener, BodyId, MotionQuality};
use crate::contact::{CombineFunction, ContactListener};
use crate::debug::with_query_draw;
use crate::math::{Quat, RVec3, Vec3A, is_near_zero};
use crate::step::{PhysicsStepListener, SimCollideBodyVsBody, SimShapeFilter};

/// Velocities this small count as "not moving" for waking decisions.
const NEAR_ZERO_SQ: f32 = 1.0e-12;

impl PhysicsWorld {
    pub fn gravity(&self) -> Vec3A {
        self.gravity
    }

    pub fn set_gravity(&mut self, gravity: Vec3A) {
        self.gravity = gravity;
    }

    pub fn set_contact_listener(&mut self, listener: Option<Arc<dyn ContactListener>>) {
        self.contacts.listener = listener;
    }

    pub fn contact_listener(&self) -> Option<&Arc<dyn ContactListener>> {
        self.contacts.listener.as_ref()
    }

    /// Replaces how two bodies' frictions combine (default: geometric mean).
    pub fn set_combine_friction(&mut self, f: CombineFunction) {
        self.contacts.combine_friction = f;
    }

    /// Replaces how two bodies' restitutions combine (default: the larger one).
    pub fn set_combine_restitution(&mut self, f: CombineFunction) {
        self.contacts.combine_restitution = f;
    }

    /// Told whenever a body wakes up or falls asleep.
    pub fn set_body_activation_listener(
        &mut self,
        listener: Option<Arc<dyn BodyActivationListener>>,
    ) {
        self.bodies.activation_listener = listener;
    }

    pub fn body_activation_listener(&self) -> Option<&Arc<dyn BodyActivationListener>> {
        self.bodies.activation_listener.as_ref()
    }

    pub fn add_step_listener(&mut self, listener: Arc<dyn PhysicsStepListener>) {
        self.step_listeners.push(listener);
    }

    /// Removes a listener added before (compared by identity).
    pub fn remove_step_listener(&mut self, listener: &Arc<dyn PhysicsStepListener>) {
        self.step_listeners.retain(|l| !Arc::ptr_eq(l, listener));
    }

    /// Replaces the shape vs shape collision used for simulated body pairs.
    pub fn set_sim_collide_body_vs_body(&mut self, f: SimCollideBodyVsBody) {
        self.sim_collide = f;
    }

    pub fn set_sim_shape_filter(&mut self, filter: Option<Arc<dyn SimShapeFilter>>) {
        self.sim_shape_filter = filter;
    }

    /// Capacity of the contact cache (body pairs) and of the contact constraints per step.
    /// Exceeding them drops contacts and is reported by `update`.
    pub fn set_contact_limits(&mut self, max_body_pairs: u32, max_contact_constraints: u32) {
        self.contacts.max_body_pairs = max_body_pairs;
        self.contacts.max_contact_constraints = max_contact_constraints;
    }

    /// True when the last step found contact between the two bodies.
    pub fn were_bodies_in_contact(&self, a: BodyId, b: BodyId) -> bool {
        self.contacts.were_bodies_in_contact(a, b)
    }

    /// Applies `f` to a movable body and wakes it when `wake` says so afterwards.
    fn with_movable(&mut self, id: BodyId, f: impl FnOnce(&mut Body) -> bool) {
        let Some(body) = self.bodies.get_mut(id) else {
            return;
        };
        if body.is_static() {
            return;
        }
        if f(body) && !body.is_active() && body.is_in_broad_phase() {
            self.bodies.activate_bodies(&[id]);
        }
    }

    /// Sets the linear velocity (clamped); a sleeping body wakes unless `v` is zero.
    pub fn set_linear_velocity(&mut self, id: BodyId, v: Vec3A) {
        self.with_movable(id, |b| {
            b.set_linear_velocity_clamped(v);
            !is_near_zero(v, NEAR_ZERO_SQ)
        });
    }

    /// Sets the angular velocity (clamped); a sleeping body wakes unless `w` is zero.
    pub fn set_angular_velocity(&mut self, id: BodyId, w: Vec3A) {
        self.with_movable(id, |b| {
            b.set_angular_velocity_clamped(w);
            !is_near_zero(w, NEAR_ZERO_SQ)
        });
    }

    pub fn set_linear_and_angular_velocity(&mut self, id: BodyId, v: Vec3A, w: Vec3A) {
        self.with_movable(id, |b| {
            b.set_linear_velocity_clamped(v);
            b.set_angular_velocity_clamped(w);
            !is_near_zero(v, NEAR_ZERO_SQ) || !is_near_zero(w, NEAR_ZERO_SQ)
        });
    }

    /// Adds to the linear velocity (clamped); wakes the body if it ends up moving.
    pub fn add_linear_velocity(&mut self, id: BodyId, v: Vec3A) {
        self.with_movable(id, |b| {
            b.set_linear_velocity_clamped(b.linear_velocity() + v);
            !is_near_zero(b.linear_velocity(), NEAR_ZERO_SQ)
        });
    }

    /// Linear velocity of the center of mass (zero for static or unknown bodies).
    pub fn linear_velocity(&self, id: BodyId) -> Vec3A {
        self.bodies
            .get(id)
            .map_or(Vec3A::ZERO, |b| b.linear_velocity())
    }

    pub fn angular_velocity(&self, id: BodyId) -> Vec3A {
        self.bodies
            .get(id)
            .map_or(Vec3A::ZERO, |b| b.angular_velocity())
    }

    /// Velocity of a world space point on the body.
    pub fn point_velocity(&self, id: BodyId, point: RVec3) -> Vec3A {
        self.bodies
            .get(id)
            .map_or(Vec3A::ZERO, |b| b.point_velocity(point))
    }

    /// Moves the body and sets its velocities in one go (broadphase updated, wakes if moving).
    pub fn set_position_rotation_and_velocity(
        &mut self,
        id: BodyId,
        position: RVec3,
        rotation: Quat,
        v: Vec3A,
        w: Vec3A,
    ) {
        self.set_position_and_rotation(id, position, rotation, Activation::DontActivate);
        self.set_linear_and_angular_velocity(id, v, w);
    }

    /// Sets the velocities so a kinematic (or dynamic) body reaches the target pose in `dt`;
    /// wakes it if it has to move.
    pub fn move_kinematic(&mut self, id: BodyId, position: RVec3, rotation: Quat, dt: f32) {
        self.with_movable(id, |b| {
            b.move_kinematic(position, rotation, dt);
            !is_near_zero(b.linear_velocity(), NEAR_ZERO_SQ)
                || !is_near_zero(b.angular_velocity(), NEAR_ZERO_SQ)
        });
    }

    /// Runs `f` on a dynamic body that is awake or that `activation` allows to wake.
    fn with_dynamic(&mut self, id: BodyId, activation: Activation, f: impl FnOnce(&mut Body)) {
        let Some(body) = self.bodies.get_mut(id) else {
            return;
        };
        if body.is_dynamic() && (activation == Activation::Activate || body.is_active()) {
            f(body);
            if activation == Activation::Activate && body.is_in_broad_phase() {
                self.bodies.activate_bodies(&[id]);
            }
        }
    }

    /// Adds a force at the center of mass for the next update (a sleeping body only takes it
    /// when `activation` wakes it).
    pub fn add_force(&mut self, id: BodyId, force: Vec3A, activation: Activation) {
        self.with_dynamic(id, activation, |b| b.add_force(force));
    }

    /// Adds a force at a world space point for the next update.
    pub fn add_force_at(&mut self, id: BodyId, force: Vec3A, point: RVec3, activation: Activation) {
        self.with_dynamic(id, activation, |b| b.add_force_at(force, point));
    }

    pub fn add_torque(&mut self, id: BodyId, torque: Vec3A, activation: Activation) {
        self.with_dynamic(id, activation, |b| b.add_torque(torque));
    }

    pub fn add_force_and_torque(
        &mut self,
        id: BodyId,
        force: Vec3A,
        torque: Vec3A,
        activation: Activation,
    ) {
        self.with_dynamic(id, activation, |b| {
            b.add_force(force);
            b.add_torque(torque);
        });
    }

    /// Changes a dynamic body's velocity right away and wakes it.
    pub fn add_impulse(&mut self, id: BodyId, impulse: Vec3A) {
        self.with_dynamic(id, Activation::Activate, |b| b.add_impulse(impulse));
    }

    /// An impulse at a world space point (changes linear and angular velocity) and wakes the body.
    pub fn add_impulse_at(&mut self, id: BodyId, impulse: Vec3A, point: RVec3) {
        self.with_dynamic(id, Activation::Activate, |b| {
            b.add_impulse_at(impulse, point)
        });
    }

    pub fn add_angular_impulse(&mut self, id: BodyId, angular_impulse: Vec3A) {
        self.with_dynamic(id, Activation::Activate, |b| {
            b.add_angular_impulse(angular_impulse)
        });
    }

    /// Applies buoyancy and fluid drag to a dynamic body (see [`Body::apply_buoyancy_impulse`])
    /// and wakes it, or keeps it awake, when it is in the fluid. Returns whether it was.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_buoyancy_impulse(
        &mut self,
        id: BodyId,
        surface_position: RVec3,
        surface_normal: Vec3A,
        buoyancy: f32,
        linear_drag: f32,
        angular_drag: f32,
        fluid_velocity: Vec3A,
        gravity: Vec3A,
        dt: f32,
    ) -> bool {
        let Some(body) = self.bodies.get_mut(id) else {
            return false;
        };
        if !body.is_dynamic() {
            return false;
        }
        let draw = self.contacts.step_draw;
        let base_offset = body.center_of_mass_position();
        let (applied, mut drawn) =
            with_query_draw(draw.submerged_volumes, draw, base_offset, || {
                body.apply_buoyancy_impulse(
                    surface_position,
                    surface_normal,
                    buoyancy,
                    linear_drag,
                    angular_drag,
                    fluid_velocity,
                    gravity,
                    dt,
                )
            });
        self.buffers.drawn.backend.append(&mut drawn);
        if !applied {
            return false;
        }
        self.bodies.activate_bodies(&[id]);
        true
    }

    pub fn set_gravity_factor(&mut self, id: BodyId, factor: f32) {
        if let Some(mp) = self
            .bodies
            .get_mut(id)
            .and_then(|b| b.motion_properties_mut())
        {
            mp.set_gravity_factor(factor);
        }
    }

    pub fn gravity_factor(&self, id: BodyId) -> f32 {
        self.bodies
            .get(id)
            .and_then(|b| b.motion_properties())
            .map_or(1.0, |mp| mp.gravity_factor())
    }

    pub fn set_motion_quality(&mut self, id: BodyId, quality: MotionQuality) {
        if let Some(mp) = self
            .bodies
            .get_mut(id)
            .and_then(|b| b.motion_properties_mut())
        {
            mp.motion_quality = quality;
        }
    }

    /// Turns contact manifold merging on or off for a body; its cached contacts are rebuilt.
    pub fn set_use_manifold_reduction(&mut self, id: BodyId, on: bool) {
        let Some(body) = self.bodies.get_mut(id) else {
            return;
        };
        if body.use_manifold_reduction() != on {
            body.set_use_manifold_reduction(on);
            self.invalidate_contact_cache(id);
        }
    }

    /// Collides the body's pairs from scratch next step (e.g. after its shape changed).
    pub fn invalidate_contact_cache(&mut self, id: BodyId) {
        if let Some(body) = self.bodies.get_mut(id)
            && body.invalidate_contact_cache()
        {
            self.bodies_cache_invalid.push(id);
        }
    }
}
