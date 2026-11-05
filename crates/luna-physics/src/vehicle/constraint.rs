//! The vehicle constraint: wheels with suspension and tires on one body, plus the step listener
//! that finds the ground under the wheels.

use std::fmt;
use std::sync::Arc;

use crate::body::{Body, BodyId, BodyManager};
use crate::constraints::parts::AngleConstraintPart;
use crate::constraints::world::body_or_world;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintBody, ConstraintId, ConstraintSettings, OtherBodies,
    SpringMode, constraint_base,
};
use crate::math::{Affine3A, Mat3A, PI, Quat, Vec3A, acos, cos, normalized_perpendicular};
use crate::math::{to_rvec3, to_vec3a};
use crate::shape::SubShapeId;
use crate::step::{PhysicsStepListener, StepListenerContext};
use crate::stream::{StreamIn, StreamOut};
use crate::vehicle::{
    VehicleCollisionTester, VehicleController, VehicleControllerSettings, Wheel, WheelContact,
    WheelSettingsKind, WheeledVehicleControllerSettings,
};
use crate::world::PhysicsWorld;

/// A stiff spring between a left and a right wheel that reduces roll in sharp corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleAntiRollBar {
    pub left_wheel: usize,
    pub right_wheel: usize,
    /// Spring constant (N/m); 0 disables the bar.
    pub stiffness: f32,
}

impl Default for VehicleAntiRollBar {
    fn default() -> Self {
        Self {
            left_wheel: 0,
            right_wheel: 1,
            stiffness: 1000.0,
        }
    }
}

/// Creates a [`VehicleConstraint`].
#[derive(Clone, Debug)]
pub struct VehicleConstraintSettings {
    pub common: ConstraintSettings,
    /// Up of the vehicle in body space.
    pub up: Vec3A,
    /// Forward of the vehicle in body space.
    pub forward: Vec3A,
    /// The vehicle's up stays within this angle (rad) of the world up, so it cannot roll over;
    /// π turns the limit off.
    pub max_pitch_roll_angle: f32,
    pub wheels: Vec<WheelSettingsKind>,
    pub anti_roll_bars: Vec<VehicleAntiRollBar>,
    pub controller: Arc<dyn VehicleControllerSettings>,
}

impl Default for VehicleConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            up: Vec3A::Y,
            forward: Vec3A::Z,
            max_pitch_roll_angle: PI,
            wheels: Vec::new(),
            anti_roll_bars: Vec::new(),
            controller: Arc::new(WheeledVehicleControllerSettings::default()),
        }
    }
}

/// Called during the vehicle's step with the vehicle and the world.
pub type VehicleStepCallback =
    Box<dyn FnMut(&mut VehicleConstraint, &mut PhysicsWorld, &StepListenerContext) + Send + Sync>;

/// Combines the friction of a tire (`longitudinal`, `lateral` on input) with that of the ground
/// body (on output); gets the wheel index, the ground and its sub shape.
pub type CombineFriction = Arc<dyn Fn(usize, &mut f32, &mut f32, &Body, SubShapeId) + Send + Sync>;

/// The geometric mean of the tire and the ground friction.
pub fn default_combine_friction() -> CombineFriction {
    Arc::new(|_, longitudinal, lateral, body, _| {
        let friction = body.friction();
        *longitudinal = (*longitudinal * friction).sqrt();
        *lateral = (*lateral * friction).sqrt();
    })
}

/// `v` normalized, or `zero` when `v` is (nearly) zero.
pub(crate) fn normalized_or(v: Vec3A, zero: Vec3A) -> Vec3A {
    let len_sq = v.length_squared();
    if len_sq <= f32::MIN_POSITIVE {
        zero
    } else {
        v / len_sq.sqrt()
    }
}

/// `v / |v|`.
pub(crate) fn normalized(v: Vec3A) -> Vec3A {
    v / v.length()
}

/// Thomas Wang's 64 bit integer hash; spreads the collision tests of vehicles over the steps.
fn hash64(value: u64) -> u64 {
    let mut hash = value;
    hash = (!hash).wrapping_add(hash << 21);
    hash ^= hash >> 24;
    hash = hash.wrapping_add(hash << 3).wrapping_add(hash << 8);
    hash ^= hash >> 14;
    hash = hash.wrapping_add(hash << 2).wrapping_add(hash << 4);
    hash ^= hash >> 28;
    hash.wrapping_add(hash << 31)
}

/// A vehicle: a dynamic body with wheels. Each wheel has a suspension spring along its
/// suspension direction and tire friction along and across the ground, driven by a
/// [`VehicleController`]. An angular limit keeps the vehicle from rolling over.
///
/// Add it with [`PhysicsWorld::add_vehicle_constraint`], which also registers the step listener
/// that finds the ground under the wheels every step (before the constraints are set up). The
/// vehicle joins the island of the bodies under its wheels and is solved like other constraints.
pub struct VehicleConstraint {
    base: ConstraintBase,
    is_gravity_overridden: bool,
    gravity_override: Vec3A,
    /// The gravity factor of the body goes back to 1 at the next step.
    reset_gravity_factor: bool,
    forward: Vec3A,
    up: Vec3A,
    world_up: Vec3A,
    wheels: Vec<Wheel>,
    anti_roll_bars: Vec<VehicleAntiRollBar>,
    /// Out while it is being called.
    controller: Option<Box<dyn VehicleController>>,
    is_active: bool,
    num_steps_between_collision_test_active: u32,
    num_steps_between_collision_test_inactive: u32,
    current_step: u32,
    cos_max_pitch_roll_angle: f32,
    cos_pitch_roll_angle: f32,
    pitch_roll_rotation_axis: Vec3A,
    pitch_roll_part: AngleConstraintPart,
    tester: Option<Arc<dyn VehicleCollisionTester>>,
    combine_friction: CombineFriction,
    pre_step_callback: Option<VehicleStepCallback>,
    post_collide_callback: Option<VehicleStepCallback>,
    post_step_callback: Option<VehicleStepCallback>,
    /// The distinct bodies under the wheels.
    other_bodies: Vec<BodyId>,
}

impl fmt::Debug for VehicleConstraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VehicleConstraint")
            .field("body", &Constraint::body1(self))
            .field("wheels", &self.wheels)
            .field("controller", &self.controller)
            .field("is_active", &self.is_active)
            .finish_non_exhaustive()
    }
}

impl VehicleConstraint {
    /// A vehicle on the dynamic body `body`.
    pub fn new(body: &Body, settings: &VehicleConstraintSettings) -> Self {
        debug_assert!(settings.up.is_normalized());
        debug_assert!(settings.forward.is_normalized());
        debug_assert!(!settings.wheels.is_empty());
        assert!(body.is_dynamic(), "a vehicle body is dynamic");
        let mut v = Self {
            base: ConstraintBase::new(&settings.common, body, Body::fixed_to_world()),
            is_gravity_overridden: false,
            gravity_override: Vec3A::ZERO,
            reset_gravity_factor: false,
            forward: settings.forward,
            up: settings.up,
            world_up: settings.up,
            wheels: settings.wheels.iter().cloned().map(Wheel::new).collect(),
            anti_roll_bars: settings.anti_roll_bars.clone(),
            controller: Some(settings.controller.construct_controller(&settings.wheels)),
            is_active: false,
            num_steps_between_collision_test_active: 1,
            num_steps_between_collision_test_inactive: 1,
            current_step: hash64(body.id().index() as u64) as u32,
            cos_max_pitch_roll_angle: 0.0,
            cos_pitch_roll_angle: 0.0,
            pitch_roll_rotation_axis: Vec3A::Y,
            pitch_roll_part: AngleConstraintPart::default(),
            tester: None,
            combine_friction: default_combine_friction(),
            pre_step_callback: None,
            post_collide_callback: None,
            post_step_callback: None,
            other_bodies: Vec::new(),
        };
        v.set_max_pitch_roll_angle(settings.max_pitch_roll_angle);
        v
    }

    /// The settings this vehicle was made from, with its current values.
    pub fn settings(&self) -> VehicleConstraintSettings {
        VehicleConstraintSettings {
            common: self.constraint_settings(),
            up: self.up,
            forward: self.forward,
            max_pitch_roll_angle: self.max_pitch_roll_angle(),
            wheels: self
                .wheels
                .iter()
                .map(|w| w.settings_kind().clone())
                .collect(),
            anti_roll_bars: self.anti_roll_bars.clone(),
            controller: self.controller().settings(),
        }
    }

    pub fn vehicle_body(&self) -> BodyId {
        Constraint::body1(self)
    }

    pub fn set_max_pitch_roll_angle(&mut self, angle: f32) {
        self.cos_max_pitch_roll_angle = cos(angle);
    }

    pub fn max_pitch_roll_angle(&self) -> f32 {
        acos(self.cos_max_pitch_roll_angle)
    }

    /// How the wheels find the ground; without one the wheels never touch anything.
    pub fn set_vehicle_collision_tester(&mut self, tester: Arc<dyn VehicleCollisionTester>) {
        self.tester = Some(tester);
    }

    pub fn vehicle_collision_tester(&self) -> Option<&Arc<dyn VehicleCollisionTester>> {
        self.tester.as_ref()
    }

    pub fn set_combine_friction(&mut self, combine: CombineFriction) {
        self.combine_friction = combine;
    }

    pub fn combine_friction(&self) -> &CombineFriction {
        &self.combine_friction
    }

    /// Called at the start of the vehicle's step, before the wheels test for the ground: the
    /// last moment to steer or move the vehicle.
    pub fn set_pre_step_callback(&mut self, callback: Option<VehicleStepCallback>) {
        self.pre_step_callback = callback;
    }

    /// Called right after the wheels found the ground (do not move the vehicle here).
    pub fn set_post_collide_callback(&mut self, callback: Option<VehicleStepCallback>) {
        self.post_collide_callback = callback;
    }

    /// Called at the end of the vehicle's step, before the sleep check (do not move the vehicle
    /// here).
    pub fn set_post_step_callback(&mut self, callback: Option<VehicleStepCallback>) {
        self.post_step_callback = callback;
    }

    /// Replaces the world gravity for this vehicle: the body's gravity factor becomes 0 and the
    /// vehicle applies `gravity` itself.
    pub fn override_gravity(&mut self, gravity: Vec3A) {
        self.gravity_override = gravity;
        self.is_gravity_overridden = true;
        self.reset_gravity_factor = false;
    }

    pub fn is_gravity_overridden(&self) -> bool {
        self.is_gravity_overridden
    }

    pub fn gravity_override(&self) -> Vec3A {
        self.gravity_override
    }

    /// Back to world gravity; the body's gravity factor becomes 1 at the next step.
    pub fn reset_gravity_override(&mut self) {
        self.is_gravity_overridden = false;
        self.reset_gravity_factor = true;
    }

    pub fn local_forward(&self) -> Vec3A {
        self.forward
    }

    pub fn local_up(&self) -> Vec3A {
        self.up
    }

    /// World up (against gravity), updated every step; the pitch and roll limit is around it.
    pub fn world_up(&self) -> Vec3A {
        self.world_up
    }

    pub fn controller(&self) -> &dyn VehicleController {
        self.controller.as_deref().expect("controller in place")
    }

    pub fn controller_mut(&mut self) -> &mut dyn VehicleController {
        self.controller.as_deref_mut().expect("controller in place")
    }

    /// The controller as its concrete type.
    pub fn controller_as<T: VehicleController>(&self) -> Option<&T> {
        self.controller().downcast_ref()
    }

    pub fn controller_as_mut<T: VehicleController>(&mut self) -> Option<&mut T> {
        self.controller_mut().downcast_mut()
    }

    pub fn wheels(&self) -> &[Wheel] {
        &self.wheels
    }

    /// Changes take effect in the next step.
    pub fn wheels_mut(&mut self) -> &mut [Wheel] {
        &mut self.wheels
    }

    pub fn wheel(&self, index: usize) -> &Wheel {
        &self.wheels[index]
    }

    pub fn wheel_mut(&mut self, index: usize) -> &mut Wheel {
        &mut self.wheels[index]
    }

    pub fn anti_roll_bars(&self) -> &[VehicleAntiRollBar] {
        &self.anti_roll_bars
    }

    pub fn anti_roll_bars_mut(&mut self) -> &mut Vec<VehicleAntiRollBar> {
        &mut self.anti_roll_bars
    }

    /// Steps between wheel collision tests while the vehicle is awake (0 = never, 1 = every
    /// step, 2 = every other step, ...). Wheels take turns, and vehicles are spread over the
    /// steps by body id; in between, contacts are extrapolated on the last contact plane.
    pub fn set_num_steps_between_collision_test_active(&mut self, steps: u32) {
        self.num_steps_between_collision_test_active = steps;
    }

    pub fn num_steps_between_collision_test_active(&self) -> u32 {
        self.num_steps_between_collision_test_active
    }

    /// As [`Self::set_num_steps_between_collision_test_active`] while the vehicle sleeps; these
    /// tests only wake the vehicle when something moves under its wheels.
    pub fn set_num_steps_between_collision_test_inactive(&mut self, steps: u32) {
        self.num_steps_between_collision_test_inactive = steps;
    }

    pub fn num_steps_between_collision_test_inactive(&self) -> u32 {
        self.num_steps_between_collision_test_inactive
    }

    /// (forward, up, right) of a wheel in body space, steering included, not its rotation.
    pub fn wheel_local_basis(&self, wheel: &Wheel) -> (Vec3A, Vec3A, Vec3A) {
        let s = wheel.settings();
        let steer = Quat::from_axis_angle(s.steering_axis.into(), wheel.steer_angle());
        let up = steer * s.wheel_up;
        let forward = steer * s.wheel_forward;
        let right = normalized(forward.cross(up));
        let forward = normalized(up.cross(right));
        (forward, up, right)
    }

    /// Transform from the wheel's model space to body space (body origin, not center of mass).
    /// `wheel_right` and `wheel_up` are the right and up of the wheel model (the axle is right).
    pub fn wheel_local_transform(
        &self,
        index: usize,
        wheel_right: Vec3A,
        wheel_up: Vec3A,
    ) -> Affine3A {
        let wheel = &self.wheels[index];
        let s = wheel.settings();
        let wheel_to_rotational =
            Mat3A::from_cols(wheel_right, wheel_up, wheel_up.cross(wheel_right)).transpose();
        let (forward, up, right) = self.wheel_local_basis(wheel);
        let position = s.position + s.suspension_direction * wheel.suspension_length();
        let rotational_to_local = Mat3A::from_cols(right, up, forward);
        Affine3A {
            matrix3: rotational_to_local
                * Mat3A::from_rotation_x(wheel.rotation_angle())
                * wheel_to_rotational,
            translation: position,
        }
    }

    /// [`Self::wheel_local_transform`] in world space (translation in single precision).
    pub fn wheel_world_transform(
        &self,
        body: &Body,
        index: usize,
        wheel_right: Vec3A,
        wheel_up: Vec3A,
    ) -> Affine3A {
        body.world_transform() * self.wheel_local_transform(index, wheel_right, wheel_up)
    }

    /// Takes the controller out for a call that gets the whole vehicle.
    fn with_controller<R>(
        &mut self,
        f: impl FnOnce(&mut dyn VehicleController, &mut Self) -> R,
    ) -> R {
        let mut controller = self.controller.take().expect("controller in place");
        let r = f(&mut *controller, self);
        self.controller = Some(controller);
        r
    }

    fn call(
        slot: fn(&mut Self) -> &mut Option<VehicleStepCallback>,
        vehicle: &mut Self,
        world: &mut PhysicsWorld,
        context: &StepListenerContext,
    ) {
        if let Some(mut callback) = slot(vehicle).take() {
            callback(vehicle, world, context);
            slot(vehicle).get_or_insert(callback);
        }
    }

    /// The vehicle's step: finds the ground under every wheel, then runs the controller.
    pub(crate) fn on_step(&mut self, context: &StepListenerContext, world: &mut PhysicsWorld) {
        let id = self.vehicle_body();
        if !world.body(id).is_some_and(Body::is_in_broad_phase) {
            self.is_active = false;
            return;
        }
        Self::call(|v| &mut v.pre_step_callback, self, world, context);
        let dt = context.delta_time;

        let body = world.body_mut(id).expect("vehicle body exists");
        if self.is_gravity_overridden {
            if body.is_active() {
                let mp = body.motion_properties_mut().unwrap();
                mp.set_gravity_factor(0.0);
                let inv_mass = mp.inverse_mass();
                body.add_force(self.gravity_override / inv_mass);
            }
            self.world_up = normalized_or(-self.gravity_override, self.world_up);
        } else {
            if std::mem::take(&mut self.reset_gravity_factor) {
                body.motion_properties_mut()
                    .unwrap()
                    .set_gravity_factor(1.0);
            }
            self.world_up = normalized_or(-world.gravity(), self.world_up);
        }

        self.with_controller(|c, v| c.pre_collide(v, world, dt));

        // Awake when the body or anything under the wheels is.
        let body = world.body(id).expect("vehicle body exists");
        self.is_active = body.is_active();
        let num_steps = if self.is_active {
            self.num_steps_between_collision_test_active
        } else {
            self.num_steps_between_collision_test_inactive
        };
        let (position, rotation) = (body.position(), body.rotation());
        for index in 0..self.wheels.len() {
            let s = self.wheels[index].settings();
            let origin = position + to_rvec3(rotation * s.position);
            let direction = rotation * s.suspension_direction;
            let max_length = s.suspension_max_length;
            let tester = self.tester.clone();
            if num_steps == 0
                || !self
                    .current_step
                    .wrapping_add(index as u32)
                    .is_multiple_of(num_steps)
            {
                // Between full tests: extrapolate the last contact on its plane.
                let w = &self.wheels[index];
                if w.has_contact() {
                    if world.body(w.contact_body_id).is_none() {
                        let w = &mut self.wheels[index];
                        w.contact_body_id = BodyId::INVALID;
                        w.contact_sub_shape_id = SubShapeId::EMPTY;
                        w.suspension_length = max_length;
                    } else if let Some(tester) = tester {
                        let mut contact = WheelContact {
                            body: w.contact_body_id,
                            sub_shape_id: w.contact_sub_shape_id,
                            position: w.contact_position,
                            normal: w.contact_normal,
                            suspension_length: w.suspension_length,
                        };
                        tester.predict_contact_properties(
                            world,
                            self,
                            index,
                            origin,
                            direction,
                            id,
                            &mut contact,
                        );
                        let w = &mut self.wheels[index];
                        w.contact_position = contact.position;
                        w.contact_normal = contact.normal;
                        w.suspension_length = contact.suspension_length;
                    }
                }
            } else {
                let w = &mut self.wheels[index];
                w.contact_body_id = BodyId::INVALID;
                w.contact_sub_shape_id = SubShapeId::EMPTY;
                w.suspension_length = max_length;
                let contact =
                    tester.and_then(|t| t.collide(world, self, index, origin, direction, id));
                if let Some(c) = contact {
                    let w = &mut self.wheels[index];
                    w.contact_body_id = c.body;
                    w.contact_sub_shape_id = c.sub_shape_id;
                    w.contact_position = c.position;
                    w.contact_normal = c.normal;
                    w.suspension_length = c.suspension_length;
                }
            }

            if !self.wheels[index].has_contact() {
                continue;
            }
            let (forward, _, right) = self.wheel_local_basis(&self.wheels[index]);
            let (forward, right) = (rotation * forward, rotation * right);
            let w = &mut self.wheels[index];
            let ground = world.body(w.contact_body_id).expect("contact body exists");
            // Cached: the ground may be gone by the time the velocity is needed.
            w.contact_point_velocity = ground.point_velocity(w.contact_position);
            w.axle_plane_constant =
                to_rvec3(w.contact_normal).dot(origin + to_rvec3(w.suspension_length * direction));
            self.is_active |= ground.is_active();
            // Longitudinal: in the up / forward plane, pointing forward.
            let mut longitudinal = w.contact_normal.cross(right);
            if longitudinal.dot(forward) < 0.0 {
                longitudinal = -longitudinal;
            }
            w.contact_longitudinal =
                normalized_or(longitudinal, normalized_perpendicular(w.contact_normal));
            w.contact_lateral = normalized(w.contact_longitudinal.cross(w.contact_normal));
        }

        Self::call(|v| &mut v.post_collide_callback, self, world, context);

        for bar in &self.anti_roll_bars {
            debug_assert!(bar.stiffness >= 0.0);
            let (l, r) = (&self.wheels[bar.left_wheel], &self.wheels[bar.right_wheel]);
            let impulse = if l.has_contact() && r.has_contact() {
                (r.suspension_length - l.suspension_length) * bar.stiffness * dt
            } else {
                0.0
            };
            self.wheels[bar.left_wheel].anti_roll_bar_impulse = -impulse;
            self.wheels[bar.right_wheel].anti_roll_bar_impulse = impulse;
        }

        self.with_controller(|c, v| c.post_collide(v, world, dt));

        Self::call(|v| &mut v.post_step_callback, self, world, context);

        // Turning wheels keep the vehicle awake.
        let allow_sleep = self.controller().allow_sleep()
            && self
                .wheels
                .iter()
                .all(|w| w.angular_velocity().abs() <= 10.0f32.to_radians());
        if let Some(body) = world.body_mut(id)
            && body.allow_sleeping()
            && !allow_sleep
        {
            body.reset_sleep_timer();
        }

        self.current_step = self.current_step.wrapping_add(1);
        self.update_other_bodies();
    }

    fn update_other_bodies(&mut self) {
        self.other_bodies.clear();
        for w in &self.wheels {
            if w.has_contact() && !self.other_bodies.contains(&w.contact_body_id) {
                self.other_bodies.push(w.contact_body_id);
            }
        }
    }

    /// Where the suspension and tire forces act, relative to the centers of mass of the vehicle
    /// and the ground: (r1 + u, r2).
    fn suspension_force_point(&self, wheel: &Wheel, body: &Body, ground: &Body) -> (Vec3A, Vec3A) {
        let s = wheel.settings();
        let point = if s.enable_suspension_force_point {
            body.position() + to_rvec3(body.rotation() * s.suspension_force_point)
        } else {
            wheel.contact_position
        };
        (
            to_vec3a(point - body.center_of_mass_position()),
            to_vec3a(point - ground.center_of_mass_position()),
        )
    }

    fn calculate_pitch_roll_constraint_properties(&mut self, body: &Body) {
        if self.cos_max_pitch_roll_angle > -1.0 {
            let vehicle_up = body.rotation() * self.up;
            self.cos_pitch_roll_angle = self.world_up.dot(vehicle_up);
            if self.cos_pitch_roll_angle < self.cos_max_pitch_roll_angle {
                let axis = self.world_up.cross(vehicle_up);
                let len = axis.length();
                if len > 0.0 {
                    self.pitch_roll_rotation_axis = axis / len;
                }
                self.pitch_roll_part.calculate_constraint_properties(
                    body,
                    Body::fixed_to_world(),
                    self.pitch_roll_rotation_axis,
                    0.0,
                );
                return;
            }
        }
        self.pitch_roll_part.deactivate();
    }

    /// Stiffness and damping of a wheel's suspension spring along the contact normal.
    fn suspension_stiffness_and_damping(&self, wheel: &Wheel, body: &Body) -> (f32, f32) {
        let s = wheel.settings();
        let spring = s.suspension_spring;
        let (stiffness, damping) = match spring.mode {
            SpringMode::StiffnessAndDamping => (spring.frequency_or_stiffness, spring.damping),
            mode => {
                // The spring should not depend on how the vehicle is loaded: K = 1 / (J M^-1 J^T)
                // at the average suspension length (or at the force point).
                let force_point = if s.enable_suspension_force_point {
                    s.suspension_force_point
                } else {
                    s.position
                        + 0.5
                            * (s.suspension_min_length + s.suspension_max_length)
                            * s.suspension_direction
                };
                let fp_x_neg_up = force_point.cross(-self.up);
                let mp = body.motion_properties().expect("vehicle body is dynamic");
                let effective_mass = 1.0
                    / (mp.inverse_mass()
                        + fp_x_neg_up.dot(mp.local_space_inverse_inertia() * fp_x_neg_up));
                if mode == SpringMode::FrequencyAndDamping {
                    let omega = 2.0 * PI * spring.frequency_or_stiffness;
                    (
                        effective_mass * omega * omega,
                        2.0 * effective_mass * spring.damping * omega,
                    )
                } else {
                    (
                        effective_mass * spring.frequency_or_stiffness,
                        effective_mass * spring.damping,
                    )
                }
            }
        };
        // Along the normal the spring is stiffer by 1 / cos(angle to the suspension), at most
        // 10 times.
        let ws_direction = body.rotation() * s.suspension_direction;
        let cos_angle = ws_direction.dot(-wheel.contact_normal).max(0.1);
        (stiffness / cos_angle, damping / cos_angle)
    }

    fn setup(&mut self, body: &Body, bodies: &BodyManager, dt: f32) {
        for i in 0..self.wheels.len() {
            let wheel = &self.wheels[i];
            if !wheel.has_contact() {
                self.wheels[i].deactivate_parts();
                continue;
            }
            let ground = body_or_world(bodies, wheel.contact_body_id).expect("ground exists");
            let s = wheel.settings();
            let neg_normal = -wheel.contact_normal;
            let (r1_plus_u, r2) = self.suspension_force_point(wheel, body, ground);
            let spring = (s.suspension_max_length > s.suspension_min_length).then(|| {
                let (k, c) = self.suspension_stiffness_and_damping(wheel, body);
                let error =
                    wheel.suspension_length - s.suspension_max_length - s.suspension_preload_length;
                (k, c, error)
            });
            let below_min = wheel.suspension_length < s.suspension_min_length;
            let w = &mut self.wheels[i];
            match spring {
                Some((k, c, error)) => w
                    .suspension_part
                    .calculate_constraint_properties_with_stiffness_and_damping(
                        dt,
                        body,
                        r1_plus_u,
                        ground,
                        r2,
                        neg_normal,
                        w.anti_roll_bar_impulse,
                        error,
                        k,
                        c,
                    ),
                None => w.suspension_part.deactivate(),
            }
            // At the shortest suspension a hard limit stops movement along the normal.
            if below_min {
                w.suspension_max_up_part
                    .calculate_constraint_properties(body, r1_plus_u, ground, r2, neg_normal, 0.0);
            } else {
                w.suspension_max_up_part.deactivate();
            }
            let (longitudinal, lateral) = (w.contact_longitudinal, w.contact_lateral);
            w.longitudinal_part.calculate_constraint_properties(
                body,
                r1_plus_u,
                ground,
                r2,
                -longitudinal,
                0.0,
            );
            w.lateral_part
                .calculate_constraint_properties(body, r1_plus_u, ground, r2, -lateral, 0.0);
        }
        self.calculate_pitch_roll_constraint_properties(body);
    }
}

impl Constraint for VehicleConstraint {
    constraint_base!(Vehicle);

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::IDENTITY
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        Affine3A::IDENTITY
    }

    fn notify_shape_changed(&mut self, _body: BodyId, _delta_com: Vec3A) {}

    /// Active after a step in which the vehicle body or a body under its wheels was awake.
    fn is_active(&self) -> bool {
        self.is_active && self.enabled()
    }

    fn other_bodies(&self) -> &[BodyId] {
        &self.other_bodies
    }

    fn reset_warm_start(&mut self) {
        for w in &mut self.wheels {
            w.deactivate_parts();
        }
        self.pitch_roll_part.deactivate();
    }

    fn setup_velocity_constraint(&mut self, _b1: &Body, _b2: &Body, _dt: f32) {
        unreachable!("a vehicle is set up with its other bodies");
    }

    fn warm_start_velocity_constraint(
        &mut self,
        _b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        _ratio: f32,
    ) {
        unreachable!("a vehicle is solved with its other bodies");
    }

    fn solve_velocity_constraint(
        &mut self,
        _b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        _dt: f32,
    ) -> bool {
        unreachable!("a vehicle is solved with its other bodies");
    }

    fn solve_position_constraint(
        &mut self,
        _b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        _dt: f32,
        _baumgarte: f32,
    ) -> bool {
        unreachable!("a vehicle is solved with its other bodies");
    }

    fn setup_velocity_constraint_with_others(
        &mut self,
        b1: &Body,
        _b2: &Body,
        others: &BodyManager,
        dt: f32,
    ) {
        self.setup(b1, others, dt);
    }

    fn warm_start_velocity_constraint_with_others(
        &mut self,
        b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        others: &mut OtherBodies,
        ratio: f32,
    ) {
        for w in self.wheels.iter_mut().filter(|w| w.has_contact()) {
            w.warm_start(b1, others, ratio);
        }
        let mut world = ConstraintBody::Fixed(Body::fixed_to_world());
        self.pitch_roll_part.warm_start(b1, &mut world, ratio);
    }

    fn solve_velocity_constraint_with_others(
        &mut self,
        b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        others: &mut OtherBodies,
        dt: f32,
    ) -> bool {
        let mut impulse = false;
        for w in self.wheels.iter_mut().filter(|w| w.has_contact()) {
            impulse |= w.solve_suspension_parts(b1, others);
        }
        impulse |= self.with_controller(|c, v| {
            c.solve_longitudinal_and_lateral_constraints(v, b1, others, dt)
        });
        if self.pitch_roll_part.is_active() {
            let mut world = ConstraintBody::Fixed(Body::fixed_to_world());
            impulse |= self.pitch_roll_part.solve_velocity_constraint(
                b1,
                &mut world,
                self.pitch_roll_rotation_axis,
                0.0,
                f32::MAX,
            );
        }
        impulse
    }

    fn solve_position_constraint_with_others(
        &mut self,
        b1: &mut ConstraintBody,
        _b2: &mut ConstraintBody,
        others: &mut OtherBodies,
        _dt: f32,
        baumgarte: f32,
    ) -> bool {
        let mut impulse = false;
        // Every wheel measures its error against the body as it was before any wheel corrected
        // it, so the corrections do not depend on the order of the wheels.
        let (position, rotation) = (b1.position(), b1.rotation());
        for i in 0..self.wheels.len() {
            let w = &self.wheels[i];
            if !w.has_contact() {
                continue;
            }
            // The axle at the shortest suspension must not pass the plane through the contact
            // and the axle at the time of the contact (assumes only the vehicle moved).
            let s = w.settings();
            let min_suspension_position = position
                + to_rvec3(rotation * s.position)
                + to_rvec3(s.suspension_min_length * (rotation * s.suspension_direction));
            let max_up_error = (to_rvec3(w.contact_normal).dot(min_suspension_position)
                - w.axle_plane_constant) as f32;
            if max_up_error < 0.0 {
                let (r1_plus_u, r2) = {
                    let ground = w.ground(others);
                    self.suspension_force_point(w, b1, &ground)
                };
                let neg_normal = -w.contact_normal;
                let w = &mut self.wheels[i];
                {
                    let ground = w.ground(others);
                    w.suspension_max_up_part.calculate_constraint_properties(
                        b1, r1_plus_u, &ground, r2, neg_normal, 0.0,
                    );
                }
                impulse |= w.solve_max_up_position(b1, others, max_up_error, baumgarte);
            }
        }
        self.calculate_pitch_roll_constraint_properties(b1);
        if self.pitch_roll_part.is_active() {
            let mut world = ConstraintBody::Fixed(Body::fixed_to_world());
            impulse |= self.pitch_roll_part.solve_position_constraint(
                b1,
                &mut world,
                self.cos_pitch_roll_angle - self.cos_max_pitch_roll_angle,
                baumgarte,
            );
        }
        impulse
    }

    fn save_state(&self, out: &mut dyn StreamOut) {
        out.write(&Constraint::enabled(self));
        self.controller().save_state(out);
        for w in &self.wheels {
            w.save_state(out);
        }
        out.write(&self.pitch_roll_rotation_axis);
        out.write(&self.pitch_roll_part);
        out.write(&self.current_step);
    }

    fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        let mut enabled = Constraint::enabled(self);
        inp.read(&mut enabled);
        self.set_enabled(enabled);
        self.controller_mut().restore_state(inp);
        for w in &mut self.wheels {
            w.restore_state(inp);
        }
        inp.read(&mut self.pitch_roll_rotation_axis);
        inp.read(&mut self.pitch_roll_part);
        inp.read(&mut self.current_step);
        self.update_other_bodies();
    }
}

/// Runs a vehicle's step (finding the ground under its wheels) before every collision step.
#[derive(Clone, Copy, Debug)]
pub struct VehicleStepListener {
    pub constraint: ConstraintId,
}

impl PhysicsStepListener for VehicleStepListener {
    fn on_step(&self, context: &StepListenerContext, world: &mut PhysicsWorld) {
        let Some(mut c) = world.constraints.take(self.constraint) else {
            return;
        };
        if let Some(vehicle) = c.downcast_mut::<VehicleConstraint>() {
            vehicle.on_step(context, world);
        }
        world.constraints.put_back(self.constraint, c);
    }
}

impl PhysicsWorld {
    /// Adds a vehicle and the step listener that runs its step. Remove both to remove the
    /// vehicle: `remove_step_listener(&listener)` and `remove_constraint(id)`.
    pub fn add_vehicle_constraint(
        &mut self,
        vehicle: VehicleConstraint,
    ) -> (ConstraintId, Arc<dyn PhysicsStepListener>) {
        let id = self.add_constraint(Box::new(vehicle));
        let listener: Arc<dyn PhysicsStepListener> =
            Arc::new(VehicleStepListener { constraint: id });
        self.add_step_listener(listener.clone());
        (id, listener)
    }
}
