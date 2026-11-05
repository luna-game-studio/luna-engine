//! Six degrees of freedom joint: every translation and rotation axis is free, limited or fixed,
//! with translation limit springs, friction and a motor per axis.

use crate::body::{Body, BodyId};
use crate::constraints::body::{ConstraintBody, rotation_matrix, to_world_point};
use crate::constraints::parts::{
    AngleConstraintPart, AxisConstraintPart, PointConstraintPart, RotationEulerConstraintPart,
    SwingTwistConstraintPart, SwingType,
};
use crate::constraints::point::local_point;
use crate::constraints::util::{from_euler_angles, quat_from_mat, swing_twist, twist};
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, MotorSettings, MotorState,
    SpringSettings, constraint_base, constraint_state, two_body_settings,
};
use crate::math::{Affine3A, Mat3A, PI, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};

/// An axis of a six DOF constraint, in constraint space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SixDofAxis {
    TranslationX,
    TranslationY,
    TranslationZ,
    RotationX,
    RotationY,
    RotationZ,
}

impl SixDofAxis {
    pub const ALL: [Self; 6] = [
        Self::TranslationX,
        Self::TranslationY,
        Self::TranslationZ,
        Self::RotationX,
        Self::RotationY,
        Self::RotationZ,
    ];

    fn is_translation(self) -> bool {
        (self as usize) < 3
    }
}

const NUM_AXES: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct SixDofConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    /// Constraint frame on body 1: origin and X and Y axes.
    pub position1: RVec3,
    pub axis_x1: Vec3A,
    pub axis_y1: Vec3A,
    /// Constraint frame on body 2; the frames line up at zero translation and rotation.
    pub position2: RVec3,
    pub axis_x2: Vec3A,
    pub axis_y2: Vec3A,
    /// Friction force (N) or torque (N m) per axis when its motor is off.
    pub max_friction: [f32; NUM_AXES],
    /// Shape of the swing limit of the Y and Z rotation axes.
    pub swing_type: SwingType,
    /// Limits per axis; `-f32::MAX..f32::MAX` is free, min > max is fixed. Rotation X takes
    /// [-pi, pi]; with a cone swing Y and Z are symmetric and only the max is used.
    pub limit_min: [f32; NUM_AXES],
    pub limit_max: [f32; NUM_AXES],
    /// Makes the translation limits soft.
    pub limits_spring_settings: [SpringSettings; 3],
    pub motor_settings: [MotorSettings; NUM_AXES],
}

impl Default for SixDofConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            position1: RVec3::ZERO,
            axis_x1: Vec3A::X,
            axis_y1: Vec3A::Y,
            position2: RVec3::ZERO,
            axis_x2: Vec3A::X,
            axis_y2: Vec3A::Y,
            max_friction: [0.0; NUM_AXES],
            swing_type: SwingType::Cone,
            limit_min: [-f32::MAX; NUM_AXES],
            limit_max: [f32::MAX; NUM_AXES],
            limits_spring_settings: [SpringSettings::default(); 3],
            motor_settings: [MotorSettings::default(); NUM_AXES],
        }
    }
}

impl SixDofConstraintSettings {
    pub fn make_free_axis(&mut self, axis: SixDofAxis) {
        self.limit_min[axis as usize] = -f32::MAX;
        self.limit_max[axis as usize] = f32::MAX;
    }

    pub fn is_free_axis(&self, axis: SixDofAxis) -> bool {
        self.limit_min[axis as usize] == -f32::MAX && self.limit_max[axis as usize] == f32::MAX
    }

    pub fn make_fixed_axis(&mut self, axis: SixDofAxis) {
        self.limit_min[axis as usize] = f32::MAX;
        self.limit_max[axis as usize] = -f32::MAX;
    }

    pub fn is_fixed_axis(&self, axis: SixDofAxis) -> bool {
        self.limit_min[axis as usize] >= self.limit_max[axis as usize]
    }

    /// Limits an axis; min > max fixes it.
    pub fn set_limited_axis(&mut self, axis: SixDofAxis, min: f32, max: f32) {
        self.limit_min[axis as usize] = min;
        self.limit_max[axis as usize] = max;
    }
}

/// Removes any combination of the 6 degrees of freedom between two constraint frames. Fully
/// fixed translation uses a point part and fully fixed rotation a rotation part; otherwise every
/// translation axis has its own part and the rotation is limited by swing and twist.
#[derive(Clone, Debug)]
pub struct SixDofConstraint {
    base: ConstraintBase,
    local_space_position1: Vec3A,
    local_space_position2: Vec3A,
    constraint_to_body1: Quat,
    constraint_to_body2: Quat,
    /// Bit per axis (bit 0 = translation X).
    free_axis: u8,
    fixed_axis: u8,
    /// A translational friction or motor is active.
    translation_motor_active: bool,
    /// A rotational friction or motor is active.
    rotation_motor_active: bool,
    /// Bit per rotation axis with a position motor (bit 0 = rotation X).
    rotation_position_motor_active: u8,
    /// A translation limit spring has a frequency or stiffness.
    has_spring_limits: bool,
    limit_min: [f32; NUM_AXES],
    limit_max: [f32; NUM_AXES],
    limits_spring_settings: [SpringSettings; 3],
    motor_settings: [MotorSettings; NUM_AXES],
    max_friction: [f32; NUM_AXES],
    motor_state: [MotorState; NUM_AXES],
    target_velocity: Vec3A,
    target_angular_velocity: Vec3A,
    target_position: Vec3A,
    target_orientation: Quat,
    translation_axis: [Vec3A; 3],
    rotation_axis: [Vec3A; 3],
    displacement: [f32; 3],
    translation_parts: [AxisConstraintPart; 3],
    point_part: PointConstraintPart,
    swing_twist_part: SwingTwistConstraintPart,
    rotation_part: RotationEulerConstraintPart,
    motor_translation_parts: [AxisConstraintPart; 3],
    motor_rotation_parts: [AngleConstraintPart; 3],
}

two_body_settings!(SixDofConstraintSettings, SixDofConstraint);

/// The rotation of a frame given by its X and Y axes.
fn frame_rotation(x: Vec3A, y: Vec3A) -> Quat {
    quat_from_mat(&Mat3A::from_cols(x, y, x.cross(y)))
}

impl SixDofConstraint {
    pub fn new(s: &SixDofConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let mut swing_twist_part = SwingTwistConstraintPart::default();
        swing_twist_part.set_swing_type(s.swing_type);
        let mut to_body1 = frame_rotation(s.axis_x1, s.axis_y1);
        let mut to_body2 = frame_rotation(s.axis_x2, s.axis_y2);
        if s.space == ConstraintSpace::WorldSpace {
            to_body1 = body1.rotation().conjugate() * to_body1;
            to_body2 = body2.rotation().conjugate() * to_body2;
        }
        let mut c = Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_position1: local_point(s.space, body1, s.position1),
            local_space_position2: local_point(s.space, body2, s.position2),
            constraint_to_body1: to_body1,
            constraint_to_body2: to_body2,
            free_axis: 0,
            fixed_axis: 0,
            translation_motor_active: false,
            rotation_motor_active: false,
            rotation_position_motor_active: 0,
            has_spring_limits: false,
            limit_min: s.limit_min,
            limit_max: s.limit_max,
            limits_spring_settings: s.limits_spring_settings,
            motor_settings: s.motor_settings,
            max_friction: s.max_friction,
            motor_state: [MotorState::Off; NUM_AXES],
            target_velocity: Vec3A::ZERO,
            target_angular_velocity: Vec3A::ZERO,
            target_position: Vec3A::ZERO,
            target_orientation: Quat::IDENTITY,
            translation_axis: [Vec3A::ZERO; 3],
            rotation_axis: [Vec3A::ZERO; 3],
            displacement: [0.0; 3],
            translation_parts: Default::default(),
            point_part: PointConstraintPart::default(),
            swing_twist_part,
            rotation_part: RotationEulerConstraintPart::default(),
            motor_translation_parts: Default::default(),
            motor_rotation_parts: Default::default(),
        };
        c.update_translation_limits();
        c.update_rotation_limits();
        c.update_fixed_free_axis();
        c.cache_has_spring_limits();
        c.cache_translation_motor_active();
        c.cache_rotation_motor_active();
        c
    }

    fn update_translation_limits(&mut self) {
        for i in 0..3 {
            if self.limit_min[i] > self.limit_max[i] {
                self.limit_min[i] = 0.0;
                self.limit_max[i] = 0.0;
            }
        }
    }

    fn update_rotation_limits(&mut self) {
        let (y, z) = (
            SixDofAxis::RotationY as usize,
            SixDofAxis::RotationZ as usize,
        );
        if self.swing_twist_part.swing_type() == SwingType::Cone {
            // A cone is symmetric: only the max is used.
            self.limit_max[y] = self.limit_max[y].max(0.0);
            self.limit_max[z] = self.limit_max[z].max(0.0);
            self.limit_min[y] = -self.limit_max[y];
            self.limit_min[z] = -self.limit_max[z];
        }
        for i in 3..6 {
            self.limit_min[i] = self.limit_min[i].clamp(-PI, PI);
            self.limit_max[i] = self.limit_max[i].clamp(-PI, PI);
            if self.limit_min[i] > self.limit_max[i] {
                self.limit_min[i] = 0.0;
                self.limit_max[i] = 0.0;
            }
        }
        let (min, max) = (self.limit_min, self.limit_max);
        self.swing_twist_part
            .set_limits(min[3], max[3], min[4], max[4], min[5], max[5]);
    }

    fn update_fixed_free_axis(&mut self) {
        let (old_free, old_fixed) = (self.free_axis, self.fixed_axis);
        self.free_axis = 0;
        self.fixed_axis = 0;
        for a in 0..NUM_AXES {
            let limit = if a >= 3 { PI } else { f32::MAX };
            if self.limit_min[a] >= self.limit_max[a] {
                self.fixed_axis |= 1 << a;
            } else if self.limit_min[a] <= -limit && self.limit_max[a] >= limit {
                self.free_axis |= 1 << a;
            }
        }
        // Other parts are in use now, so the old impulses no longer apply.
        if old_free != self.free_axis || old_fixed != self.fixed_axis {
            self.reset_warm_start();
        }
    }

    fn cache_translation_motor_active(&mut self) {
        self.translation_motor_active = (0..3).any(|i| {
            self.motor_state[i] != MotorState::Off || self.has_friction(SixDofAxis::ALL[i])
        });
    }

    fn cache_rotation_motor_active(&mut self) {
        self.rotation_motor_active = (3..6).any(|i| {
            self.motor_state[i] != MotorState::Off || self.has_friction(SixDofAxis::ALL[i])
        });
    }

    fn cache_rotation_position_motor_active(&mut self) {
        self.rotation_position_motor_active = (0..3)
            .filter(|&i| self.motor_state[3 + i].is_position())
            .fold(0, |m, i| m | (1 << i));
    }

    fn cache_has_spring_limits(&mut self) {
        self.has_spring_limits = self
            .limits_spring_settings
            .iter()
            .any(|s| s.frequency_or_stiffness > 0.0);
    }

    fn is_translation_constrained(&self) -> bool {
        self.free_axis & 0b111 != 0b111
    }

    fn is_translation_fully_constrained(&self) -> bool {
        self.fixed_axis & 0b111 == 0b111 && !self.has_spring_limits
    }

    fn is_rotation_constrained(&self) -> bool {
        self.free_axis & 0b111000 != 0b111000
    }

    fn is_rotation_fully_constrained(&self) -> bool {
        self.fixed_axis & 0b111000 == 0b111000
    }

    fn has_friction(&self, axis: SixDofAxis) -> bool {
        !self.is_fixed_axis(axis) && self.max_friction[axis as usize] > 0.0
    }

    pub fn is_fixed_axis(&self, axis: SixDofAxis) -> bool {
        self.fixed_axis & (1 << axis as u8) != 0
    }

    pub fn is_free_axis(&self, axis: SixDofAxis) -> bool {
        self.free_axis & (1 << axis as u8) != 0
    }

    /// Sets the translation limits per constraint axis (min > max fixes an axis).
    pub fn set_translation_limits(&mut self, min: Vec3A, max: Vec3A) {
        self.limit_min[..3].copy_from_slice(&min.to_array());
        self.limit_max[..3].copy_from_slice(&max.to_array());
        self.update_translation_limits();
        self.update_fixed_free_axis();
    }

    /// Sets the rotation limits per constraint axis (radians).
    pub fn set_rotation_limits(&mut self, min: Vec3A, max: Vec3A) {
        self.limit_min[3..].copy_from_slice(&min.to_array());
        self.limit_max[3..].copy_from_slice(&max.to_array());
        self.update_rotation_limits();
        self.update_fixed_free_axis();
    }

    pub fn limits_min(&self, axis: SixDofAxis) -> f32 {
        self.limit_min[axis as usize]
    }

    pub fn limits_max(&self, axis: SixDofAxis) -> f32 {
        self.limit_max[axis as usize]
    }

    pub fn translation_limits_min(&self) -> Vec3A {
        Vec3A::from_slice(&self.limit_min[..3])
    }

    pub fn translation_limits_max(&self) -> Vec3A {
        Vec3A::from_slice(&self.limit_max[..3])
    }

    pub fn rotation_limits_min(&self) -> Vec3A {
        Vec3A::from_slice(&self.limit_min[3..])
    }

    pub fn rotation_limits_max(&self) -> Vec3A {
        Vec3A::from_slice(&self.limit_max[3..])
    }

    /// Limit spring of a translation axis.
    pub fn limits_spring_settings(&self, axis: SixDofAxis) -> &SpringSettings {
        debug_assert!(axis.is_translation());
        &self.limits_spring_settings[axis as usize]
    }

    pub fn set_limits_spring_settings(&mut self, axis: SixDofAxis, s: SpringSettings) {
        debug_assert!(axis.is_translation());
        self.limits_spring_settings[axis as usize] = s;
        self.cache_has_spring_limits();
    }

    pub fn set_max_friction(&mut self, axis: SixDofAxis, friction: f32) {
        self.max_friction[axis as usize] = friction;
        if axis.is_translation() {
            self.cache_translation_motor_active();
        } else {
            self.cache_rotation_motor_active();
        }
    }

    pub fn max_friction(&self, axis: SixDofAxis) -> f32 {
        self.max_friction[axis as usize]
    }

    /// Rotation of body 2's constraint frame relative to body 1's.
    pub fn rotation_in_constraint_space(&self, b1: &Body, b2: &Body) -> Quat {
        (b1.rotation() * self.constraint_to_body1).conjugate()
            * b2.rotation()
            * self.constraint_to_body2
    }

    pub fn motor_settings(&self, axis: SixDofAxis) -> &MotorSettings {
        &self.motor_settings[axis as usize]
    }

    pub fn motor_settings_mut(&mut self, axis: SixDofAxis) -> &mut MotorSettings {
        &mut self.motor_settings[axis as usize]
    }

    pub fn set_motor_state(&mut self, axis: SixDofAxis, state: MotorState) {
        let a = axis as usize;
        debug_assert!(state == MotorState::Off || self.motor_settings[a].is_valid());
        if self.motor_state[a] == state {
            return;
        }
        self.motor_state[a] = state;
        if axis.is_translation() {
            self.motor_translation_parts[a].deactivate();
            self.cache_translation_motor_active();
        } else {
            self.motor_rotation_parts[a - 3].deactivate();
            self.cache_rotation_motor_active();
            self.cache_rotation_position_motor_active();
        }
    }

    pub fn motor_state(&self, axis: SixDofAxis) -> MotorState {
        self.motor_state[axis as usize]
    }

    /// Target velocity of the translation motors, in body 1's constraint space (m/s).
    pub fn set_target_velocity_cs(&mut self, v: Vec3A) {
        self.target_velocity = v;
    }

    pub fn target_velocity_cs(&self) -> Vec3A {
        self.target_velocity
    }

    /// Target angular velocity of the rotation motors, in body 2's constraint space (rad/s).
    pub fn set_target_angular_velocity_cs(&mut self, w: Vec3A) {
        self.target_angular_velocity = w;
    }

    pub fn target_angular_velocity_cs(&self) -> Vec3A {
        self.target_angular_velocity
    }

    /// Target position of the translation motors, in body 1's constraint space.
    pub fn set_target_position_cs(&mut self, p: Vec3A) {
        self.target_position = p;
    }

    pub fn target_position_cs(&self) -> Vec3A {
        self.target_position
    }

    /// Target rotation of body 2's constraint frame relative to body 1's, clamped to the limits.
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

    /// Target rotation of body 2 relative to body 1 (in body 1 space).
    pub fn set_target_orientation_bs(&mut self, orientation: Quat) {
        self.set_target_orientation_cs(
            self.constraint_to_body1.conjugate() * orientation * self.constraint_to_body2,
        );
    }

    pub fn total_lambda_position(&self) -> Vec3A {
        if self.is_translation_fully_constrained() {
            self.point_part.total_lambda()
        } else {
            Vec3A::from_array(self.translation_parts.map(|p| p.total_lambda()))
        }
    }

    pub fn total_lambda_rotation(&self) -> Vec3A {
        if self.is_rotation_fully_constrained() {
            self.rotation_part.total_lambda()
        } else {
            let p = &self.swing_twist_part;
            Vec3A::new(
                p.total_twist_lambda(),
                p.total_swing_y_lambda(),
                p.total_swing_z_lambda(),
            )
        }
    }

    pub fn total_lambda_motor_translation(&self) -> Vec3A {
        Vec3A::from_array(self.motor_translation_parts.map(|p| p.total_lambda()))
    }

    pub fn total_lambda_motor_rotation(&self) -> Vec3A {
        Vec3A::from_array(self.motor_rotation_parts.map(|p| p.total_lambda()))
    }

    pub fn settings(&self) -> SixDofConstraintSettings {
        SixDofConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            position1: to_rvec3(self.local_space_position1),
            axis_x1: self.constraint_to_body1 * Vec3A::X,
            axis_y1: self.constraint_to_body1 * Vec3A::Y,
            position2: to_rvec3(self.local_space_position2),
            axis_x2: self.constraint_to_body2 * Vec3A::X,
            axis_y2: self.constraint_to_body2 * Vec3A::Y,
            max_friction: self.max_friction,
            swing_type: self.swing_twist_part.swing_type(),
            limit_min: self.limit_min,
            limit_max: self.limit_max,
            limits_spring_settings: self.limits_spring_settings,
            motor_settings: self.motor_settings,
        }
    }

    /// How far displacement `d` along a translation axis is past its limit, or `None` when the
    /// axis is free or inside its range. A fixed axis is held at its min.
    fn limit_error(&self, axis: SixDofAxis, d: f32) -> Option<f32> {
        let (min, max) = (self.limit_min[axis as usize], self.limit_max[axis as usize]);
        if self.is_fixed_axis(axis) || (!self.is_free_axis(axis) && d <= min) {
            Some(d - min)
        } else if !self.is_free_axis(axis) && d >= max {
            Some(d - max)
        } else {
            None
        }
    }

    /// (r1 + u, r2, u) for the attachment points as the bodies are now.
    fn position_constraint_properties(&self, b1: &Body, b2: &Body) -> (Vec3A, Vec3A, Vec3A) {
        let p1 = to_world_point(b1, self.local_space_position1);
        let p2 = to_world_point(b2, self.local_space_position2);
        (
            to_vec3a(p2 - b1.center_of_mass_position()),
            to_vec3a(p2 - b2.center_of_mass_position()),
            to_vec3a(p2 - p1),
        )
    }

    fn setup_translation(&mut self, b1: &Body, b2: &Body, dt: f32) {
        let (r1_plus_u, r2, u) = self.position_constraint_properties(b1, b2);
        for i in 0..3 {
            let axis = SixDofAxis::ALL[i];
            let translation_axis = self.translation_axis[i];
            let d = translation_axis.dot(u);
            self.displacement[i] = d;
            match self.limit_error(axis, d) {
                Some(c) => self.translation_parts[i]
                    .calculate_constraint_properties_with_settings_for_limit(
                        dt,
                        b1,
                        r1_plus_u,
                        b2,
                        r2,
                        translation_axis,
                        0.0,
                        c,
                        &self.limits_spring_settings[i],
                    ),
                None => self.translation_parts[i].deactivate(),
            }

            let spring = self.motor_settings[i].spring_settings;
            let has_friction = self.has_friction(axis);
            let part = &mut self.motor_translation_parts[i];
            let error = d - self.target_position[i];
            match self.motor_state[i] {
                MotorState::Off => {
                    if has_friction {
                        part.calculate_constraint_properties(
                            b1,
                            r1_plus_u,
                            b2,
                            r2,
                            translation_axis,
                            0.0,
                        );
                    } else {
                        part.deactivate();
                    }
                }
                MotorState::Velocity => part.calculate_constraint_properties(
                    b1,
                    r1_plus_u,
                    b2,
                    r2,
                    translation_axis,
                    -self.target_velocity[i],
                ),
                MotorState::Position => {
                    if spring.has_stiffness() {
                        part.calculate_constraint_properties_with_settings_for_motor(
                            dt,
                            b1,
                            r1_plus_u,
                            b2,
                            r2,
                            translation_axis,
                            0.0,
                            error,
                            &spring,
                        );
                    } else {
                        part.deactivate();
                    }
                }
                MotorState::PositionAndVelocity => {
                    if spring.has_stiffness_or_damping() {
                        part.calculate_constraint_properties_with_settings_for_motor(
                            dt,
                            b1,
                            r1_plus_u,
                            b2,
                            r2,
                            translation_axis,
                            -self.target_velocity[i],
                            error,
                            &spring,
                        );
                    } else {
                        part.deactivate();
                    }
                }
            }
        }
    }

    fn setup_rotation_motors(
        &mut self,
        b1: &Body,
        b2: &Body,
        dt: f32,
        q: Quat,
        body2_to_world: Quat,
    ) {
        let ws_axis = Mat3A::from_quat(body2_to_world);
        self.rotation_axis = [ws_axis.x_axis, ws_axis.y_axis, ws_axis.z_axis];
        let target = if q.dot(self.target_orientation) > 0.0 {
            self.target_orientation
        } else {
            -self.target_orientation
        };
        let diff = q.conjugate() * target;
        // Only the axes with a position motor are driven to the target.
        let projected = match self.rotation_position_motor_active {
            0b001 => twist(diff, Vec3A::X),
            0b010 => twist(diff, Vec3A::Y),
            0b100 => twist(diff, Vec3A::Z),
            0b011 => diff * twist(diff, Vec3A::Z).conjugate(),
            0b101 => diff * twist(diff, Vec3A::Y).conjugate(),
            0b110 => diff * twist(diff, Vec3A::X).conjugate(),
            _ => diff,
        };
        let rotation_error = -2.0 * Vec3A::new(projected.x, projected.y, projected.z);
        for i in 0..3 {
            let a = 3 + i;
            let rotation_axis = self.rotation_axis[i];
            let spring = self.motor_settings[a].spring_settings;
            let has_friction = self.has_friction(SixDofAxis::ALL[a]);
            let part = &mut self.motor_rotation_parts[i];
            match self.motor_state[a] {
                MotorState::Off => {
                    if has_friction {
                        part.calculate_constraint_properties(b1, b2, rotation_axis, 0.0);
                    } else {
                        part.deactivate();
                    }
                }
                MotorState::Velocity => part.calculate_constraint_properties(
                    b1,
                    b2,
                    rotation_axis,
                    -self.target_angular_velocity[i],
                ),
                MotorState::Position => {
                    if spring.has_stiffness() {
                        part.calculate_constraint_properties_with_settings_for_motor(
                            dt,
                            b1,
                            b2,
                            rotation_axis,
                            0.0,
                            rotation_error[i],
                            &spring,
                        );
                    } else {
                        part.deactivate();
                    }
                }
                MotorState::PositionAndVelocity => {
                    if spring.has_stiffness_or_damping() {
                        part.calculate_constraint_properties_with_settings_for_motor(
                            dt,
                            b1,
                            b2,
                            rotation_axis,
                            -self.target_angular_velocity[i],
                            rotation_error[i],
                            &spring,
                        );
                    } else {
                        part.deactivate();
                    }
                }
            }
        }
    }

    /// Lambda range of a velocity motor or friction on `axis`.
    fn motor_lambda_range(&self, axis: usize, dt: f32) -> (f32, f32) {
        let m = &self.motor_settings[axis];
        match (self.motor_state[axis], axis < 3) {
            (MotorState::Off, _) => {
                let max = self.max_friction[axis] * dt;
                (-max, max)
            }
            (_, true) => (dt * m.min_force_limit, dt * m.max_force_limit),
            (_, false) => (dt * m.min_torque_limit, dt * m.max_torque_limit),
        }
    }
}

impl Constraint for SixDofConstraint {
    constraint_base!(SixDof);
    constraint_state!(
        translation_parts,
        point_part,
        swing_twist_part,
        rotation_part,
        motor_translation_parts,
        motor_rotation_parts,
        motor_state,
        target_velocity,
        target_angular_velocity,
        target_position,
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
        self.motor_translation_parts
            .iter_mut()
            .for_each(|p| p.deactivate());
        self.motor_rotation_parts
            .iter_mut()
            .for_each(|p| p.deactivate());
        self.rotation_part.deactivate();
        self.swing_twist_part.deactivate();
        self.point_part.deactivate();
        self.translation_parts
            .iter_mut()
            .for_each(|p| p.deactivate());
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, dt: f32) {
        let (rotation1, rotation2) = (b1.rotation(), b2.rotation());
        let body1_to_world = rotation1 * self.constraint_to_body1;
        let axes = Mat3A::from_quat(body1_to_world);
        self.translation_axis = [axes.x_axis, axes.y_axis, axes.z_axis];

        if self.is_translation_fully_constrained() {
            self.point_part.calculate_constraint_properties(
                b1,
                &rotation_matrix(b1),
                self.local_space_position1,
                b2,
                &rotation_matrix(b2),
                self.local_space_position2,
            );
        } else if self.is_translation_constrained() || self.translation_motor_active {
            self.setup_translation(b1, b2, dt);
        }

        if self.is_rotation_fully_constrained() {
            self.rotation_part.calculate_constraint_properties(
                b1,
                &rotation_matrix(b1),
                b2,
                &rotation_matrix(b2),
            );
        } else if self.is_rotation_constrained() || self.rotation_motor_active {
            let body2_to_world = rotation2 * self.constraint_to_body2;
            let q = body1_to_world.conjugate() * body2_to_world;
            if self.is_rotation_constrained() {
                self.swing_twist_part
                    .calculate_constraint_properties(b1, b2, q, body1_to_world);
            } else {
                self.swing_twist_part.deactivate();
            }
            if self.rotation_motor_active {
                self.setup_rotation_motors(b1, b2, dt, q, body2_to_world);
            }
        }
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        // Motors first, so the other parts can correct for them.
        if self.translation_motor_active {
            for i in 0..3 {
                if self.motor_translation_parts[i].is_active() {
                    self.motor_translation_parts[i].warm_start(
                        b1,
                        b2,
                        self.translation_axis[i],
                        ratio,
                    );
                }
            }
        }
        if self.rotation_motor_active {
            for p in &mut self.motor_rotation_parts {
                if p.is_active() {
                    p.warm_start(b1, b2, ratio);
                }
            }
        }
        if self.is_rotation_fully_constrained() {
            self.rotation_part.warm_start(b1, b2, ratio);
        } else if self.is_rotation_constrained() {
            self.swing_twist_part.warm_start(b1, b2, ratio);
        }
        if self.is_translation_fully_constrained() {
            self.point_part.warm_start(b1, b2, ratio);
        } else if self.is_translation_constrained() {
            for i in 0..3 {
                if self.translation_parts[i].is_active() {
                    self.translation_parts[i].warm_start(b1, b2, self.translation_axis[i], ratio);
                }
            }
        }
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
    ) -> bool {
        let mut impulse = false;
        if self.translation_motor_active {
            for i in 0..3 {
                if self.motor_translation_parts[i].is_active() {
                    let (min, max) = self.motor_lambda_range(i, dt);
                    impulse |= self.motor_translation_parts[i].solve_velocity_constraint(
                        b1,
                        b2,
                        self.translation_axis[i],
                        min,
                        max,
                    );
                }
            }
        }
        if self.rotation_motor_active {
            for i in 0..3 {
                if self.motor_rotation_parts[i].is_active() {
                    let (min, max) = self.motor_lambda_range(3 + i, dt);
                    impulse |= self.motor_rotation_parts[i].solve_velocity_constraint(
                        b1,
                        b2,
                        self.rotation_axis[i],
                        min,
                        max,
                    );
                }
            }
        }
        if self.is_rotation_fully_constrained() {
            impulse |= self.rotation_part.solve_velocity_constraint(b1, b2);
        } else if self.is_rotation_constrained() {
            impulse |= self.swing_twist_part.solve_velocity_constraint(b1, b2);
        }
        if self.is_translation_fully_constrained() {
            impulse |= self.point_part.solve_velocity_constraint(b1, b2);
        } else if self.is_translation_constrained() {
            for i in 0..3 {
                if !self.translation_parts[i].is_active() {
                    continue;
                }
                // A limited axis only pushes away from the limit it is at.
                let (mut min, mut max) = (-f32::MAX, f32::MAX);
                if !self.is_fixed_axis(SixDofAxis::ALL[i]) {
                    debug_assert!(!self.is_free_axis(SixDofAxis::ALL[i]));
                    if self.displacement[i] <= self.limit_min[i] {
                        min = 0.0;
                    } else if self.displacement[i] >= self.limit_max[i] {
                        max = 0.0;
                    }
                }
                impulse |= self.translation_parts[i].solve_velocity_constraint(
                    b1,
                    b2,
                    self.translation_axis[i],
                    min,
                    max,
                );
            }
        }
        impulse
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
        baumgarte: f32,
    ) -> bool {
        let mut impulse = false;
        if self.is_rotation_fully_constrained() {
            // A fixed rotation axis can be fixed at an angle other than 0.
            let constraint_to_body1 =
                self.constraint_to_body1 * from_euler_angles(self.rotation_limits_min());
            let inv_initial_orientation =
                self.constraint_to_body2 * constraint_to_body1.conjugate();
            let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
            self.rotation_part
                .calculate_constraint_properties(b1, &r1, b2, &r2);
            impulse |= self.rotation_part.solve_position_constraint(
                b1,
                b2,
                inv_initial_orientation,
                baumgarte,
            );
        } else if self.is_rotation_constrained() {
            let q = self.rotation_in_constraint_space(b1, b2);
            impulse |= self.swing_twist_part.solve_position_constraint(
                b1,
                b2,
                q,
                self.constraint_to_body1,
                self.constraint_to_body2,
                baumgarte,
            );
        }

        if self.is_translation_fully_constrained() {
            // A fixed translation axis can be fixed at an offset other than 0.
            let local_space_position1 = self.local_space_position1
                + self.constraint_to_body1 * self.translation_limits_min();
            let (r1, r2) = (rotation_matrix(b1), rotation_matrix(b2));
            self.point_part.calculate_constraint_properties(
                b1,
                &r1,
                local_space_position1,
                b2,
                &r2,
                self.local_space_position2,
            );
            impulse |= self.point_part.solve_position_constraint(b1, b2, baumgarte);
        } else if self.is_translation_constrained() {
            for i in 0..3 {
                // Soft limits need no position correction.
                if self.limits_spring_settings[i].frequency_or_stiffness > 0.0 {
                    continue;
                }
                let (r1_plus_u, r2, u) = self.position_constraint_properties(b1, b2);
                let translation_axis = (b1.rotation() * self.constraint_to_body1) * Vec3A::AXES[i];
                let axis = SixDofAxis::ALL[i];
                let d = u.dot(translation_axis);
                let error = self.limit_error(axis, d).unwrap_or(0.0);
                if error != 0.0 {
                    self.translation_parts[i].calculate_constraint_properties(
                        b1,
                        r1_plus_u,
                        b2,
                        r2,
                        translation_axis,
                        0.0,
                    );
                    impulse |= self.translation_parts[i].solve_position_constraint(
                        b1,
                        b2,
                        translation_axis,
                        error,
                        baumgarte,
                    );
                }
            }
        }
        impulse
    }
}
