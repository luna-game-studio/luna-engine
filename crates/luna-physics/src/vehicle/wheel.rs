//! Wheels: their settings, their contact with the ground and the constraint parts that push
//! the vehicle along.

use crate::body::BodyId;
use crate::constraints::parts::AxisConstraintPart;
use crate::constraints::{ConstraintBody, OtherBodies, SpringMode, SpringSettings};
use crate::math::{RVec3, Real, Vec3A};
use crate::shape::SubShapeId;
use crate::vehicle::LinearCurve;
use crate::vehicle::state::{StateValue, read_into};

/// Settings every wheel has, in the space of the vehicle body.
#[derive(Clone, Debug, PartialEq)]
pub struct WheelSettings {
    /// Where the suspension attaches to the body.
    pub position: Vec3A,
    /// Where the suspension and tire forces act when `enable_suspension_force_point` is set.
    pub suspension_force_point: Vec3A,
    /// Direction of the suspension, pointing down.
    pub suspension_direction: Vec3A,
    /// Axis the wheel steers around, pointing up.
    pub steering_axis: Vec3A,
    /// Up of the wheel when not steering (camber).
    pub wheel_up: Vec3A,
    /// Forward of the wheel when not steering (toe); need not be perpendicular to `wheel_up`.
    pub wheel_forward: Vec3A,
    /// Suspension length when fully raised (m).
    pub suspension_min_length: f32,
    /// Suspension length when fully dropped (m).
    pub suspension_max_length: f32,
    /// The spring's natural length is `suspension_max_length + suspension_preload_length`.
    pub suspension_preload_length: f32,
    pub suspension_spring: SpringSettings,
    pub radius: f32,
    pub width: f32,
    /// Applies the forces at `suspension_force_point` instead of the contact point: more
    /// stable, less accurate against dynamic ground.
    pub enable_suspension_force_point: bool,
}

impl Default for WheelSettings {
    fn default() -> Self {
        Self {
            position: Vec3A::ZERO,
            suspension_force_point: Vec3A::ZERO,
            suspension_direction: Vec3A::NEG_Y,
            steering_axis: Vec3A::Y,
            wheel_up: Vec3A::Y,
            wheel_forward: Vec3A::Z,
            suspension_min_length: 0.3,
            suspension_max_length: 0.5,
            suspension_preload_length: 0.0,
            suspension_spring: SpringSettings::new(SpringMode::FrequencyAndDamping, 1.5, 0.5),
            radius: 0.3,
            width: 0.1,
            enable_suspension_force_point: false,
        }
    }
}

/// A wheel of a [`WheeledVehicleController`](crate::vehicle::WheeledVehicleController).
#[derive(Clone, Debug, PartialEq)]
pub struct WheelSettingsWv {
    pub base: WheelSettings,
    /// Moment of inertia (kg m²); 0.9 is a 20 kg wheel of radius 0.3 m.
    pub inertia: f32,
    /// `dω/dt = -c ω`.
    pub angular_damping: f32,
    /// How far the wheel can steer (rad).
    pub max_steer_angle: f32,
    /// Friction in the forward direction (y) by slip ratio (x): `(ω r - v) / |v|`.
    pub longitudinal_friction: LinearCurve,
    /// Friction sideways (y) by slip angle in degrees (x).
    pub lateral_friction: LinearCurve,
    pub max_brake_torque: f32,
    pub max_hand_brake_torque: f32,
}

impl Default for WheelSettingsWv {
    fn default() -> Self {
        Self {
            base: WheelSettings::default(),
            inertia: 0.9,
            angular_damping: 0.2,
            max_steer_angle: 70.0f32.to_radians(),
            longitudinal_friction: LinearCurve::new(&[(0.0, 0.0), (0.06, 1.2), (0.2, 1.0)]),
            lateral_friction: LinearCurve::new(&[(0.0, 0.0), (3.0, 1.2), (20.0, 1.0)]),
            max_brake_torque: 1500.0,
            max_hand_brake_torque: 4000.0,
        }
    }
}

/// A wheel of a [`TrackedVehicleController`](crate::vehicle::TrackedVehicleController).
#[derive(Clone, Debug, PartialEq)]
pub struct WheelSettingsTv {
    pub base: WheelSettings,
    /// Friction of the track in its forward direction.
    pub longitudinal_friction: f32,
    /// Friction of the track sideways.
    pub lateral_friction: f32,
}

impl Default for WheelSettingsTv {
    fn default() -> Self {
        Self {
            base: WheelSettings::default(),
            longitudinal_friction: 4.0,
            lateral_friction: 2.0,
        }
    }
}

/// The settings of a wheel, for the kind of controller that drives it.
#[derive(Clone, Debug, PartialEq)]
pub enum WheelSettingsKind {
    /// Only the common settings (for custom controllers).
    Base(WheelSettings),
    Wheeled(WheelSettingsWv),
    Tracked(WheelSettingsTv),
}

impl WheelSettingsKind {
    pub fn base(&self) -> &WheelSettings {
        match self {
            Self::Base(s) => s,
            Self::Wheeled(s) => &s.base,
            Self::Tracked(s) => &s.base,
        }
    }
}

impl From<WheelSettings> for WheelSettingsKind {
    fn from(s: WheelSettings) -> Self {
        Self::Base(s)
    }
}

impl From<WheelSettingsWv> for WheelSettingsKind {
    fn from(s: WheelSettingsWv) -> Self {
        Self::Wheeled(s)
    }
}

impl From<WheelSettingsTv> for WheelSettingsKind {
    fn from(s: WheelSettingsTv) -> Self {
        Self::Tracked(s)
    }
}

/// The state of a wheel: rotation, steering, ground contact and suspension.
#[derive(Clone, Debug)]
pub struct Wheel {
    settings: WheelSettingsKind,
    pub(crate) contact_body_id: BodyId,
    pub(crate) contact_sub_shape_id: SubShapeId,
    pub(crate) suspension_length: f32,
    pub(crate) contact_position: RVec3,
    pub(crate) contact_point_velocity: Vec3A,
    pub(crate) contact_normal: Vec3A,
    pub(crate) contact_longitudinal: Vec3A,
    pub(crate) contact_lateral: Vec3A,
    /// `contact_normal · (suspension origin + suspension length * direction)` at the contact.
    pub(crate) axle_plane_constant: Real,
    pub(crate) anti_roll_bar_impulse: f32,
    steer_angle: f32,
    angular_velocity: f32,
    angle: f32,
    pub(crate) suspension_part: AxisConstraintPart,
    pub(crate) suspension_max_up_part: AxisConstraintPart,
    pub(crate) longitudinal_part: AxisConstraintPart,
    pub(crate) lateral_part: AxisConstraintPart,
    /// Wheeled: ground speed difference relative to the ground speed. Tracked: unused.
    pub longitudinal_slip: f32,
    /// Wheeled: angle between the ground velocity and the tire (rad). Tracked: unused.
    pub lateral_slip: f32,
    /// Tire (or track) friction combined with the ground's, forward.
    pub combined_longitudinal_friction: f32,
    /// Tire (or track) friction combined with the ground's, sideways.
    pub combined_lateral_friction: f32,
    /// Impulse the brakes can apply to the ground this step (excluding friction).
    pub brake_impulse: f32,
    /// Tracked: the track this wheel runs in.
    pub track_index: Option<usize>,
}

impl Wheel {
    pub fn new(settings: WheelSettingsKind) -> Self {
        let s = settings.base();
        debug_assert!(s.suspension_direction.is_normalized());
        debug_assert!(s.steering_axis.is_normalized());
        debug_assert!(s.wheel_forward.is_normalized());
        debug_assert!(s.wheel_up.is_normalized());
        debug_assert!(s.suspension_min_length >= 0.0);
        debug_assert!(s.suspension_max_length >= s.suspension_min_length);
        debug_assert!(s.suspension_preload_length >= 0.0);
        debug_assert!(s.suspension_spring.frequency_or_stiffness > 0.0);
        debug_assert!(s.suspension_spring.damping >= 0.0);
        debug_assert!(s.radius > 0.0);
        debug_assert!(s.width >= 0.0);
        let suspension_length = s.suspension_max_length;
        Self {
            settings,
            contact_body_id: BodyId::INVALID,
            contact_sub_shape_id: SubShapeId::EMPTY,
            suspension_length,
            contact_position: RVec3::ZERO,
            contact_point_velocity: Vec3A::ZERO,
            contact_normal: Vec3A::ZERO,
            contact_longitudinal: Vec3A::ZERO,
            contact_lateral: Vec3A::ZERO,
            axle_plane_constant: 0.0,
            anti_roll_bar_impulse: 0.0,
            steer_angle: 0.0,
            angular_velocity: 0.0,
            angle: 0.0,
            suspension_part: AxisConstraintPart::default(),
            suspension_max_up_part: AxisConstraintPart::default(),
            longitudinal_part: AxisConstraintPart::default(),
            lateral_part: AxisConstraintPart::default(),
            longitudinal_slip: 0.0,
            lateral_slip: 0.0,
            combined_longitudinal_friction: 0.0,
            combined_lateral_friction: 0.0,
            brake_impulse: 0.0,
            track_index: None,
        }
    }

    pub fn settings(&self) -> &WheelSettings {
        self.settings.base()
    }

    pub fn settings_kind(&self) -> &WheelSettingsKind {
        &self.settings
    }

    /// The settings of a wheel of a wheeled vehicle or motorcycle.
    pub fn settings_wv(&self) -> &WheelSettingsWv {
        match &self.settings {
            WheelSettingsKind::Wheeled(s) => s,
            _ => panic!("not a wheel of a wheeled vehicle"),
        }
    }

    /// The settings of a wheel of a tracked vehicle.
    pub fn settings_tv(&self) -> &WheelSettingsTv {
        match &self.settings {
            WheelSettingsKind::Tracked(s) => s,
            _ => panic!("not a wheel of a tracked vehicle"),
        }
    }

    /// Positive when the wheel turns so that the vehicle moves forward (rad/s).
    pub fn angular_velocity(&self) -> f32 {
        self.angular_velocity
    }

    pub fn set_angular_velocity(&mut self, w: f32) {
        self.angular_velocity = w;
    }

    /// Rotation around the axle in [0, 2π).
    pub fn rotation_angle(&self) -> f32 {
        self.angle
    }

    pub fn set_rotation_angle(&mut self, angle: f32) {
        self.angle = angle;
    }

    /// Steering angle in [-π, π], positive is to the left.
    pub fn steer_angle(&self) -> f32 {
        self.steer_angle
    }

    pub fn set_steer_angle(&mut self, angle: f32) {
        self.steer_angle = angle;
    }

    /// Adds `torque` (N m) for `dt` seconds (wheeled vehicles).
    pub fn apply_torque(&mut self, torque: f32, dt: f32) {
        self.angular_velocity += torque * dt / self.settings_wv().inertia;
    }

    pub fn has_contact(&self) -> bool {
        self.contact_body_id.is_valid()
    }

    pub fn contact_body_id(&self) -> BodyId {
        self.contact_body_id
    }

    pub fn contact_sub_shape_id(&self) -> SubShapeId {
        self.contact_sub_shape_id
    }

    /// Where the wheel touches the ground (as of the collision test of the last step).
    pub fn contact_position(&self) -> RVec3 {
        debug_assert!(self.has_contact());
        self.contact_position
    }

    /// World velocity of the ground at the contact point.
    pub fn contact_point_velocity(&self) -> Vec3A {
        debug_assert!(self.has_contact());
        self.contact_point_velocity
    }

    /// Ground normal at the contact, pointing away from the ground.
    pub fn contact_normal(&self) -> Vec3A {
        debug_assert!(self.has_contact());
        self.contact_normal
    }

    /// Forward along the ground.
    pub fn contact_longitudinal(&self) -> Vec3A {
        debug_assert!(self.has_contact());
        self.contact_longitudinal
    }

    /// Sideways along the ground (to the right).
    pub fn contact_lateral(&self) -> Vec3A {
        debug_assert!(self.has_contact());
        self.contact_lateral
    }

    /// Distance from the suspension attachment point to the wheel center (m).
    pub fn suspension_length(&self) -> f32 {
        self.suspension_length
    }

    /// The suspension reached its upper limit.
    pub fn has_hit_hard_point(&self) -> bool {
        self.suspension_max_up_part.is_active()
    }

    /// Impulse of the suspension in the last step (N s).
    pub fn suspension_lambda(&self) -> f32 {
        self.suspension_part.total_lambda() + self.suspension_max_up_part.total_lambda()
    }

    /// Impulse along the wheel's forward direction in the last step (N s).
    pub fn longitudinal_lambda(&self) -> f32 {
        self.longitudinal_part.total_lambda()
    }

    /// Impulse sideways in the last step (N s).
    pub fn lateral_lambda(&self) -> f32 {
        self.lateral_part.total_lambda()
    }

    /// The ground this wheel touches while the vehicle is solved.
    pub(crate) fn ground<'a>(&self, others: &'a mut OtherBodies) -> ConstraintBody<'a> {
        // SAFETY: the vehicle lists the body of every wheel contact in its other bodies, which
        // the solver joins to its island; the vehicle body itself is never a contact.
        unsafe { others.body(self.contact_body_id) }
    }

    /// Applies impulse along the forward direction, the total clamped to `[min, max]`.
    pub(crate) fn solve_longitudinal_constraint_part(
        &mut self,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        min: f32,
        max: f32,
    ) -> bool {
        let axis = -self.contact_longitudinal;
        let mut ground = self.ground(others);
        self.longitudinal_part
            .solve_velocity_constraint(body, &mut ground, axis, min, max)
    }

    /// Applies impulse sideways, the total clamped to `[min, max]`.
    pub(crate) fn solve_lateral_constraint_part(
        &mut self,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        min: f32,
        max: f32,
    ) -> bool {
        let axis = -self.contact_lateral;
        let mut ground = self.ground(others);
        self.lateral_part
            .solve_velocity_constraint(body, &mut ground, axis, min, max)
    }

    pub(crate) fn solve_suspension_parts(
        &mut self,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
    ) -> bool {
        let axis = -self.contact_normal;
        let mut ground = self.ground(others);
        let mut impulse = false;
        // The spring can only push.
        if self.suspension_part.is_active() {
            impulse |= self.suspension_part.solve_velocity_constraint(
                body,
                &mut ground,
                axis,
                0.0,
                f32::MAX,
            );
        }
        if self.suspension_max_up_part.is_active() {
            impulse |= self.suspension_max_up_part.solve_velocity_constraint(
                body,
                &mut ground,
                axis,
                0.0,
                f32::MAX,
            );
        }
        impulse
    }

    pub(crate) fn warm_start(
        &mut self,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        ratio: f32,
    ) {
        let mut ground = self.ground(others);
        let neg_normal = -self.contact_normal;
        self.suspension_part
            .warm_start(body, &mut ground, neg_normal, ratio);
        self.suspension_max_up_part
            .warm_start(body, &mut ground, neg_normal, ratio);
        // The engine and brake impulse of the last step is not carried over.
        self.longitudinal_part
            .warm_start(body, &mut ground, -self.contact_longitudinal, 0.0);
        self.lateral_part
            .warm_start(body, &mut ground, -self.contact_lateral, ratio);
    }

    pub(crate) fn solve_max_up_position(
        &mut self,
        body: &mut ConstraintBody,
        others: &mut OtherBodies,
        error: f32,
        baumgarte: f32,
    ) -> bool {
        let axis = -self.contact_normal;
        let mut ground = self.ground(others);
        self.suspension_max_up_part.solve_position_constraint(
            body,
            &mut ground,
            axis,
            error,
            baumgarte,
        )
    }

    pub(crate) fn deactivate_parts(&mut self) {
        self.suspension_part.deactivate();
        self.suspension_max_up_part.deactivate();
        self.longitudinal_part.deactivate();
        self.lateral_part.deactivate();
    }

    pub(crate) fn save_state(&self, out: &mut Vec<u8>) {
        self.angular_velocity.write(out);
        self.angle.write(out);
        self.contact_body_id.write(out);
        self.contact_position.write(out);
        self.contact_normal.write(out);
        self.contact_lateral.write(out);
        self.suspension_length.write(out);
        for part in self.parts() {
            part.total_lambda().write(out);
        }
    }

    pub(crate) fn restore_state(&mut self, data: &mut &[u8]) {
        read_into(data, &mut self.angular_velocity);
        read_into(data, &mut self.angle);
        read_into(data, &mut self.contact_body_id);
        read_into(data, &mut self.contact_position);
        read_into(data, &mut self.contact_normal);
        read_into(data, &mut self.contact_lateral);
        read_into(data, &mut self.suspension_length);
        for part in [
            &mut self.suspension_part,
            &mut self.suspension_max_up_part,
            &mut self.longitudinal_part,
            &mut self.lateral_part,
        ] {
            let mut lambda = part.total_lambda();
            read_into(data, &mut lambda);
            part.set_total_lambda(lambda);
        }
    }

    fn parts(&self) -> [&AxisConstraintPart; 4] {
        [
            &self.suspension_part,
            &self.suspension_max_up_part,
            &self.longitudinal_part,
            &self.lateral_part,
        ]
    }
}
