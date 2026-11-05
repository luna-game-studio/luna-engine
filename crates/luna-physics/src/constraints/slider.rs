//! Slider (prismatic joint): translation along one axis, with limits, a limit spring, friction
//! and a motor.

use crate::body::{Body, BodyId};
use crate::constraints::body::{
    ConstraintBody, com_delta, rotation_matrix, to_local_dir, to_local_point,
};
use crate::constraints::fixed::auto_detect_anchor;
use crate::constraints::parts::{
    AxisConstraintPart, DualAxisConstraintPart, RotationEulerConstraintPart,
    inv_initial_orientation_xy,
};
use crate::constraints::point::local_point;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, MotorSettings, MotorState,
    SpringSettings, constraint_base, constraint_state, two_body_settings,
};
use crate::math::{
    Affine3A, Mat3A, Quat, RVec3, Vec3A, normalized_perpendicular, to_rvec3, to_vec3a,
};

#[derive(Clone, Debug, PartialEq)]
pub struct SliderConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    /// World space only: put the slider at the mass weighted average of the centers of mass
    /// (`point1`/`point2` are ignored).
    pub auto_detect_point: bool,
    pub point1: RVec3,
    /// Sliding direction on body 1.
    pub slider_axis1: Vec3A,
    /// Perpendicular to the slider axis; with it fixes the rotation.
    pub normal_axis1: Vec3A,
    pub point2: RVec3,
    pub slider_axis2: Vec3A,
    pub normal_axis2: Vec3A,
    /// Limits along the slider axis (min <= 0 <= max); the infinite range means no limits.
    pub limits_min: f32,
    pub limits_max: f32,
    /// Makes the limits soft.
    pub limits_spring_settings: SpringSettings,
    /// Friction force when the motor is off (N).
    pub max_friction_force: f32,
    pub motor_settings: MotorSettings,
}

impl Default for SliderConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            auto_detect_point: false,
            point1: RVec3::ZERO,
            slider_axis1: Vec3A::X,
            normal_axis1: Vec3A::Y,
            point2: RVec3::ZERO,
            slider_axis2: Vec3A::X,
            normal_axis2: Vec3A::Y,
            limits_min: -f32::MAX,
            limits_max: f32::MAX,
            limits_spring_settings: SpringSettings::default(),
            max_friction_force: 0.0,
            motor_settings: MotorSettings::default(),
        }
    }
}

impl SliderConstraintSettings {
    /// Sets the slider axis of both bodies and a perpendicular normal (world space).
    pub fn set_slider_axis(&mut self, axis: Vec3A) {
        debug_assert_eq!(self.space, ConstraintSpace::WorldSpace);
        self.slider_axis1 = axis;
        self.slider_axis2 = axis;
        self.normal_axis1 = normalized_perpendicular(axis);
        self.normal_axis2 = self.normal_axis1;
    }
}

/// Removes 5 degrees of freedom: the rotation is fixed and the points stay on the slider axis.
#[derive(Clone, Debug)]
pub struct SliderConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    local_space_slider_axis1: Vec3A,
    local_space_normal1: Vec3A,
    local_space_normal2: Vec3A,
    inv_initial_orientation: Quat,
    has_limits: bool,
    limits_min: f32,
    limits_max: f32,
    limits_spring_settings: SpringSettings,
    max_friction_force: f32,
    motor_settings: MotorSettings,
    motor_state: MotorState,
    target_velocity: f32,
    target_position: f32,
    r1: Vec3A,
    r2: Vec3A,
    u: Vec3A,
    world_space_slider_axis: Vec3A,
    n1: Vec3A,
    n2: Vec3A,
    d: f32,
    position_part: DualAxisConstraintPart,
    rotation_part: RotationEulerConstraintPart,
    position_limits_part: AxisConstraintPart,
    motor_part: AxisConstraintPart,
}

two_body_settings!(SliderConstraintSettings, SliderConstraint);

impl SliderConstraint {
    pub fn new(s: &SliderConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let mut inv_initial_orientation = inv_initial_orientation_xy(
            s.slider_axis1,
            s.normal_axis1,
            s.slider_axis2,
            s.normal_axis2,
        );
        let (p1, p2, axis1, normal1) = match s.space {
            ConstraintSpace::WorldSpace => {
                let (p1, p2) = if s.auto_detect_point {
                    let anchor = auto_detect_anchor(body1, body2);
                    (to_local_point(body1, anchor), to_local_point(body2, anchor))
                } else {
                    (
                        to_local_point(body1, s.point1),
                        to_local_point(body2, s.point2),
                    )
                };
                inv_initial_orientation =
                    body2.rotation().conjugate() * inv_initial_orientation * body1.rotation();
                (
                    p1,
                    p2,
                    to_local_dir(body1, s.slider_axis1).normalize(),
                    to_local_dir(body1, s.normal_axis1).normalize(),
                )
            }
            ConstraintSpace::LocalToBodyCom => (
                local_point(s.space, body1, s.point1),
                local_point(s.space, body2, s.point2),
                s.slider_axis1,
                s.normal_axis1,
            ),
        };
        debug_assert!(
            s.limits_min != s.limits_max || s.limits_spring_settings.frequency_or_stiffness > 0.0,
            "a fixed constraint is better for a slider without range"
        );
        let mut c = Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: p1,
            local_space_position2: p2,
            local_space_slider_axis1: axis1,
            local_space_normal1: normal1,
            local_space_normal2: axis1.cross(normal1),
            inv_initial_orientation,
            has_limits: false,
            limits_min: 0.0,
            limits_max: 0.0,
            limits_spring_settings: s.limits_spring_settings,
            max_friction_force: s.max_friction_force,
            motor_settings: s.motor_settings,
            motor_state: MotorState::Off,
            target_velocity: 0.0,
            target_position: 0.0,
            r1: Vec3A::ZERO,
            r2: Vec3A::ZERO,
            u: Vec3A::ZERO,
            world_space_slider_axis: Vec3A::ZERO,
            n1: Vec3A::ZERO,
            n2: Vec3A::ZERO,
            d: 0.0,
            position_part: DualAxisConstraintPart::default(),
            rotation_part: RotationEulerConstraintPart::default(),
            position_limits_part: AxisConstraintPart::default(),
            motor_part: AxisConstraintPart::default(),
        };
        c.set_limits(s.limits_min, s.limits_max);
        c
    }

    /// Position of body 2 along the slider axis relative to where the constraint was made.
    pub fn current_position(&self, b1: &Body, b2: &Body) -> f32 {
        self.position_from(
            b1.rotation(),
            b1.center_of_mass_position(),
            b2.rotation(),
            b2.center_of_mass_position(),
        )
    }

    /// The position given the rotations and centers of mass of body 1 and body 2.
    pub(crate) fn position_from(
        &self,
        rotation1: Quat,
        com1: RVec3,
        rotation2: Quat,
        com2: RVec3,
    ) -> f32 {
        let r1 = rotation1 * self.local_space_position1;
        let r2 = rotation2 * self.local_space_position2;
        let u = to_vec3a(com2 - com1) + r2 - r1;
        u.dot(rotation1 * self.local_space_slider_axis1)
    }

    pub fn set_max_friction_force(&mut self, force: f32) {
        self.max_friction_force = force;
    }

    pub fn max_friction_force(&self) -> f32 {
        self.max_friction_force
    }

    pub fn motor_settings(&self) -> &MotorSettings {
        &self.motor_settings
    }

    pub fn motor_settings_mut(&mut self) -> &mut MotorSettings {
        &mut self.motor_settings
    }

    pub fn set_motor_state(&mut self, state: MotorState) {
        debug_assert!(state == MotorState::Off || self.motor_settings.is_valid());
        self.motor_state = state;
    }

    pub fn motor_state(&self) -> MotorState {
        self.motor_state
    }

    /// Target of a velocity motor (m/s).
    pub fn set_target_velocity(&mut self, v: f32) {
        self.target_velocity = v;
    }

    pub fn target_velocity(&self) -> f32 {
        self.target_velocity
    }

    /// Target of a position motor (m), clamped to the limits.
    pub fn set_target_position(&mut self, p: f32) {
        self.target_position = if self.has_limits {
            p.clamp(self.limits_min, self.limits_max)
        } else {
            p
        };
    }

    pub fn target_position(&self) -> f32 {
        self.target_position
    }

    pub fn set_limits(&mut self, min: f32, max: f32) {
        debug_assert!(min <= 0.0 && max >= 0.0);
        self.limits_min = min;
        self.limits_max = max;
        self.has_limits = min != -f32::MAX || max != f32::MAX;
    }

    pub fn limits_min(&self) -> f32 {
        self.limits_min
    }

    pub fn limits_max(&self) -> f32 {
        self.limits_max
    }

    pub fn has_limits(&self) -> bool {
        self.has_limits
    }

    pub fn limits_spring_settings(&self) -> &SpringSettings {
        &self.limits_spring_settings
    }

    pub fn set_limits_spring_settings(&mut self, s: SpringSettings) {
        self.limits_spring_settings = s;
    }

    pub fn total_lambda_position(&self) -> [f32; 2] {
        self.position_part.total_lambda()
    }

    pub fn total_lambda_position_limits(&self) -> f32 {
        self.position_limits_part.total_lambda()
    }

    pub fn total_lambda_rotation(&self) -> Vec3A {
        self.rotation_part.total_lambda()
    }

    pub fn total_lambda_motor(&self) -> f32 {
        self.motor_part.total_lambda()
    }

    pub fn settings(&self) -> SliderConstraintSettings {
        let inv_initial_rotation = Mat3A::from_quat(self.inv_initial_orientation);
        SliderConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            auto_detect_point: false,
            point1: to_rvec3(self.local_space_position1),
            slider_axis1: self.local_space_slider_axis1,
            normal_axis1: self.local_space_normal1,
            point2: to_rvec3(self.local_space_position2),
            slider_axis2: inv_initial_rotation * self.local_space_slider_axis1,
            normal_axis2: inv_initial_rotation * self.local_space_normal1,
            limits_min: self.limits_min,
            limits_max: self.limits_max,
            limits_spring_settings: self.limits_spring_settings,
            max_friction_force: self.max_friction_force,
            motor_settings: self.motor_settings,
        }
    }

    fn calculate_r1_r2_u(&mut self, b1: &Body, r1: &Mat3A, b2: &Body, r2: &Mat3A) {
        self.r1 = *r1 * self.local_space_position1;
        self.r2 = *r2 * self.local_space_position2;
        self.u = com_delta(b1, b2) + self.r2 - self.r1;
    }

    fn calculate_position_constraint_properties(
        &mut self,
        b1: &Body,
        r1: &Mat3A,
        b2: &Body,
        r2: &Mat3A,
    ) {
        self.n1 = *r1 * self.local_space_normal1;
        self.n2 = *r1 * self.local_space_normal2;
        self.position_part.calculate_constraint_properties(
            b1,
            r1,
            self.r1 + self.u,
            b2,
            r2,
            self.r2,
            self.n1,
            self.n2,
        );
    }

    fn calculate_sliding_axis_and_position(&mut self, r1: &Mat3A) {
        if self.has_limits || self.motor_state != MotorState::Off || self.max_friction_force > 0.0 {
            self.world_space_slider_axis = *r1 * self.local_space_slider_axis1;
            self.d = self.u.dot(self.world_space_slider_axis);
        }
    }

    fn calculate_position_limits_constraint_properties(&mut self, b1: &Body, b2: &Body, dt: f32) {
        let below_min = self.d <= self.limits_min;
        if self.has_limits && (below_min || self.d >= self.limits_max) {
            let limit = if below_min {
                self.limits_min
            } else {
                self.limits_max
            };
            self.position_limits_part
                .calculate_constraint_properties_with_settings_for_limit(
                    dt,
                    b1,
                    self.r1 + self.u,
                    b2,
                    self.r2,
                    self.world_space_slider_axis,
                    0.0,
                    self.d - limit,
                    &self.limits_spring_settings,
                );
        } else {
            self.position_limits_part.deactivate();
        }
    }

    fn calculate_motor_constraint_properties(&mut self, b1: &Body, b2: &Body, dt: f32) {
        let spring = self.motor_settings.spring_settings;
        let (r1_plus_u, r2, axis) = (self.r1 + self.u, self.r2, self.world_space_slider_axis);
        let error = self.d - self.target_position;
        match self.motor_state {
            MotorState::Off => {
                if self.max_friction_force > 0.0 {
                    self.motor_part
                        .calculate_constraint_properties(b1, r1_plus_u, b2, r2, axis, 0.0);
                } else {
                    self.motor_part.deactivate();
                }
            }
            MotorState::Velocity => {
                self.motor_part.calculate_constraint_properties(
                    b1,
                    r1_plus_u,
                    b2,
                    r2,
                    axis,
                    -self.target_velocity,
                );
            }
            MotorState::Position => {
                if spring.has_stiffness() {
                    self.motor_part
                        .calculate_constraint_properties_with_settings_for_motor(
                            dt, b1, r1_plus_u, b2, r2, axis, 0.0, error, &spring,
                        );
                } else {
                    self.motor_part.deactivate();
                }
            }
            MotorState::PositionAndVelocity => {
                if spring.has_stiffness_or_damping() {
                    self.motor_part
                        .calculate_constraint_properties_with_settings_for_motor(
                            dt,
                            b1,
                            r1_plus_u,
                            b2,
                            r2,
                            axis,
                            -self.target_velocity,
                            error,
                            &spring,
                        );
                } else {
                    self.motor_part.deactivate();
                }
            }
        }
    }
}

impl Constraint for SliderConstraint {
    constraint_base!(Slider);
    constraint_state!(
        motor_part,
        position_part,
        rotation_part,
        position_limits_part,
        motor_state,
        target_velocity,
        target_position
    );

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::from_mat3_translation(
            Mat3A::from_cols(
                self.local_space_slider_axis1,
                self.local_space_normal1,
                self.local_space_normal2,
            )
            .into(),
            self.local_space_position1.into(),
        )
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        let m = Mat3A::from_quat(self.inv_initial_orientation)
            * Mat3A::from_cols(
                self.local_space_slider_axis1,
                self.local_space_normal1,
                self.local_space_normal2,
            );
        Affine3A::from_mat3_translation(m.into(), self.local_space_position2.into())
    }

    fn notify_shape_changed(&mut self, body: BodyId, delta_com: Vec3A) {
        if self.base.body1 == body {
            self.local_space_position1 -= delta_com;
        } else if self.base.body2 == body {
            self.local_space_position2 -= delta_com;
        }
    }

    fn reset_warm_start(&mut self) {
        self.motor_part.deactivate();
        self.position_part.deactivate();
        self.rotation_part.deactivate();
        self.position_limits_part.deactivate();
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, dt: f32) {
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.calculate_r1_r2_u(b1, &r1, b2, &r2);
        self.calculate_position_constraint_properties(b1, &r1, b2, &r2);
        self.rotation_part
            .calculate_constraint_properties(b1, &r1, b2, &r2);
        self.calculate_sliding_axis_and_position(&r1);
        self.calculate_position_limits_constraint_properties(b1, b2, dt);
        self.calculate_motor_constraint_properties(b1, b2, dt);
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        // The motor first, so the other parts can correct for it.
        self.motor_part
            .warm_start(b1, b2, self.world_space_slider_axis, ratio);
        self.position_part
            .warm_start(b1, b2, self.n1, self.n2, ratio);
        self.rotation_part.warm_start(b1, b2, ratio);
        self.position_limits_part
            .warm_start(b1, b2, self.world_space_slider_axis, ratio);
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
    ) -> bool {
        let mut motor = false;
        if self.motor_part.is_active() {
            let (min, max) = match self.motor_state {
                MotorState::Off => {
                    let max = self.max_friction_force * dt;
                    (-max, max)
                }
                _ => (
                    dt * self.motor_settings.min_force_limit,
                    dt * self.motor_settings.max_force_limit,
                ),
            };
            motor = self.motor_part.solve_velocity_constraint(
                b1,
                b2,
                self.world_space_slider_axis,
                min,
                max,
            );
        }
        let pos = self
            .position_part
            .solve_velocity_constraint(b1, b2, self.n1, self.n2);
        let rot = self.rotation_part.solve_velocity_constraint(b1, b2);
        let mut limit = false;
        if self.position_limits_part.is_active() {
            let (min, max) = if self.limits_min == self.limits_max {
                (-f32::MAX, f32::MAX)
            } else if self.d <= self.limits_min {
                (0.0, f32::MAX)
            } else {
                (-f32::MAX, 0.0)
            };
            limit = self.position_limits_part.solve_velocity_constraint(
                b1,
                b2,
                self.world_space_slider_axis,
                min,
                max,
            );
        }
        motor || pos || rot || limit
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
        baumgarte: f32,
    ) -> bool {
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.calculate_r1_r2_u(b1, &r1, b2, &r2);
        self.calculate_position_constraint_properties(b1, &r1, b2, &r2);
        let pos = self
            .position_part
            .solve_position_constraint(b1, b2, self.u, self.n1, self.n2, baumgarte);
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.rotation_part
            .calculate_constraint_properties(b1, &r1, b2, &r2);
        let rot = self.rotation_part.solve_position_constraint(
            b1,
            b2,
            self.inv_initial_orientation,
            baumgarte,
        );
        let mut limit = false;
        if self.has_limits && self.limits_spring_settings.frequency_or_stiffness <= 0.0 {
            let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
            self.calculate_r1_r2_u(b1, &r1, b2, &r2);
            self.calculate_sliding_axis_and_position(&r1);
            self.calculate_position_limits_constraint_properties(b1, b2, dt);
            if self.position_limits_part.is_active() {
                let limit_value = if self.d <= self.limits_min {
                    self.limits_min
                } else {
                    debug_assert!(self.d >= self.limits_max);
                    self.limits_max
                };
                limit = self.position_limits_part.solve_position_constraint(
                    b1,
                    b2,
                    self.world_space_slider_axis,
                    self.d - limit_value,
                    baumgarte,
                );
            }
        }
        pos || rot || limit
    }
}
