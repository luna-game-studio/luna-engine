//! Joints as data: an entity with [`PhysicsJoint`] and one settings component of its kind
//! ([`HingeJoint`], [`SliderJoint`], ...) is a constraint of the side world. Sync-in creates the
//! constraint, applies edits (motor states, targets and `enabled` in place, anything else by
//! making it again) and removes it with the components. A path joint's path is the blob
//! [`PATH_BLOB`]; gear and rack and pinion joints name the joint entities they couple.

use std::sync::Arc;

use luna_ecs::{ChangeCursor, ComponentId, Disabled, Entity, Prefab, Registry, component};
use luna_physics::body::BodyId;
use luna_physics::constraints::{
    AnyConstraintSettings, ConeConstraint, ConeConstraintSettings, ConstraintId,
    ConstraintSettings, ConstraintSpace, ConstraintSubType, DistanceConstraint,
    DistanceConstraintSettings, FixedConstraint, FixedConstraintSettings, GearConstraint,
    GearConstraintSettings, HingeConstraint, HingeConstraintSettings, MotorSettings, MotorState,
    PathConstraint, PathConstraintPathHermite, PathConstraintSettings, PathRotationConstraintType,
    PointConstraint, PointConstraintSettings, PulleyConstraint, PulleyConstraintSettings,
    RackAndPinionConstraint, RackAndPinionConstraintSettings, SixDofAxis, SixDofConstraint,
    SixDofConstraintSettings, SliderConstraint, SliderConstraintSettings, SpringMode,
    SpringSettings, SwingTwistConstraint, SwingTwistConstraintSettings, SwingType,
    TwoBodyConstraintSettings,
};
use luna_physics::math::{Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use luna_platform::log;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{Physics, entity_body};

/// The blob of a path joint: its Hermite path ([`path_bytes`]).
pub const PATH_BLOB: &str = "luna-physics-module::path";

component! {
    /// A joint of `luna.physics` between the bodies of `body1` (none: the world) and `body2`.
    /// Its kind is the settings component next to it ([`HingeJoint`], [`SliderJoint`], ...);
    /// exactly one. `space` 0 reads the settings' points and axes in world space when the
    /// constraint is made (again after an edit or a lost body), 1 relative to each body's center
    /// of mass. `priority` orders the solve within an island; the step overrides raise the
    /// island's solver iterations (0 uses the settings). Turning `enabled` off keeps the
    /// constraint but stops solving it. Despawning the entity or removing this component removes
    /// the constraint; losing a body detaches it (see [`JointState`]) until both bodies exist.
    pub struct PhysicsJoint {
        pub body1: Option<Entity>,
        pub body2: Option<Entity>,
        pub space: u32,
        pub priority: u32,
        pub num_velocity_steps_override: u32,
        pub num_position_steps_override: u32,
        pub enabled: bool,
    }
}

impl Default for PhysicsJoint {
    fn default() -> Self {
        PhysicsJoint {
            body1: None,
            body2: None,
            space: 0,
            priority: 0,
            num_velocity_steps_override: 0,
            num_position_steps_override: 0,
            enabled: true,
        }
    }
}

component! {
    /// Written by the module on a joint entity: whether its constraint exists ([`Self::LIVE`]),
    /// waits for a body or a coupled joint ([`Self::DETACHED`]) or cannot be made from its
    /// components ([`Self::INVALID`]; the reason is logged).
    pub struct JointState {
        pub status: u32,
    }
    flags: OUTPUT
}

impl JointState {
    pub const LIVE: u32 = 1;
    pub const DETACHED: u32 = 2;
    pub const INVALID: u32 = 3;
}

component! {
    /// Settings of a point joint: `point1` on body 1 and `point2` on body 2 stay together.
    pub struct PointJoint { pub point1: [f32; 3], pub point2: [f32; 3] }
}

component! {
    /// Settings of a distance joint (a rod or rope between `point1` and `point2`). A spring mode
    /// is 0 frequency and damping, 1 stiffness and damping, 2 mass-normalized; `limits_spring`
    /// holds [frequency or stiffness, damping] (frequency 0: hard limits).
    pub struct DistanceJoint {
        pub point1: [f32; 3],
        pub point2: [f32; 3],
        pub min_distance: f32,
        pub max_distance: f32,
        pub limits_spring_mode: u32,
        pub limits_spring: [f32; 2],
    }
}

component! {
    /// Settings of a fixed joint: the frames (point, X and Y axes) of both bodies stay together.
    pub struct FixedJoint {
        pub point1: [f32; 3],
        pub axis_x1: [f32; 3],
        pub axis_y1: [f32; 3],
        pub point2: [f32; 3],
        pub axis_x2: [f32; 3],
        pub axis_y2: [f32; 3],
        pub auto_detect_point: bool,
    }
}

component! {
    /// Settings of a hinge joint. A motor has a spring (mode, [frequency or stiffness, damping])
    /// for position targets and [min, max] force and torque limits. Inputs applied without
    /// making the constraint again: `motor_state` (0 off, 1 velocity, 2 position, 3 both),
    /// `target_angular_velocity` (rad/s) and `target_angle` (rad).
    pub struct HingeJoint {
        pub point1: [f32; 3],
        pub hinge_axis1: [f32; 3],
        pub normal_axis1: [f32; 3],
        pub point2: [f32; 3],
        pub hinge_axis2: [f32; 3],
        pub normal_axis2: [f32; 3],
        pub limits_min: f32,
        pub limits_max: f32,
        pub limits_spring_mode: u32,
        pub limits_spring: [f32; 2],
        pub max_friction_torque: f32,
        pub motor_spring_mode: u32,
        pub motor_spring: [f32; 2],
        pub motor_force_limits: [f32; 2],
        pub motor_torque_limits: [f32; 2],
        pub motor_state: u32,
        pub target_angular_velocity: f32,
        pub target_angle: f32,
    }
}

component! {
    /// Settings of a slider joint; motor fields as [`HingeJoint`]'s. Inputs: `motor_state`,
    /// `target_velocity` (m/s) and `target_position` (m).
    pub struct SliderJoint {
        pub point1: [f32; 3],
        pub slider_axis1: [f32; 3],
        pub normal_axis1: [f32; 3],
        pub point2: [f32; 3],
        pub slider_axis2: [f32; 3],
        pub normal_axis2: [f32; 3],
        pub limits_min: f32,
        pub limits_max: f32,
        pub limits_spring_mode: u32,
        pub limits_spring: [f32; 2],
        pub max_friction_force: f32,
        pub motor_spring_mode: u32,
        pub motor_spring: [f32; 2],
        pub motor_force_limits: [f32; 2],
        pub motor_torque_limits: [f32; 2],
        pub motor_state: u32,
        pub target_velocity: f32,
        pub target_position: f32,
        pub auto_detect_point: bool,
    }
}

component! {
    /// Settings of a cone joint: a point joint whose twist axes stay within `half_cone_angle`.
    pub struct ConeJoint {
        pub point1: [f32; 3],
        pub twist_axis1: [f32; 3],
        pub point2: [f32; 3],
        pub twist_axis2: [f32; 3],
        pub half_cone_angle: f32,
    }
}

component! {
    /// Settings of a swing twist joint (a shoulder); `swing_type` 0 cone, 1 pyramid; motor
    /// fields as [`HingeJoint`]'s. Inputs: `swing_motor_state`, `twist_motor_state`,
    /// `target_angular_velocity` and `target_orientation` ([x, y, z, w]) in constraint space.
    pub struct SwingTwistJoint {
        pub position1: [f32; 3],
        pub twist_axis1: [f32; 3],
        pub plane_axis1: [f32; 3],
        pub position2: [f32; 3],
        pub twist_axis2: [f32; 3],
        pub plane_axis2: [f32; 3],
        pub swing_type: u32,
        pub normal_half_cone_angle: f32,
        pub plane_half_cone_angle: f32,
        pub twist_min_angle: f32,
        pub twist_max_angle: f32,
        pub max_friction_torque: f32,
        pub swing_motor_spring_mode: u32,
        pub swing_motor_spring: [f32; 2],
        pub swing_motor_force_limits: [f32; 2],
        pub swing_motor_torque_limits: [f32; 2],
        pub twist_motor_spring_mode: u32,
        pub twist_motor_spring: [f32; 2],
        pub twist_motor_force_limits: [f32; 2],
        pub twist_motor_torque_limits: [f32; 2],
        pub swing_motor_state: u32,
        pub twist_motor_state: u32,
        pub target_angular_velocity: [f32; 3],
        pub target_orientation: [f32; 4],
    }
}

component! {
    /// Settings of a six DOF joint. Per-axis arrays run translation X, Y, Z, rotation X, Y, Z;
    /// a limit min above its max fixes the axis, `-f32::MAX..f32::MAX` frees it. Springs and
    /// motors are pairs per axis (translation limit springs for X, Y, Z only). Inputs:
    /// `motor_state` per axis and the targets in constraint space.
    pub struct SixDofJoint {
        pub position1: [f32; 3],
        pub axis_x1: [f32; 3],
        pub axis_y1: [f32; 3],
        pub position2: [f32; 3],
        pub axis_x2: [f32; 3],
        pub axis_y2: [f32; 3],
        pub max_friction: [f32; 6],
        pub swing_type: u32,
        pub limit_min: [f32; 6],
        pub limit_max: [f32; 6],
        pub limits_spring_mode: [u32; 3],
        pub limits_spring: [[f32; 2]; 3],
        pub motor_spring_mode: [u32; 6],
        pub motor_spring: [[f32; 2]; 6],
        pub motor_force_limits: [[f32; 2]; 6],
        pub motor_torque_limits: [[f32; 2]; 6],
        pub motor_state: [u32; 6],
        pub target_velocity: [f32; 3],
        pub target_angular_velocity: [f32; 3],
        pub target_position: [f32; 3],
        pub target_orientation: [f32; 4],
    }
}

component! {
    /// Settings of a path joint: body 2 follows the path in the entity's [`PATH_BLOB`], placed at
    /// `path_position` / `path_rotation` relative to body 1. `rotation_constraint_type` 0 free,
    /// 1 around the tangent, 2 around the normal, 3 around the binormal, 4 to the path, 5 fully
    /// constrained. Inputs: `motor_state`, `target_velocity` and `target_path_fraction`.
    pub struct PathJoint {
        pub path_position: [f32; 3],
        pub path_rotation: [f32; 4],
        pub path_fraction: f32,
        pub max_friction_force: f32,
        pub rotation_constraint_type: u32,
        pub motor_spring_mode: u32,
        pub motor_spring: [f32; 2],
        pub motor_force_limits: [f32; 2],
        pub motor_torque_limits: [f32; 2],
        pub motor_state: u32,
        pub target_velocity: f32,
        pub target_path_fraction: f32,
    }
}

component! {
    /// Settings of a gear joint between two bodies turning around their hinge axes. `hinge1`
    /// and `hinge2` name the hinge joint entities of both gears (both or neither), which keeps
    /// the gears from drifting apart.
    pub struct GearJoint {
        pub hinge1: Option<Entity>,
        pub hinge2: Option<Entity>,
        pub hinge_axis1: [f32; 3],
        pub hinge_axis2: [f32; 3],
        pub ratio: f32,
    }
}

component! {
    /// Settings of a rack and pinion joint; `hinge` and `slider` name the joint entities of the
    /// pinion and the rack (both or neither).
    pub struct RackAndPinionJoint {
        pub hinge: Option<Entity>,
        pub slider: Option<Entity>,
        pub hinge_axis: [f32; 3],
        pub slider_axis: [f32; 3],
        pub ratio: f32,
    }
}

component! {
    /// Settings of a pulley joint: a rope from `body_point1` over `fixed_point1` and
    /// `fixed_point2` to `body_point2`.
    pub struct PulleyJoint {
        pub body_point1: [f32; 3],
        pub fixed_point1: [f32; 3],
        pub body_point2: [f32; 3],
        pub fixed_point2: [f32; 3],
        pub ratio: f32,
        pub min_length: f32,
        pub max_length: f32,
    }
}

macro_rules! kinds {
    ($($variant:ident($ty:ident, $settings:ty) = $name:literal),* $(,)?) => {
        /// The settings component of a joint, by kind.
        // A six DOF joint's 432 bytes per joint are not worth a box.
        #[allow(clippy::large_enum_variant)]
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum JointDesc { $($variant($ty)),* }

        /// The joint kinds, in the order of [`JointDesc`]'s variants.
        pub const JOINT_TYPES: [&str; 12] = [$($name),*];

        $(impl Default for $ty {
            fn default() -> Self {
                match JointDesc::from_settings(&<$settings>::default().into(), &[]) {
                    (JointDesc::$variant(c), _) => c,
                    _ => unreachable!(),
                }
            }
        })*

        impl JointDesc {
            pub fn name(&self) -> &'static str {
                match self { $(JointDesc::$variant(_) => $name),* }
            }

            pub(crate) fn register(registry: &mut Registry) -> Vec<ComponentId> {
                vec![$(registry.register::<$ty>()),*]
            }

            /// The kind component of `e`; an error when it holds more than one.
            pub fn of(registry: &Registry, e: Entity) -> Result<Option<JointDesc>, String> {
                let mut found = None;
                $(if let Some(c) = registry.get::<$ty>(e) {
                    if found.is_some() {
                        return Err("the entity holds more than one joint kind component".into());
                    }
                    found = Some(JointDesc::$variant(*c));
                })*
                Ok(found)
            }

            pub fn insert(self, registry: &mut Registry, e: Entity) {
                match self { $(JointDesc::$variant(c) => { registry.insert(e, (c,)); })* }
            }
        }
    };
}

kinds! {
    Point(PointJoint, PointConstraintSettings) = "point",
    Distance(DistanceJoint, DistanceConstraintSettings) = "distance",
    Fixed(FixedJoint, FixedConstraintSettings) = "fixed",
    Hinge(HingeJoint, HingeConstraintSettings) = "hinge",
    Slider(SliderJoint, SliderConstraintSettings) = "slider",
    Cone(ConeJoint, ConeConstraintSettings) = "cone",
    SwingTwist(SwingTwistJoint, SwingTwistConstraintSettings) = "swing_twist",
    SixDof(SixDofJoint, SixDofConstraintSettings) = "six_dof",
    Path(PathJoint, PathConstraintSettings) = "path",
    Gear(GearJoint, GearConstraintSettings) = "gear",
    RackAndPinion(RackAndPinionJoint, RackAndPinionConstraintSettings) = "rack_and_pinion",
    Pulley(PulleyJoint, PulleyConstraintSettings) = "pulley",
}

const SPRING_MODES: [SpringMode; 3] = [
    SpringMode::FrequencyAndDamping,
    SpringMode::StiffnessAndDamping,
    SpringMode::MassNormalizedStiffnessAndDamping,
];

const ROTATION_TYPES: [(&str, PathRotationConstraintType); 6] = [
    ("free", PathRotationConstraintType::Free),
    (
        "constrain_around_tangent",
        PathRotationConstraintType::ConstrainAroundTangent,
    ),
    (
        "constrain_around_normal",
        PathRotationConstraintType::ConstrainAroundNormal,
    ),
    (
        "constrain_around_binormal",
        PathRotationConstraintType::ConstrainAroundBinormal,
    ),
    (
        "constrain_to_path",
        PathRotationConstraintType::ConstrainToPath,
    ),
    (
        "fully_constrained",
        PathRotationConstraintType::FullyConstrained,
    ),
];

/// The value at index `i` of `table`, named `what` in the error.
fn pick<T: Copy>(table: &[(&str, T)], i: u32, what: &str) -> Result<T, String> {
    table
        .get(i as usize)
        .map(|&(_, t)| t)
        .ok_or_else(|| format!("`{what}` is {i}, past the last value {}", table.len() - 1))
}

/// The index of `v` in `table`.
fn index<T: PartialEq>(table: &[(&str, T)], v: T) -> u32 {
    table.iter().position(|(_, t)| *t == v).unwrap_or(0) as u32
}

/// `v` as a unit quaternion; identity for a zero one.
fn unit(v: [f32; 4]) -> Quat {
    let q = Quat::from_array(v);
    if q.length_squared() > 1.0e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn v3(v: Vec3A) -> [f32; 3] {
    v.to_array()
}

fn r3(v: RVec3) -> [f32; 3] {
    to_vec3a(v).to_array()
}

fn a3(v: [f32; 3]) -> Vec3A {
    Vec3A::from_array(v)
}

fn p3(v: [f32; 3]) -> RVec3 {
    to_rvec3(Vec3A::from_array(v))
}

pub(crate) fn spring_parts(s: &SpringSettings) -> (u32, [f32; 2]) {
    let mode = SPRING_MODES.iter().position(|m| *m == s.mode).unwrap() as u32;
    (mode, [s.frequency_or_stiffness, s.damping])
}

pub(crate) fn spring_of(mode: u32, s: [f32; 2]) -> Result<SpringSettings, String> {
    let mode = *SPRING_MODES
        .get(mode as usize)
        .ok_or_else(|| format!("a spring mode is {mode}, past the last value 2"))?;
    Ok(SpringSettings::new(mode, s[0], s[1]))
}

type MotorParts = (u32, [f32; 2], [f32; 2], [f32; 2]);

fn motor_parts(m: &MotorSettings) -> MotorParts {
    let (mode, spring) = spring_parts(&m.spring_settings);
    (
        mode,
        spring,
        [m.min_force_limit, m.max_force_limit],
        [m.min_torque_limit, m.max_torque_limit],
    )
}

fn motor_of((mode, spring, force, torque): MotorParts) -> Result<MotorSettings, String> {
    Ok(MotorSettings {
        spring_settings: spring_of(mode, spring)?,
        min_force_limit: force[0],
        max_force_limit: force[1],
        min_torque_limit: torque[0],
        max_torque_limit: torque[1],
    })
}

fn motor_state(i: u32) -> Result<MotorState, String> {
    pick(&MOTOR_STATES, i, "motor_state")
}

fn swing_type(i: u32) -> Result<SwingType, String> {
    pick(&SWING_TYPES, i, "swing_type")
}

impl JointDesc {
    /// The components of `s` (gear and rack and pinion joints coupling the joints `coupled`):
    /// the common settings in a [`PhysicsJoint`] without bodies, and the kind component.
    pub(crate) fn from_settings(
        s: &AnyConstraintSettings,
        coupled: &[Entity],
    ) -> (JointDesc, PhysicsJoint) {
        let c = s.common();
        let space = match s {
            AnyConstraintSettings::Point(s) => s.space,
            AnyConstraintSettings::Distance(s) => s.space,
            AnyConstraintSettings::Fixed(s) => s.space,
            AnyConstraintSettings::Hinge(s) => s.space,
            AnyConstraintSettings::Slider(s) => s.space,
            AnyConstraintSettings::Cone(s) => s.space,
            AnyConstraintSettings::SwingTwist(s) => s.space,
            AnyConstraintSettings::SixDof(s) => s.space,
            AnyConstraintSettings::Gear(s) => s.space,
            AnyConstraintSettings::RackAndPinion(s) => s.space,
            AnyConstraintSettings::Pulley(s) => s.space,
            _ => ConstraintSpace::WorldSpace,
        };
        let joint = PhysicsJoint {
            space: index(&SPACES, space),
            priority: c.constraint_priority,
            num_velocity_steps_override: c.num_velocity_steps_override,
            num_position_steps_override: c.num_position_steps_override,
            enabled: c.enabled,
            ..PhysicsJoint::default()
        };
        let pair = |i: usize| coupled.get(i).copied();
        let desc = match s {
            AnyConstraintSettings::Point(s) => JointDesc::Point(PointJoint {
                point1: r3(s.point1),
                point2: r3(s.point2),
            }),
            AnyConstraintSettings::Distance(s) => {
                let (limits_spring_mode, limits_spring) = spring_parts(&s.limits_spring_settings);
                JointDesc::Distance(DistanceJoint {
                    point1: r3(s.point1),
                    point2: r3(s.point2),
                    min_distance: s.min_distance,
                    max_distance: s.max_distance,
                    limits_spring_mode,
                    limits_spring,
                })
            }
            AnyConstraintSettings::Fixed(s) => JointDesc::Fixed(FixedJoint {
                point1: r3(s.point1),
                axis_x1: v3(s.axis_x1),
                axis_y1: v3(s.axis_y1),
                point2: r3(s.point2),
                axis_x2: v3(s.axis_x2),
                axis_y2: v3(s.axis_y2),
                auto_detect_point: s.auto_detect_point,
            }),
            AnyConstraintSettings::Hinge(s) => {
                let (limits_spring_mode, limits_spring) = spring_parts(&s.limits_spring_settings);
                let (motor_spring_mode, motor_spring, motor_force_limits, motor_torque_limits) =
                    motor_parts(&s.motor_settings);
                JointDesc::Hinge(HingeJoint {
                    point1: r3(s.point1),
                    hinge_axis1: v3(s.hinge_axis1),
                    normal_axis1: v3(s.normal_axis1),
                    point2: r3(s.point2),
                    hinge_axis2: v3(s.hinge_axis2),
                    normal_axis2: v3(s.normal_axis2),
                    limits_min: s.limits_min,
                    limits_max: s.limits_max,
                    limits_spring_mode,
                    limits_spring,
                    max_friction_torque: s.max_friction_torque,
                    motor_spring_mode,
                    motor_spring,
                    motor_force_limits,
                    motor_torque_limits,
                    motor_state: 0,
                    target_angular_velocity: 0.0,
                    target_angle: 0.0,
                })
            }
            AnyConstraintSettings::Slider(s) => {
                let (limits_spring_mode, limits_spring) = spring_parts(&s.limits_spring_settings);
                let (motor_spring_mode, motor_spring, motor_force_limits, motor_torque_limits) =
                    motor_parts(&s.motor_settings);
                JointDesc::Slider(SliderJoint {
                    point1: r3(s.point1),
                    slider_axis1: v3(s.slider_axis1),
                    normal_axis1: v3(s.normal_axis1),
                    point2: r3(s.point2),
                    slider_axis2: v3(s.slider_axis2),
                    normal_axis2: v3(s.normal_axis2),
                    limits_min: s.limits_min,
                    limits_max: s.limits_max,
                    limits_spring_mode,
                    limits_spring,
                    max_friction_force: s.max_friction_force,
                    motor_spring_mode,
                    motor_spring,
                    motor_force_limits,
                    motor_torque_limits,
                    motor_state: 0,
                    target_velocity: 0.0,
                    target_position: 0.0,
                    auto_detect_point: s.auto_detect_point,
                })
            }
            AnyConstraintSettings::Cone(s) => JointDesc::Cone(ConeJoint {
                point1: r3(s.point1),
                twist_axis1: v3(s.twist_axis1),
                point2: r3(s.point2),
                twist_axis2: v3(s.twist_axis2),
                half_cone_angle: s.half_cone_angle,
            }),
            AnyConstraintSettings::SwingTwist(s) => {
                let swing = motor_parts(&s.swing_motor_settings);
                let twist = motor_parts(&s.twist_motor_settings);
                JointDesc::SwingTwist(SwingTwistJoint {
                    position1: r3(s.position1),
                    twist_axis1: v3(s.twist_axis1),
                    plane_axis1: v3(s.plane_axis1),
                    position2: r3(s.position2),
                    twist_axis2: v3(s.twist_axis2),
                    plane_axis2: v3(s.plane_axis2),
                    swing_type: index(&SWING_TYPES, s.swing_type),
                    normal_half_cone_angle: s.normal_half_cone_angle,
                    plane_half_cone_angle: s.plane_half_cone_angle,
                    twist_min_angle: s.twist_min_angle,
                    twist_max_angle: s.twist_max_angle,
                    max_friction_torque: s.max_friction_torque,
                    swing_motor_spring_mode: swing.0,
                    swing_motor_spring: swing.1,
                    swing_motor_force_limits: swing.2,
                    swing_motor_torque_limits: swing.3,
                    twist_motor_spring_mode: twist.0,
                    twist_motor_spring: twist.1,
                    twist_motor_force_limits: twist.2,
                    twist_motor_torque_limits: twist.3,
                    swing_motor_state: 0,
                    twist_motor_state: 0,
                    target_angular_velocity: [0.0; 3],
                    target_orientation: Quat::IDENTITY.to_array(),
                })
            }
            AnyConstraintSettings::SixDof(s) => {
                let springs = s.limits_spring_settings.map(|s| spring_parts(&s));
                let motors = s.motor_settings.map(|m| motor_parts(&m));
                JointDesc::SixDof(SixDofJoint {
                    position1: r3(s.position1),
                    axis_x1: v3(s.axis_x1),
                    axis_y1: v3(s.axis_y1),
                    position2: r3(s.position2),
                    axis_x2: v3(s.axis_x2),
                    axis_y2: v3(s.axis_y2),
                    max_friction: s.max_friction,
                    swing_type: index(&SWING_TYPES, s.swing_type),
                    limit_min: s.limit_min,
                    limit_max: s.limit_max,
                    limits_spring_mode: springs.map(|s| s.0),
                    limits_spring: springs.map(|s| s.1),
                    motor_spring_mode: motors.map(|m| m.0),
                    motor_spring: motors.map(|m| m.1),
                    motor_force_limits: motors.map(|m| m.2),
                    motor_torque_limits: motors.map(|m| m.3),
                    motor_state: [0; 6],
                    target_velocity: [0.0; 3],
                    target_angular_velocity: [0.0; 3],
                    target_position: [0.0; 3],
                    target_orientation: Quat::IDENTITY.to_array(),
                })
            }
            AnyConstraintSettings::Path(s) => {
                let (motor_spring_mode, motor_spring, motor_force_limits, motor_torque_limits) =
                    motor_parts(&s.position_motor_settings);
                JointDesc::Path(PathJoint {
                    path_position: v3(s.path_position),
                    path_rotation: s.path_rotation.to_array(),
                    path_fraction: s.path_fraction,
                    max_friction_force: s.max_friction_force,
                    rotation_constraint_type: index(&ROTATION_TYPES, s.rotation_constraint_type),
                    motor_spring_mode,
                    motor_spring,
                    motor_force_limits,
                    motor_torque_limits,
                    motor_state: 0,
                    target_velocity: 0.0,
                    target_path_fraction: 0.0,
                })
            }
            AnyConstraintSettings::Gear(s) => JointDesc::Gear(GearJoint {
                hinge1: pair(0),
                hinge2: pair(1),
                hinge_axis1: v3(s.hinge_axis1),
                hinge_axis2: v3(s.hinge_axis2),
                ratio: s.ratio,
            }),
            AnyConstraintSettings::RackAndPinion(s) => {
                JointDesc::RackAndPinion(RackAndPinionJoint {
                    hinge: pair(0),
                    slider: pair(1),
                    hinge_axis: v3(s.hinge_axis),
                    slider_axis: v3(s.slider_axis),
                    ratio: s.ratio,
                })
            }
            AnyConstraintSettings::Pulley(s) => JointDesc::Pulley(PulleyJoint {
                body_point1: r3(s.body_point1),
                fixed_point1: r3(s.fixed_point1),
                body_point2: r3(s.body_point2),
                fixed_point2: r3(s.fixed_point2),
                ratio: s.ratio,
                min_length: s.min_length,
                max_length: s.max_length,
            }),
            AnyConstraintSettings::User(_) => unreachable!("joints are built-in constraints"),
        };
        (desc, joint)
    }

    /// The constraint settings of this kind with the common settings of `j`; a path joint
    /// follows `path`. Fails for an out-of-range mode or type.
    pub(crate) fn settings(
        &self,
        j: &PhysicsJoint,
        path: Option<PathConstraintPathHermite>,
    ) -> Result<AnyConstraintSettings, String> {
        let common = ConstraintSettings {
            enabled: j.enabled,
            constraint_priority: j.priority,
            num_velocity_steps_override: j.num_velocity_steps_override,
            num_position_steps_override: j.num_position_steps_override,
            ..ConstraintSettings::default()
        };
        let space = pick(&SPACES, j.space, "space")?;
        Ok(match *self {
            JointDesc::Point(s) => PointConstraintSettings {
                common,
                space,
                point1: p3(s.point1),
                point2: p3(s.point2),
            }
            .into(),
            JointDesc::Distance(s) => DistanceConstraintSettings {
                common,
                space,
                point1: p3(s.point1),
                point2: p3(s.point2),
                min_distance: s.min_distance,
                max_distance: s.max_distance,
                limits_spring_settings: spring_of(s.limits_spring_mode, s.limits_spring)?,
            }
            .into(),
            JointDesc::Fixed(s) => FixedConstraintSettings {
                common,
                space,
                auto_detect_point: s.auto_detect_point,
                point1: p3(s.point1),
                axis_x1: a3(s.axis_x1),
                axis_y1: a3(s.axis_y1),
                point2: p3(s.point2),
                axis_x2: a3(s.axis_x2),
                axis_y2: a3(s.axis_y2),
            }
            .into(),
            JointDesc::Hinge(s) => HingeConstraintSettings {
                common,
                space,
                point1: p3(s.point1),
                hinge_axis1: a3(s.hinge_axis1),
                normal_axis1: a3(s.normal_axis1),
                point2: p3(s.point2),
                hinge_axis2: a3(s.hinge_axis2),
                normal_axis2: a3(s.normal_axis2),
                limits_min: s.limits_min,
                limits_max: s.limits_max,
                limits_spring_settings: spring_of(s.limits_spring_mode, s.limits_spring)?,
                max_friction_torque: s.max_friction_torque,
                motor_settings: motor_of((
                    s.motor_spring_mode,
                    s.motor_spring,
                    s.motor_force_limits,
                    s.motor_torque_limits,
                ))?,
            }
            .into(),
            JointDesc::Slider(s) => SliderConstraintSettings {
                common,
                space,
                auto_detect_point: s.auto_detect_point,
                point1: p3(s.point1),
                slider_axis1: a3(s.slider_axis1),
                normal_axis1: a3(s.normal_axis1),
                point2: p3(s.point2),
                slider_axis2: a3(s.slider_axis2),
                normal_axis2: a3(s.normal_axis2),
                limits_min: s.limits_min,
                limits_max: s.limits_max,
                limits_spring_settings: spring_of(s.limits_spring_mode, s.limits_spring)?,
                max_friction_force: s.max_friction_force,
                motor_settings: motor_of((
                    s.motor_spring_mode,
                    s.motor_spring,
                    s.motor_force_limits,
                    s.motor_torque_limits,
                ))?,
            }
            .into(),
            JointDesc::Cone(s) => ConeConstraintSettings {
                common,
                space,
                point1: p3(s.point1),
                twist_axis1: a3(s.twist_axis1),
                point2: p3(s.point2),
                twist_axis2: a3(s.twist_axis2),
                half_cone_angle: s.half_cone_angle,
            }
            .into(),
            JointDesc::SwingTwist(s) => SwingTwistConstraintSettings {
                common,
                space,
                position1: p3(s.position1),
                twist_axis1: a3(s.twist_axis1),
                plane_axis1: a3(s.plane_axis1),
                position2: p3(s.position2),
                twist_axis2: a3(s.twist_axis2),
                plane_axis2: a3(s.plane_axis2),
                swing_type: swing_type(s.swing_type)?,
                normal_half_cone_angle: s.normal_half_cone_angle,
                plane_half_cone_angle: s.plane_half_cone_angle,
                twist_min_angle: s.twist_min_angle,
                twist_max_angle: s.twist_max_angle,
                max_friction_torque: s.max_friction_torque,
                swing_motor_settings: motor_of((
                    s.swing_motor_spring_mode,
                    s.swing_motor_spring,
                    s.swing_motor_force_limits,
                    s.swing_motor_torque_limits,
                ))?,
                twist_motor_settings: motor_of((
                    s.twist_motor_spring_mode,
                    s.twist_motor_spring,
                    s.twist_motor_force_limits,
                    s.twist_motor_torque_limits,
                ))?,
            }
            .into(),
            JointDesc::SixDof(s) => {
                let mut springs = [SpringSettings::default(); 3];
                for (i, out) in springs.iter_mut().enumerate() {
                    *out = spring_of(s.limits_spring_mode[i], s.limits_spring[i])?;
                }
                let mut motors = [MotorSettings::default(); 6];
                for (i, out) in motors.iter_mut().enumerate() {
                    *out = motor_of((
                        s.motor_spring_mode[i],
                        s.motor_spring[i],
                        s.motor_force_limits[i],
                        s.motor_torque_limits[i],
                    ))?;
                }
                SixDofConstraintSettings {
                    common,
                    space,
                    position1: p3(s.position1),
                    axis_x1: a3(s.axis_x1),
                    axis_y1: a3(s.axis_y1),
                    position2: p3(s.position2),
                    axis_x2: a3(s.axis_x2),
                    axis_y2: a3(s.axis_y2),
                    max_friction: s.max_friction,
                    swing_type: swing_type(s.swing_type)?,
                    limit_min: s.limit_min,
                    limit_max: s.limit_max,
                    limits_spring_settings: springs,
                    motor_settings: motors,
                }
                .into()
            }
            JointDesc::Path(s) => PathConstraintSettings {
                common,
                path: Some(Arc::new(path.ok_or("a path joint needs a path blob")?)),
                path_position: a3(s.path_position),
                path_rotation: unit(s.path_rotation),
                path_fraction: s.path_fraction,
                max_friction_force: s.max_friction_force,
                position_motor_settings: motor_of((
                    s.motor_spring_mode,
                    s.motor_spring,
                    s.motor_force_limits,
                    s.motor_torque_limits,
                ))?,
                rotation_constraint_type: pick(
                    &ROTATION_TYPES,
                    s.rotation_constraint_type,
                    "rotation_constraint_type",
                )?,
            }
            .into(),
            JointDesc::Gear(s) => GearConstraintSettings {
                common,
                space,
                hinge_axis1: a3(s.hinge_axis1),
                hinge_axis2: a3(s.hinge_axis2),
                ratio: s.ratio,
            }
            .into(),
            JointDesc::RackAndPinion(s) => RackAndPinionConstraintSettings {
                common,
                space,
                hinge_axis: a3(s.hinge_axis),
                slider_axis: a3(s.slider_axis),
                ratio: s.ratio,
            }
            .into(),
            JointDesc::Pulley(s) => PulleyConstraintSettings {
                common,
                space,
                body_point1: p3(s.body_point1),
                fixed_point1: p3(s.fixed_point1),
                body_point2: p3(s.body_point2),
                fixed_point2: p3(s.fixed_point2),
                ratio: s.ratio,
                min_length: s.min_length,
                max_length: s.max_length,
            }
            .into(),
        })
    }

    /// The joint entities a gear or rack and pinion joint couples.
    fn coupled(&self) -> Option<[Option<Entity>; 2]> {
        match self {
            JointDesc::Gear(g) => Some([g.hinge1, g.hinge2]),
            JointDesc::RackAndPinion(r) => Some([r.hinge, r.slider]),
            _ => None,
        }
    }

    /// This joint with its inputs (motor states and targets) at their defaults: two joints with
    /// the same structure differ only in what [`JointDesc::apply_inputs`] sets.
    fn structure(mut self) -> JointDesc {
        match &mut self {
            JointDesc::Hinge(h) => {
                (h.motor_state, h.target_angular_velocity, h.target_angle) = (0, 0.0, 0.0)
            }
            JointDesc::Slider(s) => {
                (s.motor_state, s.target_velocity, s.target_position) = (0, 0.0, 0.0)
            }
            JointDesc::SwingTwist(s) => {
                (s.swing_motor_state, s.twist_motor_state) = (0, 0);
                (s.target_angular_velocity, s.target_orientation) = ([0.0; 3], [0.0; 4]);
            }
            JointDesc::SixDof(s) => {
                s.motor_state = [0; 6];
                (s.target_velocity, s.target_angular_velocity) = ([0.0; 3], [0.0; 3]);
                (s.target_position, s.target_orientation) = ([0.0; 3], [0.0; 4]);
            }
            JointDesc::Path(p) => {
                (p.motor_state, p.target_velocity, p.target_path_fraction) = (0, 0.0, 0.0)
            }
            _ => {}
        }
        self
    }

    /// Sets the motor states and targets of `c`, a constraint of this kind.
    fn apply_inputs(
        &self,
        c: &mut dyn luna_physics::constraints::Constraint,
    ) -> Result<(), String> {
        match self {
            JointDesc::Hinge(s) => {
                let h = c.downcast_mut::<HingeConstraint>().unwrap();
                h.set_motor_state(motor_state(s.motor_state)?);
                h.set_target_angular_velocity(s.target_angular_velocity);
                h.set_target_angle(s.target_angle);
            }
            JointDesc::Slider(s) => {
                let c = c.downcast_mut::<SliderConstraint>().unwrap();
                c.set_motor_state(motor_state(s.motor_state)?);
                c.set_target_velocity(s.target_velocity);
                c.set_target_position(s.target_position);
            }
            JointDesc::SwingTwist(s) => {
                let c = c.downcast_mut::<SwingTwistConstraint>().unwrap();
                c.set_swing_motor_state(motor_state(s.swing_motor_state)?);
                c.set_twist_motor_state(motor_state(s.twist_motor_state)?);
                c.set_target_angular_velocity_cs(a3(s.target_angular_velocity));
                c.set_target_orientation_cs(unit(s.target_orientation));
            }
            JointDesc::SixDof(s) => {
                let c = c.downcast_mut::<SixDofConstraint>().unwrap();
                for (axis, &state) in SixDofAxis::ALL.into_iter().zip(&s.motor_state) {
                    c.set_motor_state(axis, motor_state(state)?);
                }
                c.set_target_velocity_cs(a3(s.target_velocity));
                c.set_target_angular_velocity_cs(a3(s.target_angular_velocity));
                c.set_target_position_cs(a3(s.target_position));
                c.set_target_orientation_cs(unit(s.target_orientation));
            }
            JointDesc::Path(s) => {
                let c = c.downcast_mut::<PathConstraint>().unwrap();
                c.set_position_motor_state(motor_state(s.motor_state)?);
                c.set_target_velocity(s.target_velocity);
                c.set_target_path_fraction(s.target_path_fraction);
            }
            _ => {}
        }
        Ok(())
    }

    /// Writes the motor fields of `f` (`state`, `swing_state`, `twist_state`, `states`, the
    /// `target_*` fields) into this joint.
    fn set_motor(&mut self, f: &Fields) -> Result<(), String> {
        let state = |key: &str, i: u32| -> Result<u32, String> {
            Ok(index(&MOTOR_STATES, state_of(f, key, motor_state(i)?)?))
        };
        match self {
            JointDesc::Hinge(h) => {
                h.motor_state = state("state", h.motor_state)?;
                h.target_angular_velocity =
                    f.f32("target_angular_velocity", h.target_angular_velocity)?;
                h.target_angle = f.f32("target_angle", h.target_angle)?;
            }
            JointDesc::Slider(s) => {
                s.motor_state = state("state", s.motor_state)?;
                s.target_velocity = f.f32("target_velocity", s.target_velocity)?;
                s.target_position = f.f32("target_position", s.target_position)?;
            }
            JointDesc::SwingTwist(s) => {
                let both = state("state", s.swing_motor_state)?;
                let twist = if f.has("state") {
                    both
                } else {
                    s.twist_motor_state
                };
                s.swing_motor_state = state("swing_state", both)?;
                s.twist_motor_state = state("twist_state", twist)?;
                s.target_angular_velocity =
                    v3(f.vec3("target_angular_velocity", a3(s.target_angular_velocity))?);
                s.target_orientation = f
                    .quat("target_orientation", Quat::from_array(s.target_orientation))?
                    .to_array();
            }
            JointDesc::SixDof(s) => {
                if f.has("states") {
                    let st = f.object("states")?;
                    for (i, name) in AXES.iter().enumerate() {
                        let now = motor_state(s.motor_state[i])?;
                        s.motor_state[i] = index(&MOTOR_STATES, state_of(&st, name, now)?);
                    }
                    st.finish()?;
                }
                s.target_velocity = v3(f.vec3("target_velocity", a3(s.target_velocity))?);
                s.target_angular_velocity =
                    v3(f.vec3("target_angular_velocity", a3(s.target_angular_velocity))?);
                s.target_position = v3(f.vec3("target_position", a3(s.target_position))?);
                s.target_orientation = f
                    .quat("target_orientation", Quat::from_array(s.target_orientation))?
                    .to_array();
            }
            JointDesc::Path(p) => {
                p.motor_state = state("state", p.motor_state)?;
                p.target_velocity = f.f32("target_velocity", p.target_velocity)?;
                p.target_path_fraction = f.f32("target_path_fraction", p.target_path_fraction)?;
            }
            other => return Err(format!("a {} joint has no motor", other.name())),
        }
        Ok(())
    }

    /// The motor states and targets, as [`set_joint_motor`] takes them.
    fn motor_json(&self) -> Value {
        let name = |i: u32| MOTOR_STATES.get(i as usize).map_or("off", |s| s.0);
        match self {
            JointDesc::Hinge(h) => {
                json!({"state": name(h.motor_state), "target_angular_velocity": h.target_angular_velocity, "target_angle": h.target_angle})
            }
            JointDesc::Slider(s) => {
                json!({"state": name(s.motor_state), "target_velocity": s.target_velocity, "target_position": s.target_position})
            }
            JointDesc::SwingTwist(s) => {
                json!({"swing_state": name(s.swing_motor_state), "twist_state": name(s.twist_motor_state),
                    "target_angular_velocity": s.target_angular_velocity, "target_orientation": s.target_orientation})
            }
            JointDesc::SixDof(s) => {
                let states: serde_json::Map<String, Value> = AXES
                    .iter()
                    .zip(s.motor_state)
                    .map(|(n, m)| (n.to_string(), json!(name(m))))
                    .collect();
                json!({"states": states, "target_velocity": s.target_velocity,
                    "target_angular_velocity": s.target_angular_velocity,
                    "target_position": s.target_position, "target_orientation": s.target_orientation})
            }
            JointDesc::Path(p) => {
                json!({"state": name(p.motor_state), "target_velocity": p.target_velocity, "target_path_fraction": p.target_path_fraction})
            }
            _ => Value::Null,
        }
    }
}

/// `path` in the format of [`PATH_BLOB`]: `looping` as a little-endian u32, then per point its
/// position, tangent and normal as nine little-endian f32.
pub fn path_bytes(path: &PathConstraintPathHermite) -> Vec<u8> {
    use luna_physics::constraints::PathConstraintPath;
    let mut out = (path.is_looping() as u32).to_le_bytes().to_vec();
    for p in path.points() {
        for v in [p.position, p.tangent, p.normal] {
            out.extend(v.to_array().iter().flat_map(|f| f.to_le_bytes()));
        }
    }
    out
}

/// Reads a path written by [`path_bytes`]; fails on fewer than two points or a cut-off point.
pub fn path_from_bytes(bytes: &[u8]) -> Result<PathConstraintPathHermite, String> {
    let bad =
        || "a path blob holds a u32 looping flag and at least two points of 9 f32".to_string();
    let (head, rest) = bytes.split_at_checked(4).ok_or_else(bad)?;
    if rest.len() % 36 != 0 || rest.len() < 72 {
        return Err(bad());
    }
    let looping = u32::from_le_bytes(head.try_into().unwrap());
    let f = |c: &[u8]| f32::from_le_bytes(c.try_into().unwrap());
    let mut path = PathConstraintPathHermite::new();
    for p in rest.chunks(36) {
        let v: Vec<f32> = p.chunks(4).map(f).collect();
        path.add_point(
            Vec3A::new(v[0], v[1], v[2]),
            Vec3A::new(v[3], v[4], v[5]),
            Vec3A::new(v[6], v[7], v[8]),
        );
    }
    path.set_is_looping(looping != 0);
    Ok(path)
}

/// A path as `{points: [{position, tangent, normal}], looping}`.
pub(crate) fn path_from_json(v: &Value) -> Result<PathConstraintPathHermite, String> {
    let p = Fields::new(Some(v), "path")?;
    let path = path_from_fields(&p, "path")?;
    p.finish()?;
    Ok(path)
}

pub(crate) fn path_json(path: &PathConstraintPathHermite) -> Value {
    use luna_physics::constraints::PathConstraintPath;
    let points: Vec<Value> = path
        .points()
        .iter()
        .map(|p| json!({"position": v3(p.position), "tangent": v3(p.tangent), "normal": v3(p.normal)}))
        .collect();
    json!({"points": points, "looping": path.is_looping()})
}

/// A live or waiting joint: the components its constraint was last made or edited from.
pub(crate) struct Joint {
    /// `None` while detached or invalid.
    pub id: Option<ConstraintId>,
    /// Its bodies' states when the constraint was made.
    pub made_at: Vec<u8>,
    joint: PhysicsJoint,
    desc: Option<JointDesc>,
    status: u32,
    error: String,
}

/// Where sync-in stopped reading the change logs of `PhysicsJoint`, the kind components (in
/// [`JOINT_TYPES`] order) and [`PATH_BLOB`], with the flags other syncs raise for joints.
#[derive(Default)]
pub(crate) struct JointSync {
    cursors: Option<Vec<ChangeCursor>>,
    /// Constraints were removed with their bodies: some joints may have lost theirs.
    pub lost: bool,
    /// Bodies were created: detached joints may attach.
    pub bodies_added: bool,
}

fn track(registry: &mut Registry) -> Vec<ChangeCursor> {
    let mut ids = vec![registry.register::<PhysicsJoint>()];
    ids.extend(JointDesc::register(registry));
    let mut cursors: Vec<ChangeCursor> = ids
        .into_iter()
        .map(|id| registry.track_changes(id))
        .collect();
    let path = registry.register_blob(PATH_BLOB);
    cursors.push(registry.track_blob_changes(path));
    cursors
}

/// The entities the logs name since the cursors, and those of the path blob log; `None` when a
/// log dropped entries.
fn read_logs(
    registry: &Registry,
    cursors: &mut [ChangeCursor],
) -> Option<(Vec<Entity>, Vec<Entity>)> {
    let (last, rest) = cursors.split_last_mut().unwrap();
    let mut changed = Vec::new();
    let mut lost = false;
    for c in rest {
        match registry.read_changes(c) {
            Some(log) => changed.extend_from_slice(log),
            None => lost = true,
        }
    }
    let paths = registry.read_changes(last).map(<[Entity]>::to_vec);
    (!lost).then_some(())?;
    let paths = paths?;
    changed.extend_from_slice(&paths);
    Some((changed, paths))
}

fn sorted(mut v: Vec<Entity>) -> Vec<Entity> {
    v.sort_unstable_by_key(|e| e.to_bits());
    v.dedup();
    v
}

/// Creates, edits and removes constraints from the joint components that changed since the last
/// sync-in, in entity order (gears and racks after the joints they couple). Runs after bodies
/// were synced; looks at no joint when nothing changed.
pub(crate) fn sync_in(registry: &mut Registry, physics: &mut Physics) {
    let sync = &mut physics.objects.joint_sync;
    let logged = match &mut sync.cursors {
        Some(c) => read_logs(registry, c),
        None => {
            sync.cursors = Some(track(registry));
            None
        }
    };
    let (mut dirty, paths) = match logged {
        Some(found) => found,
        None => {
            let mut all: Vec<Entity> = physics.objects.joints.keys().copied().collect();
            registry
                .query::<(Entity, &PhysicsJoint)>()
                .for_each(registry, |(e, _)| all.push(e));
            (all.clone(), all)
        }
    };
    let joints = &physics.objects.joints;
    if std::mem::take(&mut physics.objects.joint_sync.lost) {
        let live = |id: Option<ConstraintId>| {
            id.is_some_and(|id| physics.world.constraints().contains(id))
        };
        dirty.extend(
            joints
                .iter()
                .filter(|(_, j)| j.status == JointState::LIVE && !live(j.id))
                .map(|(&e, _)| e),
        );
    }
    if std::mem::take(&mut physics.objects.joint_sync.bodies_added) {
        let waiting = joints
            .iter()
            .filter(|(_, j)| j.status == JointState::DETACHED);
        dirty.extend(waiting.map(|(&e, _)| e));
    }
    if dirty.is_empty() {
        return;
    }
    let paths = sorted(paths);
    let couples = |registry: &Registry, e: Entity| {
        registry.get::<GearJoint>(e).is_some() || registry.get::<RackAndPinionJoint>(e).is_some()
    };
    let (couplers, first): (Vec<Entity>, Vec<Entity>) = sorted(dirty)
        .into_iter()
        .partition(|&e| couples(registry, e));
    let mut remade = Vec::new();
    for e in first {
        if sync_joint(
            registry,
            physics,
            e,
            paths
                .binary_search_by_key(&e.to_bits(), |p| p.to_bits())
                .is_ok(),
        ) {
            remade.push(e);
        }
    }
    // Gears and racks hold their coupled joints' constraints: make them again with them.
    let mut couplers = couplers;
    if !remade.is_empty() {
        couplers.extend(physics.objects.joints.iter().filter_map(|(&e, j)| {
            let refs = j.desc.as_ref()?.coupled()?;
            refs.iter()
                .flatten()
                .any(|r| remade.contains(r))
                .then_some(e)
        }));
    }
    for e in sorted(couplers) {
        sync_joint(registry, physics, e, true);
    }
}

fn same_but_enabled(a: &PhysicsJoint, b: &PhysicsJoint) -> bool {
    PhysicsJoint {
        enabled: true,
        ..*a
    } == PhysicsJoint {
        enabled: true,
        ..*b
    }
}

fn tagged(registry: &Registry, e: Entity) -> bool {
    registry.get::<Prefab>(e).is_some() || registry.get::<Disabled>(e).is_some()
}

/// Brings the constraint of `e` in line with its components; `remake` makes it again even when
/// only inputs changed. True when the constraint was made, removed or replaced.
fn sync_joint(registry: &mut Registry, physics: &mut Physics, e: Entity, remake: bool) -> bool {
    let wanted = registry
        .get::<PhysicsJoint>(e)
        .copied()
        .filter(|_| !tagged(registry, e));
    let Some(pj) = wanted else {
        let Some(j) = physics.objects.joints.remove(&e) else {
            return false;
        };
        if registry.contains(e) && registry.get::<JointState>(e).is_some() {
            registry.remove::<JointState>(e);
        }
        return j
            .id
            .and_then(|id| physics.world.remove_constraint(id))
            .is_some();
    };
    let desc = JointDesc::of(registry, e);
    // Inputs and `enabled` are applied to the constraint in place.
    if let (Some(j), Ok(Some(desc))) = (physics.objects.joints.get_mut(&e), &desc)
        && let Some(id) = j.id
        && !remake
        && same_but_enabled(&j.joint, &pj)
        && j.desc.map(JointDesc::structure) == Some(desc.structure())
        && let Some(c) = physics.world.constraint_mut(id)
    {
        c.set_enabled(pj.enabled);
        let applied = desc.apply_inputs(c);
        physics.world.activate_constraint(id);
        if applied.is_ok() {
            (j.joint, j.desc) = (pj, Some(*desc));
            return false;
        }
    }
    let old = physics.objects.joints.remove(&e);
    if let Some(id) = old.as_ref().and_then(|j| j.id) {
        physics.world.remove_constraint(id);
    }
    let desc =
        desc.and_then(|d| d.ok_or_else(|| "the entity holds no joint kind component".into()));
    let made = match &desc {
        Ok(d) => make(registry, physics, e, &pj, d),
        Err(msg) => Err((JointState::INVALID, msg.clone())),
    };
    let (id, made_at, status, error) = match made {
        Ok((id, made_at)) => (Some(id), made_at, JointState::LIVE, String::new()),
        Err((status, error)) => (None, Vec::new(), status, error),
    };
    let was = old.as_ref().map_or(0, |j| j.status);
    if status != JointState::LIVE
        && (status != was || old.as_ref().is_some_and(|j| j.error != error))
    {
        log::warn!("luna.physics: joint {e:?} has no constraint: {error}");
    }
    if registry.get::<JointState>(e).map(|s| s.status) != Some(status) {
        registry.insert(e, (JointState { status },));
    }
    physics.objects.joints.insert(
        e,
        Joint {
            id,
            made_at,
            joint: pj,
            desc: desc.ok(),
            status,
            error,
        },
    );
    old.and_then(|j| j.id).is_some() || id.is_some()
}

/// The body of `e`, or the world for none; `Err` when the entity has no live body.
fn body_of(registry: &Registry, physics: &Physics, e: Option<Entity>) -> Result<BodyId, String> {
    let Some(e) = e else {
        return Ok(BodyId::INVALID);
    };
    let id = entity_body(registry, e)?;
    physics
        .world
        .body(id)
        .map(|_| id)
        .ok_or_else(|| format!("entity {} has no physics body", e.to_bits()))
}

/// Makes the constraint of joint `e` and adds it to the world, or says why it cannot.
fn make(
    registry: &Registry,
    physics: &mut Physics,
    e: Entity,
    pj: &PhysicsJoint,
    desc: &JointDesc,
) -> Result<(ConstraintId, Vec<u8>), (u32, String)> {
    let invalid = |m: String| (JointState::INVALID, m);
    let detached = |m: String| (JointState::DETACHED, m);
    let body2 = pj
        .body2
        .ok_or_else(|| invalid("`body2` names no entity".into()))?;
    let b1 = body_of(registry, physics, pj.body1).map_err(detached)?;
    let b2 = body_of(registry, physics, Some(body2)).map_err(detached)?;
    if b1 == b2 {
        return Err(invalid("a joint needs two different bodies".into()));
    }
    let path = match desc {
        JointDesc::Path(_) => {
            let bytes = registry
                .blob_id(PATH_BLOB)
                .and_then(|b| registry.blob(e, b))
                .ok_or_else(|| invalid(format!("a path joint needs the blob {PATH_BLOB}")))?;
            Some(path_from_bytes(bytes).map_err(invalid)?)
        }
        _ => None,
    };
    let s = desc.settings(pj, path).map_err(invalid)?;
    let coupled = match desc.coupled() {
        None | Some([None, None]) => Vec::new(),
        Some([Some(a), Some(b)]) => [a, b]
            .iter()
            .map(|r| {
                physics
                    .objects
                    .joints
                    .get(r)
                    .and_then(|j| j.id)
                    .ok_or_else(|| detached(format!("joint {} has no constraint", r.to_bits())))
            })
            .collect::<Result<_, _>>()?,
        Some(_) => {
            return Err(invalid(format!(
                "a {} joint names both joints it couples or neither",
                desc.name()
            )));
        }
    };
    let made_at = crate::state::joint_bodies(physics, e, [b1, b2]);
    let w = &mut physics.world;
    let mut c = match (w.body_or_world(b1), w.body_or_world(b2)) {
        (Some(x), Some(y)) if !x.is_soft_body() && !y.is_soft_body() => s.create(x, y),
        _ => return Err(invalid("joints connect rigid bodies only".into())),
    };
    couple(w, &mut *c, &coupled).map_err(invalid)?;
    desc.apply_inputs(&mut *c).map_err(invalid)?;
    let id = w.add_constraint(c);
    w.activate_constraint(id);
    Ok((id, made_at))
}

/// Hands a gear or rack its coupled hinges and slider.
fn couple(
    w: &luna_physics::world::PhysicsWorld,
    c: &mut dyn luna_physics::constraints::Constraint,
    coupled: &[ConstraintId],
) -> Result<(), String> {
    let [a, b] = coupled else { return Ok(()) };
    let bad =
        || "a gear couples two hinge joints, a rack and pinion a hinge and a slider".to_string();
    if let Some(g) = c.downcast_mut::<GearConstraint>() {
        let h1 = w.constraint_as::<HingeConstraint>(*a).ok_or_else(bad)?;
        let h2 = w.constraint_as::<HingeConstraint>(*b).ok_or_else(bad)?;
        g.set_constraints(h1, h2);
    } else if let Some(r) = c.downcast_mut::<RackAndPinionConstraint>() {
        let h = w.constraint_as::<HingeConstraint>(*a).ok_or_else(bad)?;
        let s = w.constraint_as::<SliderConstraint>(*b).ok_or_else(bad)?;
        r.set_constraints(h, s);
    }
    Ok(())
}

fn running(registry: &Registry) -> Result<(), String> {
    crate::physics_of(registry)
        .map(|_| ())
        .ok_or_else(|| "luna.physics is not running".into())
}

fn not_a_joint(e: Entity) -> String {
    format!("entity {} is not a joint", e.to_bits())
}

/// The components of joint `e`.
fn joint_of(registry: &Registry, e: Entity) -> Result<(PhysicsJoint, JointDesc), String> {
    let pj = *registry
        .get::<PhysicsJoint>(e)
        .ok_or_else(|| not_a_joint(e))?;
    let desc = JointDesc::of(registry, e)?.ok_or_else(|| not_a_joint(e))?;
    Ok((pj, desc))
}

/// Spawns a joint of `kind` between the bodies of `body1` (`None`: the world) and `body2` from
/// JSON settings (the fields of Jolt's `<Type>ConstraintSettings` in snake case; common: `space`
/// world or local, `enabled`, `priority`, the step overrides; the second point and axes default
/// to the first) and makes its constraint at once. Fails,
/// leaving nothing, for bad settings or bodies.
pub fn create_joint(
    registry: &mut Registry,
    kind: &str,
    body1: Option<Entity>,
    body2: Entity,
    settings: Option<&Value>,
) -> Result<Entity, String> {
    running(registry)?;
    let (s, coupled, path) = parse_json(kind, settings)?;
    let (desc, joint) = JointDesc::from_settings(&s, &coupled);
    let e = registry.spawn((PhysicsJoint {
        body1,
        body2: Some(body2),
        ..joint
    },));
    desc.insert(registry, e);
    if let Some(path) = path {
        let blob = registry.register_blob(PATH_BLOB);
        registry.set_blob(e, blob, path_bytes(&path));
    }
    crate::sync_in(registry);
    let made = crate::physics_of(registry)
        .unwrap()
        .objects
        .joints
        .get(&e)
        .map(|j| (j.status, j.error.clone()));
    match made {
        Some((status, _)) if status == JointState::LIVE => Ok(e),
        j => {
            let error = j.map_or_else(String::new, |j| j.1);
            registry.despawn(e);
            crate::sync_in(registry);
            Err(error)
        }
    }
}

/// Despawns joint `entity`, removing its constraint; the bodies stay.
pub fn remove_joint(registry: &mut Registry, entity: Entity) -> Result<(), String> {
    running(registry)?;
    joint_of(registry, entity)?;
    registry.despawn(entity);
    crate::sync_in(registry);
    Ok(())
}

/// Turns a joint on or off through its `PhysicsJoint`, waking its bodies.
pub fn set_joint_enabled(
    registry: &mut Registry,
    entity: Entity,
    enabled: bool,
) -> Result<(), String> {
    running(registry)?;
    joint_of(registry, entity)?;
    registry.get_mut::<PhysicsJoint>(entity).unwrap().enabled = enabled;
    crate::sync_in(registry);
    Ok(())
}

fn state_of(f: &Fields, key: &str, default: MotorState) -> Result<MotorState, String> {
    f.choice(key, default, &MOTOR_STATES)
}

/// Writes motor states and targets of a hinge, slider, swing twist, six DOF or path joint from
/// JSON (`state` off, velocity, position or position_and_velocity; `swing_state`, `twist_state`;
/// six DOF `states` by axis; the component's `target_*` fields) into its component and applies
/// them. Returns the
/// motor as it is now.
pub fn set_joint_motor(
    registry: &mut Registry,
    entity: Entity,
    args: &Value,
) -> Result<Value, String> {
    running(registry)?;
    let (_, mut desc) = joint_of(registry, entity)?;
    let f = Fields::new(Some(args), "")?;
    f.get("entity");
    desc.set_motor(&f)?;
    f.finish()?;
    desc.insert(registry, entity);
    crate::sync_in(registry);
    Ok(desc.motor_json())
}

/// A joint as JSON: type, bodies, enabled, status, motor and, while the
/// constraint exists, its lambdas and the current angle (hinge), position (slider), path
/// fraction (path) or rope length (pulley).
pub fn joint_info(registry: &mut Registry, entity: Entity) -> Result<Value, String> {
    running(registry)?;
    let (pj, desc) = joint_of(registry, entity)?;
    let status = registry.get::<JointState>(entity).map_or(0, |s| s.status);
    let mut physics = crate::physics_of_mut(registry).unwrap();
    let id = physics.objects.joints.get(&entity).and_then(|j| j.id);
    let w = &mut physics.world;
    let (mut lambdas, mut current, mut active) = (Value::Null, None, false);
    if let Some(id) = id
        && let Some(c) = w.constraint(id)
    {
        (lambdas, active) = (lambdas_json(c), c.is_active());
        current = match c.sub_type() {
            ConstraintSubType::Hinge => w.with_constraint::<HingeConstraint, _>(
                id,
                |h, b1, b2| json!({"angle": h.current_angle(b1, b2)}),
            ),
            ConstraintSubType::Slider => w.with_constraint::<SliderConstraint, _>(
                id,
                |s, b1, b2| json!({"position": s.current_position(b1, b2)}),
            ),
            ConstraintSubType::Path => w
                .constraint_as::<PathConstraint>(id)
                .map(|p| json!({"path_fraction": p.path_fraction()})),
            ConstraintSubType::Pulley => w
                .constraint_as::<PulleyConstraint>(id)
                .map(|p| json!({"length": p.current_length()})),
            _ => None,
        };
    }
    let bits = |e: Option<Entity>| e.map_or(0, Entity::to_bits);
    Ok(json!({
        "entity": entity.to_bits(),
        "type": desc.name(),
        "body1": bits(pj.body1),
        "body2": bits(pj.body2),
        "enabled": pj.enabled,
        "status": status_name(status),
        "active": active,
        "lambdas": lambdas,
        "motor": desc.motor_json(),
        "current": current.unwrap_or(Value::Null),
    }))
}

fn status_name(status: u32) -> &'static str {
    match status {
        JointState::LIVE => "live",
        JointState::DETACHED => "detached",
        JointState::INVALID => "invalid",
        _ => "pending",
    }
}

/// Every joint entity: entity, type, bodies, enabled flag and status, in entity order.
pub fn list_joints(registry: &mut Registry) -> Result<Vec<Value>, String> {
    running(registry)?;
    let mut found = Vec::new();
    registry
        .query::<(Entity, &PhysicsJoint)>()
        .for_each(registry, |(e, pj)| found.push((e, *pj)));
    found.sort_unstable_by_key(|(e, _)| e.to_bits());
    let bits = |e: Option<Entity>| e.map_or(0, Entity::to_bits);
    Ok(found
        .into_iter()
        .map(|(e, pj)| {
            let kind = JointDesc::of(registry, e).ok().flatten().map(|d| d.name());
            let status = registry.get::<JointState>(e).map_or(0, |s| s.status);
            json!({"entity": e.to_bits(), "type": kind, "body1": bits(pj.body1), "body2": bits(pj.body2),
                "enabled": pj.enabled, "status": status_name(status)})
        })
        .collect())
}

const SPACES: [(&str, ConstraintSpace); 2] = [
    ("world", ConstraintSpace::WorldSpace),
    ("local", ConstraintSpace::LocalToBodyCom),
];

const MOTOR_STATES: [(&str, MotorState); 4] = [
    ("off", MotorState::Off),
    ("velocity", MotorState::Velocity),
    ("position", MotorState::Position),
    ("position_and_velocity", MotorState::PositionAndVelocity),
];

const SWING_TYPES: [(&str, SwingType); 2] =
    [("cone", SwingType::Cone), ("pyramid", SwingType::Pyramid)];

const AXES: [&str; 6] = [
    "translation_x",
    "translation_y",
    "translation_z",
    "rotation_x",
    "rotation_y",
    "rotation_z",
];

fn spring(f: &Fields, key: &str, default: SpringSettings) -> Result<SpringSettings, String> {
    if !f.has(key) {
        return Ok(default);
    }
    let s = f.object(key)?;
    let out = SpringSettings::new(
        s.choice(
            "mode",
            default.mode,
            &[
                ("frequency_and_damping", SpringMode::FrequencyAndDamping),
                ("stiffness_and_damping", SpringMode::StiffnessAndDamping),
                (
                    "mass_normalized_stiffness_and_damping",
                    SpringMode::MassNormalizedStiffnessAndDamping,
                ),
            ],
        )?,
        s.f32("frequency_or_stiffness", default.frequency_or_stiffness)?,
        s.f32("damping", default.damping)?,
    );
    s.finish()?;
    Ok(out)
}

fn motor(f: &Fields, key: &str, default: MotorSettings) -> Result<MotorSettings, String> {
    if !f.has(key) {
        return Ok(default);
    }
    let m = f.object(key)?;
    let out = MotorSettings {
        spring_settings: spring(&m, "spring", default.spring_settings)?,
        min_force_limit: m.f32("min_force_limit", default.min_force_limit)?,
        max_force_limit: m.f32("max_force_limit", default.max_force_limit)?,
        min_torque_limit: m.f32("min_torque_limit", default.min_torque_limit)?,
        max_torque_limit: m.f32("max_torque_limit", default.max_torque_limit)?,
    };
    m.finish()?;
    Ok(out)
}

fn common(f: &Fields) -> Result<ConstraintSettings, String> {
    let d = ConstraintSettings::default();
    Ok(ConstraintSettings {
        enabled: f.bool("enabled", d.enabled)?,
        constraint_priority: f.u32("priority", d.constraint_priority)?,
        num_velocity_steps_override: f.u32("num_velocity_steps_override", 0)?,
        num_position_steps_override: f.u32("num_position_steps_override", 0)?,
        ..d
    })
}

/// A point pair: `key1`, and `key2` defaulting to `key1` (the same world point).
fn points(f: &Fields, key1: &str, key2: &str) -> Result<(RVec3, RVec3), String> {
    let p1 = f.rvec3(key1, RVec3::ZERO)?;
    Ok((p1, f.rvec3(key2, p1)?))
}

/// An axis pair: `key1`, and `key2` defaulting to `key1`.
fn axes(f: &Fields, key1: &str, key2: &str, default: Vec3A) -> Result<(Vec3A, Vec3A), String> {
    let a1 = f.axis(key1, default)?;
    Ok((a1, f.axis(key2, a1)?))
}

fn six<const N: usize>(f: &Fields, key: &str, default: [f32; N]) -> Result<[f32; N], String> {
    f.floats(key, default)
}

/// Settings of joint `kind` from its JSON fields (Jolt's field names in snake case; the second
/// point and axes default to the first). Gear and rack and pinion joints also name the joints
/// they couple, returned as the second value.
pub(crate) fn settings_from_json(
    kind: &str,
    v: Option<&Value>,
) -> Result<(AnyConstraintSettings, Vec<Entity>), String> {
    parse_json(kind, v).map(|(s, coupled, _)| (s, coupled))
}

type Parsed = (
    AnyConstraintSettings,
    Vec<Entity>,
    Option<PathConstraintPathHermite>,
);

/// [`settings_from_json`], plus a path joint's path.
fn parse_json(kind: &str, v: Option<&Value>) -> Result<Parsed, String> {
    let f = Fields::new(v, "settings")?;
    let common = common(&f)?;
    let space = f.choice("space", ConstraintSpace::WorldSpace, &SPACES)?;
    let mut coupled = Vec::new();
    let mut hermite = None;
    let joint_ref = |key: &str| -> Result<Option<Entity>, String> {
        match f.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_u64()
                .and_then(Entity::from_bits)
                .map(Some)
                .ok_or_else(|| format!("`settings.{key}` must be a joint entity")),
        }
    };
    let s: AnyConstraintSettings = match kind {
        "point" => {
            let (point1, point2) = points(&f, "point1", "point2")?;
            PointConstraintSettings {
                common,
                space,
                point1,
                point2,
            }
            .into()
        }
        "distance" => {
            let d = DistanceConstraintSettings::default();
            let point1 = f.rvec3("point1", RVec3::ZERO)?;
            DistanceConstraintSettings {
                common,
                space,
                point1,
                point2: f.rvec3("point2", point1)?,
                min_distance: f.f32("min_distance", d.min_distance)?,
                max_distance: f.f32("max_distance", d.max_distance)?,
                limits_spring_settings: spring(&f, "limits_spring", d.limits_spring_settings)?,
            }
            .into()
        }
        "fixed" => {
            let (point1, point2) = points(&f, "point1", "point2")?;
            let (axis_x1, axis_x2) = axes(&f, "axis_x1", "axis_x2", Vec3A::X)?;
            let (axis_y1, axis_y2) = axes(&f, "axis_y1", "axis_y2", Vec3A::Y)?;
            FixedConstraintSettings {
                common,
                space,
                auto_detect_point: f.bool("auto_detect_point", false)?,
                point1,
                axis_x1,
                axis_y1,
                point2,
                axis_x2,
                axis_y2,
            }
            .into()
        }
        "hinge" => {
            let d = HingeConstraintSettings::default();
            let (point1, point2) = points(&f, "point1", "point2")?;
            let (hinge_axis1, hinge_axis2) = axes(&f, "hinge_axis1", "hinge_axis2", d.hinge_axis1)?;
            let (normal_axis1, normal_axis2) =
                axes(&f, "normal_axis1", "normal_axis2", d.normal_axis1)?;
            HingeConstraintSettings {
                common,
                space,
                point1,
                hinge_axis1,
                normal_axis1,
                point2,
                hinge_axis2,
                normal_axis2,
                limits_min: f.f32("limits_min", d.limits_min)?,
                limits_max: f.f32("limits_max", d.limits_max)?,
                limits_spring_settings: spring(&f, "limits_spring", d.limits_spring_settings)?,
                max_friction_torque: f.f32("max_friction_torque", d.max_friction_torque)?,
                motor_settings: motor(&f, "motor", d.motor_settings)?,
            }
            .into()
        }
        "slider" => {
            let d = SliderConstraintSettings::default();
            let (point1, point2) = points(&f, "point1", "point2")?;
            let (slider_axis1, slider_axis2) =
                axes(&f, "slider_axis1", "slider_axis2", d.slider_axis1)?;
            let (normal_axis1, normal_axis2) =
                axes(&f, "normal_axis1", "normal_axis2", d.normal_axis1)?;
            SliderConstraintSettings {
                common,
                space,
                auto_detect_point: f.bool("auto_detect_point", false)?,
                point1,
                slider_axis1,
                normal_axis1,
                point2,
                slider_axis2,
                normal_axis2,
                limits_min: f.f32("limits_min", d.limits_min)?,
                limits_max: f.f32("limits_max", d.limits_max)?,
                limits_spring_settings: spring(&f, "limits_spring", d.limits_spring_settings)?,
                max_friction_force: f.f32("max_friction_force", d.max_friction_force)?,
                motor_settings: motor(&f, "motor", d.motor_settings)?,
            }
            .into()
        }
        "cone" => {
            let d = ConeConstraintSettings::default();
            let (point1, point2) = points(&f, "point1", "point2")?;
            let (twist_axis1, twist_axis2) = axes(&f, "twist_axis1", "twist_axis2", d.twist_axis1)?;
            ConeConstraintSettings {
                common,
                space,
                point1,
                twist_axis1,
                point2,
                twist_axis2,
                half_cone_angle: f.f32("half_cone_angle", d.half_cone_angle)?,
            }
            .into()
        }
        "swing_twist" => {
            let d = SwingTwistConstraintSettings::default();
            let (position1, position2) = points(&f, "position1", "position2")?;
            let (twist_axis1, twist_axis2) = axes(&f, "twist_axis1", "twist_axis2", d.twist_axis1)?;
            let (plane_axis1, plane_axis2) = axes(&f, "plane_axis1", "plane_axis2", d.plane_axis1)?;
            SwingTwistConstraintSettings {
                common,
                space,
                position1,
                twist_axis1,
                plane_axis1,
                position2,
                twist_axis2,
                plane_axis2,
                swing_type: f.choice("swing_type", d.swing_type, &SWING_TYPES)?,
                normal_half_cone_angle: f
                    .f32("normal_half_cone_angle", d.normal_half_cone_angle)?,
                plane_half_cone_angle: f.f32("plane_half_cone_angle", d.plane_half_cone_angle)?,
                twist_min_angle: f.f32("twist_min_angle", d.twist_min_angle)?,
                twist_max_angle: f.f32("twist_max_angle", d.twist_max_angle)?,
                max_friction_torque: f.f32("max_friction_torque", d.max_friction_torque)?,
                swing_motor_settings: motor(&f, "swing_motor", d.swing_motor_settings)?,
                twist_motor_settings: motor(&f, "twist_motor", d.twist_motor_settings)?,
            }
            .into()
        }
        "six_dof" => {
            let d = SixDofConstraintSettings::default();
            let (position1, position2) = points(&f, "position1", "position2")?;
            let (axis_x1, axis_x2) = axes(&f, "axis_x1", "axis_x2", Vec3A::X)?;
            let (axis_y1, axis_y2) = axes(&f, "axis_y1", "axis_y2", Vec3A::Y)?;
            let mut s = SixDofConstraintSettings {
                common,
                space,
                position1,
                axis_x1,
                axis_y1,
                position2,
                axis_x2,
                axis_y2,
                max_friction: six(&f, "max_friction", d.max_friction)?,
                swing_type: f.choice("swing_type", d.swing_type, &SWING_TYPES)?,
                limit_min: six(&f, "limit_min", d.limit_min)?,
                limit_max: six(&f, "limit_max", d.limit_max)?,
                ..d
            };
            // `fixed` lists axes that may not move at all, `free` axes without limits.
            for (key, fixed) in [("fixed", true), ("free", false)] {
                let Some(list) = f.get(key) else { continue };
                let names = list
                    .as_array()
                    .ok_or_else(|| format!("`settings.{key}` must be a list of axis names"))?;
                for n in names {
                    let axis = n
                        .as_str()
                        .and_then(|n| AXES.iter().position(|a| *a == n))
                        .ok_or_else(|| {
                            format!("`settings.{key}` names axes: {}", AXES.join(", "))
                        })?;
                    let axis = SixDofAxis::ALL[axis];
                    if fixed {
                        s.make_fixed_axis(axis);
                    } else {
                        s.make_free_axis(axis);
                    }
                }
            }
            if let Some(m) = f.get("motors") {
                let m = Fields::new(Some(m), "settings.motors")?;
                for (i, name) in AXES.iter().enumerate() {
                    s.motor_settings[i] = motor(&m, name, s.motor_settings[i])?;
                }
                m.finish()?;
            }
            s.into()
        }
        "path" => {
            let d = PathConstraintSettings::default();
            let p = f.object("path")?;
            let path = path_from_fields(&p, "settings.path")?;
            p.finish()?;
            hermite = Some(path.clone());
            PathConstraintSettings {
                common,
                path: Some(Arc::new(path)),
                path_position: f.vec3("path_position", d.path_position)?,
                path_rotation: f.quat("path_rotation", d.path_rotation)?,
                path_fraction: f.f32("path_fraction", d.path_fraction)?,
                max_friction_force: f.f32("max_friction_force", d.max_friction_force)?,
                position_motor_settings: motor(&f, "position_motor", d.position_motor_settings)?,
                rotation_constraint_type: f.choice(
                    "rotation_constraint_type",
                    d.rotation_constraint_type,
                    &ROTATION_TYPES,
                )?,
            }
            .into()
        }
        "gear" => {
            let d = GearConstraintSettings::default();
            coupled.extend(joint_ref("hinge1")?);
            coupled.extend(joint_ref("hinge2")?);
            GearConstraintSettings {
                common,
                space,
                hinge_axis1: f.axis("hinge_axis1", d.hinge_axis1)?,
                hinge_axis2: f.axis("hinge_axis2", d.hinge_axis2)?,
                ratio: f.f32("ratio", d.ratio)?,
            }
            .into()
        }
        "rack_and_pinion" => {
            let d = RackAndPinionConstraintSettings::default();
            coupled.extend(joint_ref("hinge")?);
            coupled.extend(joint_ref("slider")?);
            RackAndPinionConstraintSettings {
                common,
                space,
                hinge_axis: f.axis("hinge_axis", d.hinge_axis)?,
                slider_axis: f.axis("slider_axis", d.slider_axis)?,
                ratio: f.f32("ratio", d.ratio)?,
            }
            .into()
        }
        "pulley" => {
            let d = PulleyConstraintSettings::default();
            PulleyConstraintSettings {
                common,
                space,
                body_point1: f.rvec3("body_point1", d.body_point1)?,
                fixed_point1: f.rvec3("fixed_point1", d.fixed_point1)?,
                body_point2: f.rvec3("body_point2", d.body_point2)?,
                fixed_point2: f.rvec3("fixed_point2", d.fixed_point2)?,
                ratio: f.f32("ratio", d.ratio)?,
                min_length: f.f32("min_length", d.min_length)?,
                max_length: f.f32("max_length", d.max_length)?,
            }
            .into()
        }
        other => {
            return Err(format!(
                "unknown joint type `{other}`; one of {}",
                JOINT_TYPES.join(", ")
            ));
        }
    };
    if (kind == "gear" || kind == "rack_and_pinion") && !coupled.is_empty() && coupled.len() != 2 {
        return Err(format!(
            "a {kind} joint names both joints it couples or neither"
        ));
    }
    f.finish()?;
    Ok((s, coupled, hermite))
}

/// A Hermite path from the fields `points` (`[{position, tangent, normal}]`) and `looping` of
/// `p`, named `what` in errors.
fn path_from_fields(p: &Fields, what: &str) -> Result<PathConstraintPathHermite, String> {
    let pts = p
        .get("points")
        .and_then(Value::as_array)
        .filter(|a| a.len() >= 2)
        .ok_or_else(|| {
            format!("`{what}.points` must list at least 2 {{position, tangent, normal}}")
        })?;
    let mut path = PathConstraintPathHermite::new();
    for (i, pt) in pts.iter().enumerate() {
        let pt = Fields::new(Some(pt), format!("{what}.points[{i}]"))?;
        path.add_point(
            pt.vec3("position", Vec3A::ZERO)?,
            pt.vec3("tangent", Vec3A::X)?,
            pt.vec3("normal", Vec3A::Y)?,
        );
        pt.finish()?;
    }
    path.set_is_looping(p.bool("looping", false)?);
    Ok(path)
}
/// The accumulated impulses (lambdas) of the last step, by part.
fn lambdas_json(c: &dyn luna_physics::constraints::Constraint) -> Value {
    macro_rules! get {
        ($t:ty) => {
            c.downcast_ref::<$t>().unwrap()
        };
    }
    let v3 = |v: Vec3A| json!(v.to_array());
    match c.sub_type() {
        ConstraintSubType::Point => {
            json!({"position": v3(get!(PointConstraint).total_lambda_position())})
        }
        ConstraintSubType::Distance => {
            json!({"position": get!(DistanceConstraint).total_lambda_position()})
        }
        ConstraintSubType::Fixed => {
            let f = get!(FixedConstraint);
            json!({"position": v3(f.total_lambda_position()), "rotation": v3(f.total_lambda_rotation())})
        }
        ConstraintSubType::Hinge => {
            let h = get!(HingeConstraint);
            json!({"position": v3(h.total_lambda_position()), "rotation": h.total_lambda_rotation(),
                "rotation_limits": h.total_lambda_rotation_limits(), "motor": h.total_lambda_motor()})
        }
        ConstraintSubType::Slider => {
            let s = get!(SliderConstraint);
            json!({"position": s.total_lambda_position(), "position_limits": s.total_lambda_position_limits(),
                "rotation": v3(s.total_lambda_rotation()), "motor": s.total_lambda_motor()})
        }
        ConstraintSubType::Cone => {
            let s = get!(ConeConstraint);
            json!({"position": v3(s.total_lambda_position()), "rotation": s.total_lambda_rotation()})
        }
        ConstraintSubType::SwingTwist => {
            let s = get!(SwingTwistConstraint);
            json!({"position": v3(s.total_lambda_position()), "twist": s.total_lambda_twist(),
                "swing_y": s.total_lambda_swing_y(), "swing_z": s.total_lambda_swing_z(), "motor": v3(s.total_lambda_motor())})
        }
        ConstraintSubType::SixDof => {
            let s = get!(SixDofConstraint);
            json!({"position": v3(s.total_lambda_position()), "rotation": v3(s.total_lambda_rotation()),
                "motor_translation": v3(s.total_lambda_motor_translation()), "motor_rotation": v3(s.total_lambda_motor_rotation())})
        }
        ConstraintSubType::Path => {
            let p = get!(PathConstraint);
            json!({"position": p.total_lambda_position(), "position_limits": p.total_lambda_position_limits(),
                "motor": p.total_lambda_motor(), "rotation_hinge": p.total_lambda_rotation_hinge(), "rotation": v3(p.total_lambda_rotation())})
        }
        ConstraintSubType::Gear => json!({"gear": get!(GearConstraint).total_lambda()}),
        ConstraintSubType::RackAndPinion => {
            json!({"rack": get!(RackAndPinionConstraint).total_lambda()})
        }
        ConstraintSubType::Pulley => {
            json!({"position": get!(PulleyConstraint).total_lambda_position()})
        }
        _ => Value::Null,
    }
}
