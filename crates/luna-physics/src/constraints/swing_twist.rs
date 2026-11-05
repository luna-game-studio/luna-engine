//! Swing twist joint (shoulder): a ball joint with a swing cone or pyramid, twist limits,
//! friction and swing and twist motors.

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, rotation_matrix};
use crate::constraints::parts::{
    AngleConstraintPart, PointConstraintPart, SwingTwistConstraintPart, SwingType,
};
use crate::constraints::point::local_point;
use crate::constraints::util::{quat_from_mat, swing_twist};
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, MotorSettings, MotorState,
    constraint_base, constraint_state, two_body_settings,
};
use crate::math::{Affine3A, Mat3A, Quat, RVec3, Vec3A, Vec4, to_rvec3};

#[derive(Clone, Debug, PartialEq)]
pub struct SwingTwistConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    pub position1: RVec3,
    /// Twist axis on body 1 (the constraint X axis).
    pub twist_axis1: Vec3A,
    /// Perpendicular to the twist axis: the plane the plane half cone angle is measured in (the
    /// constraint Z axis).
    pub plane_axis1: Vec3A,
    pub position2: RVec3,
    pub twist_axis2: Vec3A,
    pub plane_axis2: Vec3A,
    pub swing_type: SwingType,
    /// Half swing angle around the plane axis, towards the normal axis (radians).
    pub normal_half_cone_angle: f32,
    /// Half swing angle around the normal axis, in the plane (radians).
    pub plane_half_cone_angle: f32,
    /// Twist limits in [-pi, pi].
    pub twist_min_angle: f32,
    pub twist_max_angle: f32,
    /// Friction torque when the motors are off (N m).
    pub max_friction_torque: f32,
    pub swing_motor_settings: MotorSettings,
    pub twist_motor_settings: MotorSettings,
}

impl Default for SwingTwistConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            position1: RVec3::ZERO,
            twist_axis1: Vec3A::X,
            plane_axis1: Vec3A::Y,
            position2: RVec3::ZERO,
            twist_axis2: Vec3A::X,
            plane_axis2: Vec3A::Y,
            swing_type: SwingType::Cone,
            normal_half_cone_angle: 0.0,
            plane_half_cone_angle: 0.0,
            twist_min_angle: 0.0,
            twist_max_angle: 0.0,
            max_friction_torque: 0.0,
            swing_motor_settings: MotorSettings::default(),
            twist_motor_settings: MotorSettings::default(),
        }
    }
}

/// Removes the 3 translational degrees of freedom and limits swing and twist.
#[derive(Clone, Debug)]
pub struct SwingTwistConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    constraint_to_body1: Quat,
    constraint_to_body2: Quat,
    normal_half_cone_angle: f32,
    plane_half_cone_angle: f32,
    twist_min_angle: f32,
    twist_max_angle: f32,
    max_friction_torque: f32,
    swing_motor_settings: MotorSettings,
    twist_motor_settings: MotorSettings,
    swing_motor_state: MotorState,
    twist_motor_state: MotorState,
    target_angular_velocity: Vec3A,
    target_orientation: Quat,
    world_space_motor_axis: [Vec3A; 3],
    point_part: PointConstraintPart,
    swing_twist_part: SwingTwistConstraintPart,
    motor_part: [AngleConstraintPart; 3],
}

two_body_settings!(SwingTwistConstraintSettings, SwingTwistConstraint);

/// Rotation of a constraint frame given its twist (X) and plane (Z) axes.
fn frame(twist: Vec3A, plane: Vec3A) -> Quat {
    quat_from_mat(&Mat3A::from_cols(twist, plane.cross(twist), plane))
}

impl SwingTwistConstraint {
    pub fn new(s: &SwingTwistConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let mut c1 = frame(s.twist_axis1, s.plane_axis1);
        let mut c2 = frame(s.twist_axis2, s.plane_axis2);
        if s.space == ConstraintSpace::WorldSpace {
            c1 = body1.rotation().conjugate() * c1;
            c2 = body2.rotation().conjugate() * c2;
        }
        let mut swing_twist_part = SwingTwistConstraintPart::default();
        swing_twist_part.set_swing_type(s.swing_type);
        let mut c = Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: local_point(s.space, body1, s.position1),
            local_space_position2: local_point(s.space, body2, s.position2),
            constraint_to_body1: c1,
            constraint_to_body2: c2,
            normal_half_cone_angle: s.normal_half_cone_angle,
            plane_half_cone_angle: s.plane_half_cone_angle,
            twist_min_angle: s.twist_min_angle,
            twist_max_angle: s.twist_max_angle,
            max_friction_torque: s.max_friction_torque,
            swing_motor_settings: s.swing_motor_settings,
            twist_motor_settings: s.twist_motor_settings,
            swing_motor_state: MotorState::Off,
            twist_motor_state: MotorState::Off,
            target_angular_velocity: Vec3A::ZERO,
            target_orientation: Quat::IDENTITY,
            world_space_motor_axis: [Vec3A::ZERO; 3],
            point_part: PointConstraintPart::default(),
            swing_twist_part,
            motor_part: [AngleConstraintPart::default(); 3],
        };
        c.update_limits();
        c
    }

    fn update_limits(&mut self) {
        self.swing_twist_part.set_limits(
            self.twist_min_angle,
            self.twist_max_angle,
            -self.plane_half_cone_angle,
            self.plane_half_cone_angle,
            -self.normal_half_cone_angle,
            self.normal_half_cone_angle,
        );
    }

    pub fn local_space_position1(&self) -> Vec3A {
        self.local_space_position1
    }

    pub fn local_space_position2(&self) -> Vec3A {
        self.local_space_position2
    }

    /// Constraint frame in body 1 space.
    pub fn constraint_to_body1(&self) -> Quat {
        self.constraint_to_body1
    }

    pub fn constraint_to_body2(&self) -> Quat {
        self.constraint_to_body2
    }

    pub fn set_normal_half_cone_angle(&mut self, angle: f32) {
        self.normal_half_cone_angle = angle;
        self.update_limits();
    }

    pub fn normal_half_cone_angle(&self) -> f32 {
        self.normal_half_cone_angle
    }

    pub fn set_plane_half_cone_angle(&mut self, angle: f32) {
        self.plane_half_cone_angle = angle;
        self.update_limits();
    }

    pub fn plane_half_cone_angle(&self) -> f32 {
        self.plane_half_cone_angle
    }

    pub fn set_twist_min_angle(&mut self, angle: f32) {
        self.twist_min_angle = angle;
        self.update_limits();
    }

    pub fn twist_min_angle(&self) -> f32 {
        self.twist_min_angle
    }

    pub fn set_twist_max_angle(&mut self, angle: f32) {
        self.twist_max_angle = angle;
        self.update_limits();
    }

    pub fn twist_max_angle(&self) -> f32 {
        self.twist_max_angle
    }

    pub fn swing_motor_settings(&self) -> &MotorSettings {
        &self.swing_motor_settings
    }

    pub fn swing_motor_settings_mut(&mut self) -> &mut MotorSettings {
        &mut self.swing_motor_settings
    }

    pub fn twist_motor_settings(&self) -> &MotorSettings {
        &self.twist_motor_settings
    }

    pub fn twist_motor_settings_mut(&mut self) -> &mut MotorSettings {
        &mut self.twist_motor_settings
    }

    pub fn set_max_friction_torque(&mut self, torque: f32) {
        self.max_friction_torque = torque;
    }

    pub fn max_friction_torque(&self) -> f32 {
        self.max_friction_torque
    }

    pub fn set_swing_motor_state(&mut self, state: MotorState) {
        debug_assert!(state == MotorState::Off || self.swing_motor_settings.is_valid());
        if self.swing_motor_state != state {
            self.swing_motor_state = state;
            // Switching motors forgets their accumulated impulses.
            self.motor_part.iter_mut().for_each(|p| p.deactivate());
        }
    }

    pub fn swing_motor_state(&self) -> MotorState {
        self.swing_motor_state
    }

    pub fn set_twist_motor_state(&mut self, state: MotorState) {
        debug_assert!(state == MotorState::Off || self.twist_motor_settings.is_valid());
        if self.twist_motor_state != state {
            self.twist_motor_state = state;
            self.motor_part[0].deactivate();
        }
    }

    pub fn twist_motor_state(&self) -> MotorState {
        self.twist_motor_state
    }

    /// Target angular velocity of body 2 relative to body 1 in constraint space (X twist, Y and
    /// Z swing).
    pub fn set_target_angular_velocity_cs(&mut self, w: Vec3A) {
        self.target_angular_velocity = w;
    }

    pub fn target_angular_velocity_cs(&self) -> Vec3A {
        self.target_angular_velocity
    }

    /// Target angular velocity in body 2 space.
    pub fn set_target_angular_velocity_bs(&mut self, w: Vec3A) {
        self.target_angular_velocity = self.constraint_to_body2.conjugate() * w;
    }

    /// Target rotation of constraint frame 2 relative to frame 1, clamped to the limits.
    pub fn set_target_orientation_cs(&mut self, orientation: Quat) {
        let (mut swing, mut twist) = swing_twist(orientation);
        let clamped = self
            .swing_twist_part
            .clamp_swing_twist(&mut swing, &mut twist);
        self.target_orientation = if clamped != 0 {
            swing * twist
        } else {
            orientation
        };
    }

    pub fn target_orientation_cs(&self) -> Quat {
        self.target_orientation
    }

    /// Target rotation of body 2 relative to body 1.
    pub fn set_target_orientation_bs(&mut self, orientation: Quat) {
        self.set_target_orientation_cs(
            self.constraint_to_body1.conjugate() * orientation * self.constraint_to_body2,
        );
    }

    /// Current rotation of constraint frame 2 relative to frame 1.
    pub fn rotation_in_constraint_space(&self, b1: &Body, b2: &Body) -> Quat {
        rotation_in_constraint_space(b1, b2, self.constraint_to_body1, self.constraint_to_body2)
    }

    pub fn total_lambda_position(&self) -> Vec3A {
        self.point_part.total_lambda()
    }

    pub fn total_lambda_twist(&self) -> f32 {
        self.swing_twist_part.total_twist_lambda()
    }

    pub fn total_lambda_swing_y(&self) -> f32 {
        self.swing_twist_part.total_swing_y_lambda()
    }

    pub fn total_lambda_swing_z(&self) -> f32 {
        self.swing_twist_part.total_swing_z_lambda()
    }

    pub fn total_lambda_motor(&self) -> Vec3A {
        Vec3A::new(
            self.motor_part[0].total_lambda(),
            self.motor_part[1].total_lambda(),
            self.motor_part[2].total_lambda(),
        )
    }

    pub fn settings(&self) -> SwingTwistConstraintSettings {
        SwingTwistConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            position1: to_rvec3(self.local_space_position1),
            twist_axis1: self.constraint_to_body1 * Vec3A::X,
            plane_axis1: self.constraint_to_body1 * Vec3A::Z,
            position2: to_rvec3(self.local_space_position2),
            twist_axis2: self.constraint_to_body2 * Vec3A::X,
            plane_axis2: self.constraint_to_body2 * Vec3A::Z,
            swing_type: self.swing_twist_part.swing_type(),
            normal_half_cone_angle: self.normal_half_cone_angle,
            plane_half_cone_angle: self.plane_half_cone_angle,
            twist_min_angle: self.twist_min_angle,
            twist_max_angle: self.twist_max_angle,
            max_friction_torque: self.max_friction_torque,
            swing_motor_settings: self.swing_motor_settings,
            twist_motor_settings: self.twist_motor_settings,
        }
    }

    fn calculate_point_part(&mut self, b1: &Body, b2: &Body) {
        self.point_part.calculate_constraint_properties(
            b1,
            &rotation_matrix(b1),
            self.local_space_position1,
            b2,
            &rotation_matrix(b2),
            self.local_space_position2,
        );
    }

    /// Sets up one motor axis for a motor state; `error` is the rotation error around the axis.
    #[allow(clippy::too_many_arguments)]
    fn calculate_motor(
        part: &mut AngleConstraintPart,
        b1: &Body,
        b2: &Body,
        axis: Vec3A,
        state: MotorState,
        settings: &MotorSettings,
        friction: bool,
        target_velocity: f32,
        error: f32,
        dt: f32,
    ) {
        let spring = settings.spring_settings;
        match state {
            MotorState::Off if friction => part.calculate_constraint_properties(b1, b2, axis, 0.0),
            MotorState::Velocity => {
                part.calculate_constraint_properties(b1, b2, axis, -target_velocity)
            }
            MotorState::Position if spring.has_stiffness() => part
                .calculate_constraint_properties_with_settings_for_motor(
                    dt, b1, b2, axis, 0.0, error, &spring,
                ),
            MotorState::PositionAndVelocity if spring.has_stiffness_or_damping() => part
                .calculate_constraint_properties_with_settings_for_motor(
                    dt,
                    b1,
                    b2,
                    axis,
                    -target_velocity,
                    error,
                    &spring,
                ),
            _ => part.deactivate(),
        }
    }
}

/// Rotation of constraint frame 2 relative to frame 1.
fn rotation_in_constraint_space(b1: &Body, b2: &Body, c1: Quat, c2: Quat) -> Quat {
    (b1.rotation() * c1).conjugate() * (b2.rotation() * c2)
}

impl Constraint for SwingTwistConstraint {
    constraint_base!(SwingTwist);
    constraint_state!(
        point_part,
        swing_twist_part,
        motor_part,
        swing_motor_state,
        twist_motor_state,
        target_angular_velocity,
        target_orientation
    );

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        Affine3A::from_rotation_translation(
            self.constraint_to_body1,
            self.local_space_position1.into(),
        )
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        Affine3A::from_rotation_translation(
            self.constraint_to_body2,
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
        self.motor_part.iter_mut().for_each(|p| p.deactivate());
        self.swing_twist_part.deactivate();
        self.point_part.deactivate();
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, dt: f32) {
        self.calculate_point_part(b1, b2);
        let body1_to_world = b1.rotation() * self.constraint_to_body1;
        let body2_to_world = b2.rotation() * self.constraint_to_body2;
        let q = body1_to_world.conjugate() * body2_to_world;
        self.swing_twist_part
            .calculate_constraint_properties(b1, b2, q, body1_to_world);

        let friction = self.max_friction_torque > 0.0;
        if self.swing_motor_state == MotorState::Off
            && self.twist_motor_state == MotorState::Off
            && !friction
        {
            self.motor_part.iter_mut().for_each(|p| p.deactivate());
            return;
        }
        let ws_axis = Mat3A::from_quat(body2_to_world);
        self.world_space_motor_axis = [ws_axis.x_axis, ws_axis.y_axis, ws_axis.z_axis];
        let mut rotation_error = Vec3A::ZERO;
        if self.swing_motor_state.is_position() || self.twist_motor_state.is_position() {
            // The target closest to the current rotation (q and -q are the same rotation).
            let target = if Vec4::from(q).dot(Vec4::from(self.target_orientation)) > 0.0 {
                self.target_orientation
            } else {
                -self.target_orientation
            };
            let diff = q.conjugate() * target;
            rotation_error = -2.0 * Vec3A::new(diff.x, diff.y, diff.z);
        }
        let w = self.target_angular_velocity;
        let (swing_state, swing_settings) = (self.swing_motor_state, self.swing_motor_settings);
        for i in 1..3 {
            Self::calculate_motor(
                &mut self.motor_part[i],
                b1,
                b2,
                self.world_space_motor_axis[i],
                swing_state,
                &swing_settings,
                friction,
                w[i],
                rotation_error[i],
                dt,
            );
        }
        let (twist_state, twist_settings) = (self.twist_motor_state, self.twist_motor_settings);
        Self::calculate_motor(
            &mut self.motor_part[0],
            b1,
            b2,
            self.world_space_motor_axis[0],
            twist_state,
            &twist_settings,
            friction,
            w[0],
            rotation_error[0],
            dt,
        );
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        for p in &mut self.motor_part {
            p.warm_start(b1, b2, ratio);
        }
        self.swing_twist_part.warm_start(b1, b2, ratio);
        self.point_part.warm_start(b1, b2, ratio);
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
    ) -> bool {
        let mut impulse = false;
        let limits = |state: MotorState, settings: &MotorSettings, friction: f32| {
            if state == MotorState::Off {
                (-dt * friction, dt * friction)
            } else {
                (
                    dt * settings.min_torque_limit,
                    dt * settings.max_torque_limit,
                )
            }
        };
        if self.motor_part[0].is_active() {
            let (min, max) = limits(
                self.twist_motor_state,
                &self.twist_motor_settings,
                self.max_friction_torque,
            );
            impulse |= self.motor_part[0].solve_velocity_constraint(
                b1,
                b2,
                self.world_space_motor_axis[0],
                min,
                max,
            );
        }
        if self.motor_part[1].is_active() {
            debug_assert!(self.motor_part[2].is_active());
            let (min, max) = limits(
                self.swing_motor_state,
                &self.swing_motor_settings,
                self.max_friction_torque,
            );
            for i in 1..3 {
                impulse |= self.motor_part[i].solve_velocity_constraint(
                    b1,
                    b2,
                    self.world_space_motor_axis[i],
                    min,
                    max,
                );
            }
        }
        impulse |= self.swing_twist_part.solve_velocity_constraint(b1, b2);
        impulse |= self.point_part.solve_velocity_constraint(b1, b2);
        impulse
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
        baumgarte: f32,
    ) -> bool {
        let q = rotation_in_constraint_space(
            b1,
            b2,
            self.constraint_to_body1,
            self.constraint_to_body2,
        );
        let mut impulse = self.swing_twist_part.solve_position_constraint(
            b1,
            b2,
            q,
            self.constraint_to_body1,
            self.constraint_to_body2,
            baumgarte,
        );
        self.calculate_point_part(b1, b2);
        impulse |= self.point_part.solve_position_constraint(b1, b2, baumgarte);
        impulse
    }
}
