//! Hinge (revolute joint): rotation around one axis, with limits, a limit spring, friction and a
//! motor.

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, rotation_matrix, to_local_dir};
use crate::constraints::parts::{
    AngleConstraintPart, HingeRotationConstraintPart, PointConstraintPart,
    inv_initial_orientation_xz,
};
use crate::constraints::point::local_point;
use crate::constraints::util::{center_angle_around_zero, rotation_angle};
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, MotorSettings, MotorState,
    SpringSettings, constraint_base, constraint_state, two_body_settings,
};
use crate::math::{Affine3A, Mat3A, PI, Quat, RVec3, Vec3A, to_rvec3};

#[derive(Clone, Debug, PartialEq)]
pub struct HingeConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    pub point1: RVec3,
    /// Rotation axis on body 1.
    pub hinge_axis1: Vec3A,
    /// Perpendicular to the hinge axis; the angle is measured from it.
    pub normal_axis1: Vec3A,
    pub point2: RVec3,
    pub hinge_axis2: Vec3A,
    pub normal_axis2: Vec3A,
    /// Limits in [-pi, 0] and [0, pi]; the full range means no limits.
    pub limits_min: f32,
    pub limits_max: f32,
    /// Makes the limits soft.
    pub limits_spring_settings: SpringSettings,
    /// Friction torque when the motor is off (N m).
    pub max_friction_torque: f32,
    pub motor_settings: MotorSettings,
}

impl Default for HingeConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            point1: RVec3::ZERO,
            hinge_axis1: Vec3A::Y,
            normal_axis1: Vec3A::X,
            point2: RVec3::ZERO,
            hinge_axis2: Vec3A::Y,
            normal_axis2: Vec3A::X,
            limits_min: -PI,
            limits_max: PI,
            limits_spring_settings: SpringSettings::default(),
            max_friction_torque: 0.0,
            motor_settings: MotorSettings::default(),
        }
    }
}

/// Removes 5 degrees of freedom: the points stay together and only rotation around the hinge
/// axis is free.
#[derive(Clone, Debug)]
pub struct HingeConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    local_space_hinge_axis1: Vec3A,
    local_space_hinge_axis2: Vec3A,
    local_space_normal_axis1: Vec3A,
    local_space_normal_axis2: Vec3A,
    inv_initial_orientation: Quat,
    has_limits: bool,
    limits_min: f32,
    limits_max: f32,
    limits_spring_settings: SpringSettings,
    max_friction_torque: f32,
    motor_settings: MotorSettings,
    motor_state: MotorState,
    target_angular_velocity: f32,
    target_angle: f32,
    theta: f32,
    a1: Vec3A,
    point_part: PointConstraintPart,
    rotation_part: HingeRotationConstraintPart,
    rotation_limits_part: AngleConstraintPart,
    motor_part: AngleConstraintPart,
}

two_body_settings!(HingeConstraintSettings, HingeConstraint);

impl HingeConstraint {
    pub fn new(s: &HingeConstraintSettings, body1: &Body, body2: &Body) -> Self {
        debug_assert!(
            s.limits_min != s.limits_max || s.limits_spring_settings.frequency_or_stiffness > 0.0,
            "a fixed constraint is better for a hinge without range"
        );
        let mut inv_initial_orientation = inv_initial_orientation_xz(
            s.normal_axis1,
            s.hinge_axis1,
            s.normal_axis2,
            s.hinge_axis2,
        );
        let (h1, n1, h2, n2) = match s.space {
            ConstraintSpace::WorldSpace => {
                inv_initial_orientation =
                    body2.rotation().conjugate() * inv_initial_orientation * body1.rotation();
                (
                    to_local_dir(body1, s.hinge_axis1).normalize(),
                    to_local_dir(body1, s.normal_axis1).normalize(),
                    to_local_dir(body2, s.hinge_axis2).normalize(),
                    to_local_dir(body2, s.normal_axis2).normalize(),
                )
            }
            ConstraintSpace::LocalToBodyCom => {
                (s.hinge_axis1, s.normal_axis1, s.hinge_axis2, s.normal_axis2)
            }
        };
        let mut c = Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: local_point(s.space, body1, s.point1),
            local_space_position2: local_point(s.space, body2, s.point2),
            local_space_hinge_axis1: h1,
            local_space_hinge_axis2: h2,
            local_space_normal_axis1: n1,
            local_space_normal_axis2: n2,
            inv_initial_orientation,
            has_limits: false,
            limits_min: 0.0,
            limits_max: 0.0,
            limits_spring_settings: s.limits_spring_settings,
            max_friction_torque: s.max_friction_torque,
            motor_settings: s.motor_settings,
            motor_state: MotorState::Off,
            target_angular_velocity: 0.0,
            target_angle: 0.0,
            theta: 0.0,
            a1: Vec3A::ZERO,
            point_part: PointConstraintPart::default(),
            rotation_part: HingeRotationConstraintPart::default(),
            rotation_limits_part: AngleConstraintPart::default(),
            motor_part: AngleConstraintPart::default(),
        };
        c.set_limits(s.limits_min, s.limits_max);
        c
    }

    pub fn local_space_point1(&self) -> Vec3A {
        self.local_space_position1
    }

    pub fn local_space_point2(&self) -> Vec3A {
        self.local_space_position2
    }

    pub fn local_space_hinge_axis1(&self) -> Vec3A {
        self.local_space_hinge_axis1
    }

    pub fn local_space_hinge_axis2(&self) -> Vec3A {
        self.local_space_hinge_axis2
    }

    pub fn local_space_normal_axis1(&self) -> Vec3A {
        self.local_space_normal_axis1
    }

    pub fn local_space_normal_axis2(&self) -> Vec3A {
        self.local_space_normal_axis2
    }

    /// The current angle (radians) given the two bodies of this constraint.
    pub fn current_angle(&self, b1: &Body, b2: &Body) -> f32 {
        self.angle_from_rotations(b1.rotation(), b2.rotation())
    }

    /// The angle given the rotations of body 1 and body 2: rotation of body 2 relative to its
    /// initial orientation around the hinge axis of body 1.
    pub(crate) fn angle_from_rotations(&self, rotation1: Quat, rotation2: Quat) -> f32 {
        let diff = rotation2 * self.inv_initial_orientation * rotation1.conjugate();
        rotation_angle(diff, rotation1 * self.local_space_hinge_axis1)
    }

    pub fn set_max_friction_torque(&mut self, torque: f32) {
        self.max_friction_torque = torque;
    }

    pub fn max_friction_torque(&self) -> f32 {
        self.max_friction_torque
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

    /// Target of a velocity motor (rad/s).
    pub fn set_target_angular_velocity(&mut self, w: f32) {
        self.target_angular_velocity = w;
    }

    pub fn target_angular_velocity(&self) -> f32 {
        self.target_angular_velocity
    }

    /// Target of a position motor (rad), clamped to the limits.
    pub fn set_target_angle(&mut self, angle: f32) {
        self.target_angle = if self.has_limits {
            angle.clamp(self.limits_min, self.limits_max)
        } else {
            angle
        };
    }

    pub fn target_angle(&self) -> f32 {
        self.target_angle
    }

    /// Target angle from an orientation of body 2 relative to body 1 (in body 1 space).
    pub fn set_target_orientation_bs(&mut self, orientation: Quat) {
        let rh1 = orientation * self.inv_initial_orientation;
        self.set_target_angle(rotation_angle(rh1, self.local_space_hinge_axis1));
    }

    pub fn set_limits(&mut self, min: f32, max: f32) {
        debug_assert!((-PI..=0.0).contains(&min));
        debug_assert!((0.0..=PI).contains(&max));
        self.limits_min = min;
        self.limits_max = max;
        self.has_limits = min > -PI || max < PI;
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

    pub fn total_lambda_position(&self) -> Vec3A {
        self.point_part.total_lambda()
    }

    pub fn total_lambda_rotation(&self) -> [f32; 2] {
        self.rotation_part.total_lambda()
    }

    pub fn total_lambda_rotation_limits(&self) -> f32 {
        self.rotation_limits_part.total_lambda()
    }

    pub fn total_lambda_motor(&self) -> f32 {
        self.motor_part.total_lambda()
    }

    pub fn settings(&self) -> HingeConstraintSettings {
        HingeConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            point1: to_rvec3(self.local_space_position1),
            hinge_axis1: self.local_space_hinge_axis1,
            normal_axis1: self.local_space_normal_axis1,
            point2: to_rvec3(self.local_space_position2),
            hinge_axis2: self.local_space_hinge_axis2,
            normal_axis2: self.local_space_normal_axis2,
            limits_min: self.limits_min,
            limits_max: self.limits_max,
            limits_spring_settings: self.limits_spring_settings,
            max_friction_torque: self.max_friction_torque,
            motor_settings: self.motor_settings,
        }
    }

    fn calculate_a1_and_theta(&mut self, b1: &Body, b2: &Body) {
        if self.has_limits || self.motor_state != MotorState::Off || self.max_friction_torque > 0.0
        {
            let rotation1 = b1.rotation();
            let diff = b2.rotation() * self.inv_initial_orientation * rotation1.conjugate();
            self.a1 = rotation1 * self.local_space_hinge_axis1;
            self.theta = rotation_angle(diff, self.a1);
        }
    }

    fn smallest_angle_to_limit(&self) -> f32 {
        let to_min = center_angle_around_zero(self.theta - self.limits_min);
        let to_max = center_angle_around_zero(self.theta - self.limits_max);
        if to_min.abs() < to_max.abs() {
            to_min
        } else {
            to_max
        }
    }

    fn is_min_limit_closest(&self) -> bool {
        let to_min = center_angle_around_zero(self.theta - self.limits_min);
        let to_max = center_angle_around_zero(self.theta - self.limits_max);
        to_min.abs() < to_max.abs()
    }

    fn calculate_rotation_limits_constraint_properties(&mut self, b1: &Body, b2: &Body, dt: f32) {
        if self.has_limits && (self.theta <= self.limits_min || self.theta >= self.limits_max) {
            let c = self.smallest_angle_to_limit();
            self.rotation_limits_part
                .calculate_constraint_properties_with_settings_for_limit(
                    dt,
                    b1,
                    b2,
                    self.a1,
                    0.0,
                    c,
                    &self.limits_spring_settings,
                );
        } else {
            self.rotation_limits_part.deactivate();
        }
    }

    fn calculate_motor_constraint_properties(&mut self, b1: &Body, b2: &Body, dt: f32) {
        let spring = self.motor_settings.spring_settings;
        let error = center_angle_around_zero(self.theta - self.target_angle);
        match self.motor_state {
            MotorState::Off => {
                if self.max_friction_torque > 0.0 {
                    self.motor_part
                        .calculate_constraint_properties(b1, b2, self.a1, 0.0);
                } else {
                    self.motor_part.deactivate();
                }
            }
            MotorState::Velocity => {
                self.motor_part.calculate_constraint_properties(
                    b1,
                    b2,
                    self.a1,
                    -self.target_angular_velocity,
                );
            }
            MotorState::Position => {
                if spring.has_stiffness() {
                    self.motor_part
                        .calculate_constraint_properties_with_settings_for_motor(
                            dt, b1, b2, self.a1, 0.0, error, &spring,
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
                            b2,
                            self.a1,
                            -self.target_angular_velocity,
                            error,
                            &spring,
                        );
                } else {
                    self.motor_part.deactivate();
                }
            }
        }
    }

    fn calculate_rotation_part(&mut self, b1: &Body, r1: &Mat3A, b2: &Body, r2: &Mat3A) {
        self.rotation_part.calculate_constraint_properties(
            b1,
            r1,
            *r1 * self.local_space_hinge_axis1,
            b2,
            r2,
            *r2 * self.local_space_hinge_axis2,
        );
    }
}

impl Constraint for HingeConstraint {
    constraint_base!(Hinge);
    constraint_state!(
        motor_part,
        rotation_part,
        point_part,
        rotation_limits_part,
        motor_state,
        target_angular_velocity,
        target_angle
    );

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::from_mat3_translation(
            Mat3A::from_cols(
                self.local_space_hinge_axis1,
                self.local_space_normal_axis1,
                self.local_space_hinge_axis1
                    .cross(self.local_space_normal_axis1),
            )
            .into(),
            self.local_space_position1.into(),
        )
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        Affine3A::from_mat3_translation(
            Mat3A::from_cols(
                self.local_space_hinge_axis2,
                self.local_space_normal_axis2,
                self.local_space_hinge_axis2
                    .cross(self.local_space_normal_axis2),
            )
            .into(),
            self.local_space_position2.into(),
        )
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
        self.point_part.deactivate();
        self.rotation_part.deactivate();
        self.rotation_limits_part.deactivate();
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, dt: f32) {
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.point_part.calculate_constraint_properties(
            b1,
            &r1,
            self.local_space_position1,
            b2,
            &r2,
            self.local_space_position2,
        );
        self.calculate_rotation_part(b1, &r1, b2, &r2);
        self.calculate_a1_and_theta(b1, b2);
        self.calculate_rotation_limits_constraint_properties(b1, b2, dt);
        self.calculate_motor_constraint_properties(b1, b2, dt);
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        // The motor first, so the other parts can correct for it.
        self.motor_part.warm_start(b1, b2, ratio);
        self.point_part.warm_start(b1, b2, ratio);
        self.rotation_part.warm_start(b1, b2, ratio);
        self.rotation_limits_part.warm_start(b1, b2, ratio);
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
                    let max = self.max_friction_torque * dt;
                    (-max, max)
                }
                _ => (
                    dt * self.motor_settings.min_torque_limit,
                    dt * self.motor_settings.max_torque_limit,
                ),
            };
            motor = self
                .motor_part
                .solve_velocity_constraint(b1, b2, self.a1, min, max);
        }
        let pos = self.point_part.solve_velocity_constraint(b1, b2);
        let rot = self.rotation_part.solve_velocity_constraint(b1, b2);
        let mut limit = false;
        if self.rotation_limits_part.is_active() {
            let (min, max) = if self.limits_min == self.limits_max {
                (-f32::MAX, f32::MAX)
            } else if self.is_min_limit_closest() {
                (0.0, f32::MAX)
            } else {
                (-f32::MAX, 0.0)
            };
            limit = self
                .rotation_limits_part
                .solve_velocity_constraint(b1, b2, self.a1, min, max);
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
        self.point_part.calculate_constraint_properties(
            b1,
            &r1,
            self.local_space_position1,
            b2,
            &r2,
            self.local_space_position2,
        );
        let pos = self.point_part.solve_position_constraint(b1, b2, baumgarte);
        // The point correction rotated the bodies.
        let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
        self.calculate_rotation_part(b1, &r1, b2, &r2);
        let rot = self
            .rotation_part
            .solve_position_constraint(b1, b2, baumgarte);
        let mut limit = false;
        if self.has_limits && self.limits_spring_settings.frequency_or_stiffness <= 0.0 {
            self.calculate_a1_and_theta(b1, b2);
            self.calculate_rotation_limits_constraint_properties(b1, b2, dt);
            if self.rotation_limits_part.is_active() {
                let c = self.smallest_angle_to_limit();
                limit = self
                    .rotation_limits_part
                    .solve_position_constraint(b1, b2, c, baumgarte);
            }
        }
        pos || rot || limit
    }
}
