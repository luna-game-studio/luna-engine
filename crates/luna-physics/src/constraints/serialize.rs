//! Binary save and restore of constraint settings.

use crate::body::Body;
use crate::constraints::{
    ConeConstraint, ConeConstraintSettings, Constraint, ConstraintSettings, ConstraintSpace,
    ConstraintSubType, DistanceConstraint, DistanceConstraintSettings, FixedConstraint,
    FixedConstraintSettings, GearConstraint, GearConstraintSettings, HingeConstraint,
    HingeConstraintSettings, MotorSettings, PathConstraintSettings, PathRotationConstraintType,
    PointConstraint, PointConstraintSettings, PulleyConstraint, PulleyConstraintSettings,
    RackAndPinionConstraint, RackAndPinionConstraintSettings, SixDofConstraint,
    SixDofConstraintSettings, SliderConstraint, SliderConstraintSettings, SpringMode,
    SpringSettings, SwingTwistConstraint, SwingTwistConstraintSettings, SwingType,
    TwoBodyConstraintSettings,
};
use std::any::Any;
use std::fmt::Debug;

use crate::body::serialize::MAX_STEPS_OVERRIDE;
use crate::math::{RVec3, Vec3A, to_vec3a};
use crate::serialize::{
    RestoreError, at_least, check, enum_from, fits, is_valid_rotation, restore_path,
    restore_user_constraint, save_path, save_user_constraint,
};
use crate::stream::{StreamIn, StreamOut, StreamValue};

/// Settings of a two body constraint type from outside this crate. Register how to restore
/// them with [`register_constraint_type`](crate::serialize::register_constraint_type).
pub trait UserConstraintSettings: TwoBodyConstraintSettings + Any + Debug + Send + Sync {
    /// Name the restore function is registered under.
    fn type_name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// The sub type of the constraints these settings create.
    fn sub_type(&self) -> ConstraintSubType {
        ConstraintSubType::User1
    }

    fn common(&self) -> &ConstraintSettings;

    fn common_mut(&mut self) -> &mut ConstraintSettings;

    fn clone_box(&self) -> Box<dyn UserConstraintSettings>;

    /// Writes the settings of the type (the shared ones are written by the caller), which the
    /// registered restore function reads back. Nothing by default.
    fn save_binary_state(&self, _out: &mut dyn StreamOut) {}
}

impl Clone for Box<dyn UserConstraintSettings> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

/// Settings of any two body constraint, so they can be stored, serialized and created without
/// knowing the type.
// Settings are not stored in bulk, so the size of the largest variant does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum AnyConstraintSettings {
    Point(PointConstraintSettings),
    Distance(DistanceConstraintSettings),
    Fixed(FixedConstraintSettings),
    Hinge(HingeConstraintSettings),
    Slider(SliderConstraintSettings),
    Cone(ConeConstraintSettings),
    SwingTwist(SwingTwistConstraintSettings),
    SixDof(SixDofConstraintSettings),
    Path(PathConstraintSettings),
    Gear(GearConstraintSettings),
    RackAndPinion(RackAndPinionConstraintSettings),
    Pulley(PulleyConstraintSettings),
    /// A constraint type from outside this crate.
    User(Box<dyn UserConstraintSettings>),
}

/// Applies `$e` to the settings of a built-in variant, or `$user` to a user variant.
macro_rules! each {
    ($self:expr, $s:ident => $e:expr, $user:expr) => {
        match $self {
            AnyConstraintSettings::User($s) => $user,
            AnyConstraintSettings::Point($s) => $e,
            AnyConstraintSettings::Distance($s) => $e,
            AnyConstraintSettings::Fixed($s) => $e,
            AnyConstraintSettings::Hinge($s) => $e,
            AnyConstraintSettings::Slider($s) => $e,
            AnyConstraintSettings::Cone($s) => $e,
            AnyConstraintSettings::SwingTwist($s) => $e,
            AnyConstraintSettings::SixDof($s) => $e,
            AnyConstraintSettings::Path($s) => $e,
            AnyConstraintSettings::Gear($s) => $e,
            AnyConstraintSettings::RackAndPinion($s) => $e,
            AnyConstraintSettings::Pulley($s) => $e,
        }
    };
}

macro_rules! from_settings {
    ($($variant:ident($t:ty)),*) => {$(
        impl From<$t> for AnyConstraintSettings {
            fn from(s: $t) -> Self {
                Self::$variant(s)
            }
        }
    )*};
}

from_settings!(
    Point(PointConstraintSettings),
    Distance(DistanceConstraintSettings),
    Fixed(FixedConstraintSettings),
    Hinge(HingeConstraintSettings),
    Slider(SliderConstraintSettings),
    Cone(ConeConstraintSettings),
    SwingTwist(SwingTwistConstraintSettings),
    SixDof(SixDofConstraintSettings),
    Path(PathConstraintSettings),
    Gear(GearConstraintSettings),
    RackAndPinion(RackAndPinionConstraintSettings),
    Pulley(PulleyConstraintSettings)
);

impl TwoBodyConstraintSettings for AnyConstraintSettings {
    fn create(&self, body1: &Body, body2: &Body) -> Box<dyn Constraint> {
        each!(self, s => s.create(body1, body2), s.create(body1, body2))
    }
}

impl StreamValue for ConstraintSettings {
    fn write_to(&self, out: &mut dyn StreamOut) {
        out.write(&self.enabled);
        out.write(&self.constraint_priority);
        out.write(&self.num_velocity_steps_override);
        out.write(&self.num_position_steps_override);
        out.write(&self.draw_constraint_size);
        out.write(&self.user_data);
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.enabled);
        inp.read(&mut self.constraint_priority);
        inp.read(&mut self.num_velocity_steps_override);
        inp.read(&mut self.num_position_steps_override);
        inp.read(&mut self.draw_constraint_size);
        inp.read(&mut self.user_data);
    }
}

/// Writes or reads the same fields, so one function describes both directions.
enum Rw<'a> {
    W(&'a mut dyn StreamOut),
    R(&'a mut dyn StreamIn),
}

impl Rw<'_> {
    fn v<T: StreamValue>(&mut self, x: &mut T) {
        match self {
            Rw::W(out) => out.write(x),
            Rw::R(inp) => inp.read(x),
        }
    }

    fn enum8<T: Copy + PartialEq>(
        &mut self,
        x: &mut T,
        all: &[T],
        what: &str,
    ) -> Result<(), RestoreError> {
        match self {
            Rw::W(out) => {
                let index = all.iter().position(|a| a == x).expect("listed variant");
                out.write(&(index as u8));
            }
            Rw::R(inp) => {
                let index: u8 = inp.read_value();
                if !inp.is_failed() {
                    *x = enum_from(index, all, what)?;
                }
            }
        }
        Ok(())
    }

    fn space(&mut self, s: &mut ConstraintSpace) -> Result<(), RestoreError> {
        use ConstraintSpace as S;
        self.enum8(s, &[S::LocalToBodyCom, S::WorldSpace], "constraint space")
    }

    fn spring(&mut self, s: &mut SpringSettings) -> Result<(), RestoreError> {
        use SpringMode as M;
        self.enum8(
            &mut s.mode,
            &[
                M::FrequencyAndDamping,
                M::StiffnessAndDamping,
                M::MassNormalizedStiffnessAndDamping,
            ],
            "spring mode",
        )?;
        self.v(&mut s.frequency_or_stiffness);
        self.v(&mut s.damping);
        Ok(())
    }

    fn motor(&mut self, m: &mut MotorSettings) -> Result<(), RestoreError> {
        self.spring(&mut m.spring_settings)?;
        self.v(&mut m.min_force_limit);
        self.v(&mut m.max_force_limit);
        self.v(&mut m.min_torque_limit);
        self.v(&mut m.max_torque_limit);
        Ok(())
    }

    fn swing_type(&mut self, s: &mut SwingType) -> Result<(), RestoreError> {
        self.enum8(s, &[SwingType::Cone, SwingType::Pyramid], "swing type")
    }
}

/// The fields of every settings type after the shared ones.
fn fields(s: &mut AnyConstraintSettings, rw: &mut Rw) -> Result<(), RestoreError> {
    use AnyConstraintSettings as A;
    match s {
        A::Point(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.point1);
            rw.v(&mut s.point2);
        }
        A::Distance(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.point1);
            rw.v(&mut s.point2);
            rw.v(&mut s.min_distance);
            rw.v(&mut s.max_distance);
            rw.spring(&mut s.limits_spring_settings)?;
        }
        A::Fixed(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.auto_detect_point);
            rw.v(&mut s.point1);
            rw.v(&mut s.axis_x1);
            rw.v(&mut s.axis_y1);
            rw.v(&mut s.point2);
            rw.v(&mut s.axis_x2);
            rw.v(&mut s.axis_y2);
        }
        A::Hinge(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.point1);
            rw.v(&mut s.hinge_axis1);
            rw.v(&mut s.normal_axis1);
            rw.v(&mut s.point2);
            rw.v(&mut s.hinge_axis2);
            rw.v(&mut s.normal_axis2);
            rw.v(&mut s.limits_min);
            rw.v(&mut s.limits_max);
            rw.spring(&mut s.limits_spring_settings)?;
            rw.v(&mut s.max_friction_torque);
            rw.motor(&mut s.motor_settings)?;
        }
        A::Slider(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.auto_detect_point);
            rw.v(&mut s.point1);
            rw.v(&mut s.slider_axis1);
            rw.v(&mut s.normal_axis1);
            rw.v(&mut s.point2);
            rw.v(&mut s.slider_axis2);
            rw.v(&mut s.normal_axis2);
            rw.v(&mut s.limits_min);
            rw.v(&mut s.limits_max);
            rw.spring(&mut s.limits_spring_settings)?;
            rw.v(&mut s.max_friction_force);
            rw.motor(&mut s.motor_settings)?;
        }
        A::Cone(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.point1);
            rw.v(&mut s.twist_axis1);
            rw.v(&mut s.point2);
            rw.v(&mut s.twist_axis2);
            rw.v(&mut s.half_cone_angle);
        }
        A::SwingTwist(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.position1);
            rw.v(&mut s.twist_axis1);
            rw.v(&mut s.plane_axis1);
            rw.v(&mut s.position2);
            rw.v(&mut s.twist_axis2);
            rw.v(&mut s.plane_axis2);
            rw.swing_type(&mut s.swing_type)?;
            rw.v(&mut s.normal_half_cone_angle);
            rw.v(&mut s.plane_half_cone_angle);
            rw.v(&mut s.twist_min_angle);
            rw.v(&mut s.twist_max_angle);
            rw.v(&mut s.max_friction_torque);
            rw.motor(&mut s.swing_motor_settings)?;
            rw.motor(&mut s.twist_motor_settings)?;
        }
        A::SixDof(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.position1);
            rw.v(&mut s.axis_x1);
            rw.v(&mut s.axis_y1);
            rw.v(&mut s.position2);
            rw.v(&mut s.axis_x2);
            rw.v(&mut s.axis_y2);
            rw.v(&mut s.max_friction);
            rw.swing_type(&mut s.swing_type)?;
            rw.v(&mut s.limit_min);
            rw.v(&mut s.limit_max);
            for spring in &mut s.limits_spring_settings {
                rw.spring(spring)?;
            }
            for motor in &mut s.motor_settings {
                rw.motor(motor)?;
            }
        }
        A::Path(s) => {
            match rw {
                Rw::W(out) => {
                    out.write(&s.path.is_some());
                    if let Some(path) = &s.path {
                        save_path(&**path, &mut **out);
                    }
                }
                Rw::R(inp) => {
                    s.path = None;
                    if inp.read_value::<bool>() {
                        s.path = Some(restore_path(&mut **inp)?);
                    }
                }
            }
            rw.v(&mut s.path_position);
            rw.v(&mut s.path_rotation);
            rw.v(&mut s.path_fraction);
            rw.v(&mut s.max_friction_force);
            rw.motor(&mut s.position_motor_settings)?;
            use PathRotationConstraintType as P;
            rw.enum8(
                &mut s.rotation_constraint_type,
                &[
                    P::Free,
                    P::ConstrainAroundTangent,
                    P::ConstrainAroundNormal,
                    P::ConstrainAroundBinormal,
                    P::ConstrainToPath,
                    P::FullyConstrained,
                ],
                "path rotation type",
            )?;
        }
        A::Gear(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.hinge_axis1);
            rw.v(&mut s.hinge_axis2);
            rw.v(&mut s.ratio);
        }
        A::RackAndPinion(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.hinge_axis);
            rw.v(&mut s.slider_axis);
            rw.v(&mut s.ratio);
        }
        A::User(_) => unreachable!("user settings write their own fields"),
        A::Pulley(s) => {
            rw.space(&mut s.space)?;
            rw.v(&mut s.body_point1);
            rw.v(&mut s.fixed_point1);
            rw.v(&mut s.body_point2);
            rw.v(&mut s.fixed_point2);
            rw.v(&mut s.ratio);
            rw.v(&mut s.min_length);
            rw.v(&mut s.max_length);
        }
    }
    Ok(())
}

impl AnyConstraintSettings {
    pub fn sub_type(&self) -> ConstraintSubType {
        use AnyConstraintSettings as A;
        use ConstraintSubType as T;
        match self {
            A::Point(_) => T::Point,
            A::Distance(_) => T::Distance,
            A::Fixed(_) => T::Fixed,
            A::Hinge(_) => T::Hinge,
            A::Slider(_) => T::Slider,
            A::Cone(_) => T::Cone,
            A::SwingTwist(_) => T::SwingTwist,
            A::SixDof(_) => T::SixDof,
            A::Path(_) => T::Path,
            A::Gear(_) => T::Gear,
            A::RackAndPinion(_) => T::RackAndPinion,
            A::Pulley(_) => T::Pulley,
            A::User(s) => s.sub_type(),
        }
    }

    /// The settings every constraint has.
    pub fn common(&self) -> &ConstraintSettings {
        each!(self, s => &s.common, s.common())
    }

    pub fn common_mut(&mut self) -> &mut ConstraintSettings {
        each!(self, s => &mut s.common, s.common_mut())
    }

    /// The settings a constraint was made with, as it is now (in the space of its bodies'
    /// centers of mass). Constraints from outside this crate give theirs through
    /// [`Constraint::user_settings`]. `None` for path constraints, which cannot give theirs back,
    /// and for vehicles, which are not two body constraints.
    pub fn from_constraint(c: &dyn Constraint) -> Option<Self> {
        Some(match c.sub_type() {
            ConstraintSubType::Point => c.downcast_ref::<PointConstraint>()?.settings().into(),
            ConstraintSubType::Distance => {
                c.downcast_ref::<DistanceConstraint>()?.settings().into()
            }
            ConstraintSubType::Fixed => c.downcast_ref::<FixedConstraint>()?.settings().into(),
            ConstraintSubType::Hinge => c.downcast_ref::<HingeConstraint>()?.settings().into(),
            ConstraintSubType::Slider => c.downcast_ref::<SliderConstraint>()?.settings().into(),
            ConstraintSubType::Cone => c.downcast_ref::<ConeConstraint>()?.settings().into(),
            ConstraintSubType::SwingTwist => {
                c.downcast_ref::<SwingTwistConstraint>()?.settings().into()
            }
            ConstraintSubType::SixDof => c.downcast_ref::<SixDofConstraint>()?.settings().into(),
            ConstraintSubType::Gear => c.downcast_ref::<GearConstraint>()?.settings().into(),
            ConstraintSubType::RackAndPinion => c
                .downcast_ref::<RackAndPinionConstraint>()?
                .settings()
                .into(),
            ConstraintSubType::Pulley => c.downcast_ref::<PulleyConstraint>()?.settings().into(),
            ConstraintSubType::Path | ConstraintSubType::Vehicle => return None,
            _ => Self::User(c.user_settings()?),
        })
    }

    /// Writes the constraint type, the shared settings and the type's own settings (for a user
    /// constraint, its type name and its data).
    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&(self.sub_type() as u8));
        if let Self::User(s) = self {
            out.write(s.common());
            save_user_constraint(&**s, out);
            return;
        }
        let mut s = self.clone();
        let mut rw = Rw::W(out);
        rw.v(s.common_mut());
        fields(&mut s, &mut rw).expect("writing cannot fail");
    }

    /// Reads settings written by [`save_binary_state`](Self::save_binary_state).
    pub fn restore_binary_state(inp: &mut dyn StreamIn) -> Result<Self, RestoreError> {
        use ConstraintSubType as T;
        let sub_type: u8 = inp.read_value();
        if inp.is_failed() {
            return Err(RestoreError::new("Failed to read constraint type"));
        }
        let mut s: Self = match enum_from(
            sub_type,
            &[
                T::Fixed,
                T::Point,
                T::Hinge,
                T::Slider,
                T::Distance,
                T::Cone,
                T::SwingTwist,
                T::SixDof,
                T::Path,
                T::Vehicle,
                T::RackAndPinion,
                T::Gear,
                T::Pulley,
                T::User1,
                T::User2,
                T::User3,
                T::User4,
            ],
            "constraint type",
        )? {
            T::User1 | T::User2 | T::User3 | T::User4 => {
                let common: ConstraintSettings = inp.read_value();
                if inp.is_failed() {
                    return Err(RestoreError::new("Failed to restore constraint settings"));
                }
                let mut s = restore_user_constraint(inp)?;
                *s.common_mut() = common;
                let s = Self::User(s);
                s.validate()?;
                return Ok(s);
            }
            T::Fixed => FixedConstraintSettings::default().into(),
            T::Point => PointConstraintSettings::default().into(),
            T::Hinge => HingeConstraintSettings::default().into(),
            T::Slider => SliderConstraintSettings::default().into(),
            T::Distance => DistanceConstraintSettings::default().into(),
            T::Cone => ConeConstraintSettings::default().into(),
            T::SwingTwist => SwingTwistConstraintSettings::default().into(),
            T::SixDof => SixDofConstraintSettings::default().into(),
            T::Path => PathConstraintSettings::default().into(),
            T::RackAndPinion => RackAndPinionConstraintSettings::default().into(),
            T::Gear => GearConstraintSettings::default().into(),
            T::Pulley => PulleyConstraintSettings::default().into(),
            _ => return Err(RestoreError::new("Unsupported constraint type")),
        };
        let mut rw = Rw::R(inp);
        rw.v(s.common_mut());
        fields(&mut s, &mut rw)?;
        if inp.is_failed() {
            return Err(RestoreError::new("Failed to restore constraint settings"));
        }
        s.validate()?;
        Ok(s)
    }

    /// Rejects settings a constraint cannot be made from, by what its constructor and motor
    /// switches require: no more solver steps than a constraint holds, finite positions in the
    /// broadphase, normalized and perpendicular axes, limits in range and in order, valid
    /// springs and motors. User settings are checked for the shared settings only.
    pub(crate) fn validate(&self) -> Result<(), RestoreError> {
        use std::f32::consts::PI;
        const MIN_SPRING_RATE: f32 = 1.0e-6;
        let c = self.common();
        let point = |p: RVec3| p.is_finite() && fits(to_vec3a(p));
        // Frames built from these axes stay unit quaternions to the precision the solver asserts.
        let axis = |a: Vec3A| (a.length_squared() - 1.0).abs() <= 1.0e-5;
        let frame = |a: Vec3A, b: Vec3A| axis(a) && axis(b) && a.dot(b).abs() <= 1.0e-5;
        // Values too small to turn into a stiffness or damping in a step count as springs that
        // do nothing, so they must be 0.
        let rate = |x: f32| x == 0.0 || at_least(x, MIN_SPRING_RATE);
        let spring = |s: &SpringSettings| rate(s.frequency_or_stiffness) && rate(s.damping);
        let motor = |m: &MotorSettings| {
            m.is_valid()
                && spring(&m.spring_settings)
                && [
                    m.min_force_limit,
                    m.max_force_limit,
                    m.min_torque_limit,
                    m.max_torque_limit,
                ]
                .iter()
                .all(|f| !f.is_nan())
        };
        let ranged =
            |min: f32, max: f32, s: &SpringSettings| min != max || s.frequency_or_stiffness > 0.0;
        let common = c.num_velocity_steps_override <= MAX_STEPS_OVERRIDE
            && c.num_position_steps_override <= MAX_STEPS_OVERRIDE
            && c.draw_constraint_size.is_finite();
        let valid = common
            && match self {
                Self::User(_) => true,
                Self::Point(s) => point(s.point1) && point(s.point2),
                Self::Distance(s) => {
                    point(s.point1)
                        && point(s.point2)
                        && s.min_distance.is_finite()
                        && s.max_distance.is_finite()
                        && (s.min_distance < 0.0
                            || s.max_distance < 0.0
                            || s.min_distance <= s.max_distance)
                        && spring(&s.limits_spring_settings)
                }
                Self::Fixed(s) => {
                    point(s.point1)
                        && point(s.point2)
                        && frame(s.axis_x1, s.axis_y1)
                        && frame(s.axis_x2, s.axis_y2)
                }
                Self::Hinge(s) => {
                    point(s.point1)
                        && point(s.point2)
                        && frame(s.hinge_axis1, s.normal_axis1)
                        && frame(s.hinge_axis2, s.normal_axis2)
                        && (-PI..=0.0).contains(&s.limits_min)
                        && (0.0..=PI).contains(&s.limits_max)
                        && ranged(s.limits_min, s.limits_max, &s.limits_spring_settings)
                        && spring(&s.limits_spring_settings)
                        && at_least(s.max_friction_torque, 0.0)
                        && motor(&s.motor_settings)
                }
                Self::Slider(s) => {
                    point(s.point1)
                        && point(s.point2)
                        && frame(s.slider_axis1, s.normal_axis1)
                        && frame(s.slider_axis2, s.normal_axis2)
                        && s.limits_min <= 0.0
                        && s.limits_max >= 0.0
                        && ranged(s.limits_min, s.limits_max, &s.limits_spring_settings)
                        && spring(&s.limits_spring_settings)
                        && at_least(s.max_friction_force, 0.0)
                        && motor(&s.motor_settings)
                }
                Self::Cone(s) => {
                    point(s.point1)
                        && point(s.point2)
                        && axis(s.twist_axis1)
                        && axis(s.twist_axis2)
                        && (0.0..=PI).contains(&s.half_cone_angle)
                }
                Self::SwingTwist(s) => {
                    point(s.position1)
                        && point(s.position2)
                        && frame(s.twist_axis1, s.plane_axis1)
                        && frame(s.twist_axis2, s.plane_axis2)
                        && (0.0..=PI).contains(&s.normal_half_cone_angle)
                        && (0.0..=PI).contains(&s.plane_half_cone_angle)
                        && (-PI..=PI).contains(&s.twist_min_angle)
                        && (-PI..=PI).contains(&s.twist_max_angle)
                        && s.twist_min_angle <= s.twist_max_angle
                        && at_least(s.max_friction_torque, 0.0)
                        && motor(&s.swing_motor_settings)
                        && motor(&s.twist_motor_settings)
                }
                Self::SixDof(s) => {
                    point(s.position1)
                        && point(s.position2)
                        && frame(s.axis_x1, s.axis_y1)
                        && frame(s.axis_x2, s.axis_y2)
                        && s.max_friction.iter().all(|&f| at_least(f, 0.0))
                        && s.limit_min.iter().chain(&s.limit_max).all(|f| !f.is_nan())
                        && s.limits_spring_settings.iter().all(spring)
                        && s.motor_settings.iter().all(motor)
                }
                Self::Path(s) => {
                    fits(s.path_position)
                        && is_valid_rotation(s.path_rotation)
                        && s.path_fraction.is_finite()
                        && at_least(s.max_friction_force, 0.0)
                        && motor(&s.position_motor_settings)
                }
                Self::Gear(s) => axis(s.hinge_axis1) && axis(s.hinge_axis2) && s.ratio.is_finite(),
                Self::RackAndPinion(s) => {
                    axis(s.hinge_axis) && axis(s.slider_axis) && s.ratio.is_finite()
                }
                Self::Pulley(s) => {
                    [s.body_point1, s.fixed_point1, s.body_point2, s.fixed_point2]
                        .into_iter()
                        .all(point)
                        && s.ratio.is_finite()
                        && s.ratio > 0.0
                        && s.min_length.is_finite()
                        && s.max_length.is_finite()
                        && (s.min_length < 0.0
                            || s.max_length < 0.0
                            || s.min_length <= s.max_length)
                }
            };
        check(valid, "constraint settings")
    }
}

#[cfg(test)]
pub(crate) mod tests;
