//! Constraints between two bodies (or a body and the world) as entities: every Jolt joint type,
//! built from a JSON settings object, with motors, enable/disable and the solver's lambdas.

use std::sync::Arc;

use luna_ecs::{Entity, World, component};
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
use luna_physics::math::{RVec3, Vec3A};
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{Physics, entity_body};

/// The joint types, in the order of `PhysicsJoint::kind`.
pub const JOINT_TYPES: [&str; 12] = [
    "point",
    "distance",
    "fixed",
    "hinge",
    "slider",
    "cone",
    "swing_twist",
    "six_dof",
    "path",
    "gear",
    "rack_and_pinion",
    "pulley",
];

component! {
    /// A constraint of `luna.physics` between the bodies of two entities (`body1` 0 is the
    /// world). `kind` indexes [`JOINT_TYPES`]. Setting `enabled` turns the constraint on or off at
    /// the next sync-in. Despawning the entity removes the constraint; removing either body
    /// removes it too and despawns the entity.
    pub struct PhysicsJoint {
        pub body1: u64,
        pub body2: u64,
        pub kind: u32,
        pub enabled: bool,
    }
}

/// A live joint: its constraint in the world and its bodies' entities.
pub(crate) struct Joint {
    pub id: ConstraintId,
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
    let f = Fields::new(v, "settings")?;
    let common = common(&f)?;
    let space = f.choice("space", ConstraintSpace::WorldSpace, &SPACES)?;
    let mut coupled = Vec::new();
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
            let pts = p
                .get("points")
                .and_then(Value::as_array)
                .filter(|a| a.len() >= 2)
                .ok_or("`settings.path.points` must list at least 2 {position, tangent, normal}")?;
            let mut path = PathConstraintPathHermite::new();
            for (i, pt) in pts.iter().enumerate() {
                let pt = Fields::new(Some(pt), format!("settings.path.points[{i}]"))?;
                path.add_point(
                    pt.vec3("position", Vec3A::ZERO)?,
                    pt.vec3("tangent", Vec3A::X)?,
                    pt.vec3("normal", Vec3A::Y)?,
                );
                pt.finish()?;
            }
            path.set_is_looping(p.bool("looping", false)?);
            p.finish()?;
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
                    &[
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
                    ],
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
    Ok((s, coupled))
}

/// The body of an optional entity; `None` is the world.
fn body_of(world: &World, e: Option<Entity>) -> Result<BodyId, String> {
    e.map_or(Ok(BodyId::INVALID), |e| entity_body(world, e))
}

/// Adds a constraint of `kind` between the bodies of `body1` (`None`: the world) and `body2`
/// and spawns its entity. Fails, adding nothing, for a missing or soft body or bad settings.
pub fn create_joint(
    world: &mut World,
    kind: &str,
    body1: Option<Entity>,
    body2: Entity,
    settings: Option<&Value>,
) -> Result<Entity, String> {
    if world.resource::<Physics>().is_none() {
        return Err("luna.physics is not running".into());
    }
    crate::sync_in(world);
    let (s, coupled) = settings_from_json(kind, settings)?;
    let (b1, b2) = (body_of(world, body1)?, entity_body(world, body2)?);
    if b1 == b2 {
        return Err("a joint needs two different bodies".into());
    }
    let coupled: Vec<ConstraintId> = {
        let physics = world.resource::<Physics>().unwrap();
        coupled
            .iter()
            .map(|e| {
                physics
                    .objects
                    .joints
                    .get(e)
                    .map(|j| j.id)
                    .ok_or_else(|| format!("entity {} is not a joint", e.to_bits()))
            })
            .collect::<Result<_, _>>()?
    };
    let mut physics = world.remove_resource::<Physics>().unwrap();
    let w = &mut physics.world;
    let made = match (w.body_or_world(b1), w.body_or_world(b2)) {
        (Some(x), Some(y)) if !x.is_soft_body() && !y.is_soft_body() => Ok(s.create(x, y)),
        _ => Err("joints connect rigid bodies only".to_string()),
    };
    let result = made.and_then(|mut c| {
        couple(w, &mut *c, &coupled)?;
        let id = w.add_constraint(c);
        w.activate_constraint(id);
        Ok(id)
    });
    let entity = result.map(|id| {
        let e = world.spawn((PhysicsJoint {
            body1: body1.map_or(0, Entity::to_bits),
            body2: body2.to_bits(),
            kind: JOINT_TYPES.iter().position(|k| *k == kind).unwrap() as u32,
            enabled: s_enabled(&s),
        },));
        physics.objects.joints.insert(e, Joint { id });
        e
    });
    world.insert_resource(physics);
    entity
}

fn s_enabled(s: &AnyConstraintSettings) -> bool {
    match s {
        AnyConstraintSettings::Point(s) => s.common.enabled,
        AnyConstraintSettings::Distance(s) => s.common.enabled,
        AnyConstraintSettings::Fixed(s) => s.common.enabled,
        AnyConstraintSettings::Hinge(s) => s.common.enabled,
        AnyConstraintSettings::Slider(s) => s.common.enabled,
        AnyConstraintSettings::Cone(s) => s.common.enabled,
        AnyConstraintSettings::SwingTwist(s) => s.common.enabled,
        AnyConstraintSettings::SixDof(s) => s.common.enabled,
        AnyConstraintSettings::Path(s) => s.common.enabled,
        AnyConstraintSettings::Gear(s) => s.common.enabled,
        AnyConstraintSettings::RackAndPinion(s) => s.common.enabled,
        AnyConstraintSettings::Pulley(s) => s.common.enabled,
    }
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

pub(crate) fn sync_in(world: &mut World, physics: &mut Physics) {
    let mut gone = Vec::new();
    for (&e, j) in &physics.objects.joints {
        match world.get::<PhysicsJoint>(e) {
            None => gone.push(e),
            Some(pj) => {
                let Some(c) = physics.world.constraint_mut(j.id) else {
                    continue;
                };
                if c.enabled() != pj.enabled {
                    c.set_enabled(pj.enabled);
                    physics.world.activate_constraint(j.id);
                }
            }
        }
    }
    for e in gone {
        let j = physics.objects.joints.remove(&e).unwrap();
        physics.world.remove_constraint(j.id);
    }
}

pub(crate) fn prune(world: &mut World, physics: &mut Physics) {
    let gone: Vec<Entity> = physics
        .objects
        .joints
        .iter()
        .filter(|(_, j)| !physics.world.constraints().contains(j.id))
        .map(|(&e, _)| e)
        .collect();
    for e in gone {
        physics.objects.joints.remove(&e);
        if world.get::<PhysicsJoint>(e).is_some() {
            world.despawn(e);
        }
    }
}

/// The live joint of `entity`.
fn joint_id(world: &World, entity: Entity) -> Result<ConstraintId, String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    physics
        .objects
        .joints
        .get(&entity)
        .map(|j| j.id)
        .ok_or_else(|| format!("entity {} is not a joint", entity.to_bits()))
}

/// Removes a joint's constraint and despawns its entity.
pub fn remove_joint(world: &mut World, entity: Entity) -> Result<(), String> {
    joint_id(world, entity)?;
    world.despawn(entity);
    crate::sync_in(world);
    Ok(())
}

/// Turns a joint on or off (through its `PhysicsJoint`), waking its bodies.
pub fn set_joint_enabled(world: &mut World, entity: Entity, enabled: bool) -> Result<(), String> {
    joint_id(world, entity)?;
    world.get_mut::<PhysicsJoint>(entity).unwrap().enabled = enabled;
    crate::sync_in(world);
    Ok(())
}

fn state_of(f: &Fields, key: &str, default: MotorState) -> Result<MotorState, String> {
    f.choice(key, default, &MOTOR_STATES)
}

fn state_name(s: MotorState) -> &'static str {
    MOTOR_STATES.iter().find(|(_, m)| *m == s).unwrap().0
}

/// Sets motor states and targets of a hinge, slider, swing twist, six DOF or path joint from
/// JSON (see `physics.constraint.set_motor`) and wakes its bodies. Returns the motor as it is now.
pub fn set_joint_motor(world: &mut World, entity: Entity, args: &Value) -> Result<Value, String> {
    let id = joint_id(world, entity)?;
    let physics = world.resource_mut::<Physics>().unwrap();
    let w = &mut physics.world;
    let f = Fields::new(Some(args), "")?;
    f.get("entity");
    let c = w.constraint_mut(id).unwrap();
    match c.sub_type() {
        ConstraintSubType::Hinge => {
            let h = c.downcast_mut::<HingeConstraint>().unwrap();
            h.set_motor_state(state_of(&f, "state", h.motor_state())?);
            h.set_target_angular_velocity(
                f.f32("target_angular_velocity", h.target_angular_velocity())?,
            );
            h.set_target_angle(f.f32("target_angle", h.target_angle())?);
        }
        ConstraintSubType::Slider => {
            let s = c.downcast_mut::<SliderConstraint>().unwrap();
            s.set_motor_state(state_of(&f, "state", s.motor_state())?);
            s.set_target_velocity(f.f32("target_velocity", s.target_velocity())?);
            s.set_target_position(f.f32("target_position", s.target_position())?);
        }
        ConstraintSubType::SwingTwist => {
            let s = c.downcast_mut::<SwingTwistConstraint>().unwrap();
            let both = state_of(&f, "state", s.swing_motor_state())?;
            let twist_default = if f.has("state") {
                both
            } else {
                s.twist_motor_state()
            };
            s.set_swing_motor_state(state_of(&f, "swing_state", both)?);
            s.set_twist_motor_state(state_of(&f, "twist_state", twist_default)?);
            s.set_target_angular_velocity_cs(
                f.vec3("target_angular_velocity", s.target_angular_velocity_cs())?,
            );
            s.set_target_orientation_cs(f.quat("target_orientation", s.target_orientation_cs())?);
        }
        ConstraintSubType::SixDof => {
            let s = c.downcast_mut::<SixDofConstraint>().unwrap();
            if f.has("states") {
                let st = f.object("states")?;
                for (i, name) in AXES.iter().enumerate() {
                    let axis = SixDofAxis::ALL[i];
                    s.set_motor_state(axis, state_of(&st, name, s.motor_state(axis))?);
                }
                st.finish()?;
            }
            s.set_target_velocity_cs(f.vec3("target_velocity", s.target_velocity_cs())?);
            s.set_target_angular_velocity_cs(
                f.vec3("target_angular_velocity", s.target_angular_velocity_cs())?,
            );
            s.set_target_position_cs(f.vec3("target_position", s.target_position_cs())?);
            s.set_target_orientation_cs(f.quat("target_orientation", s.target_orientation_cs())?);
        }
        ConstraintSubType::Path => {
            let p = c.downcast_mut::<PathConstraint>().unwrap();
            p.set_position_motor_state(state_of(&f, "state", p.position_motor_state())?);
            p.set_target_velocity(f.f32("target_velocity", p.target_velocity())?);
            p.set_target_path_fraction(f.f32("target_path_fraction", p.target_path_fraction())?);
        }
        other => return Err(format!("a {other:?} joint has no motor")),
    }
    f.finish()?;
    w.activate_constraint(id);
    Ok(motor_json(w.constraint(id).unwrap()))
}

fn motor_json(c: &dyn luna_physics::constraints::Constraint) -> Value {
    match c.sub_type() {
        ConstraintSubType::Hinge => {
            let h = c.downcast_ref::<HingeConstraint>().unwrap();
            json!({"state": state_name(h.motor_state()), "target_angular_velocity": h.target_angular_velocity(), "target_angle": h.target_angle()})
        }
        ConstraintSubType::Slider => {
            let s = c.downcast_ref::<SliderConstraint>().unwrap();
            json!({"state": state_name(s.motor_state()), "target_velocity": s.target_velocity(), "target_position": s.target_position()})
        }
        ConstraintSubType::SwingTwist => {
            let s = c.downcast_ref::<SwingTwistConstraint>().unwrap();
            json!({"swing_state": state_name(s.swing_motor_state()), "twist_state": state_name(s.twist_motor_state()),
                "target_angular_velocity": s.target_angular_velocity_cs().to_array(), "target_orientation": s.target_orientation_cs().to_array()})
        }
        ConstraintSubType::SixDof => {
            let s = c.downcast_ref::<SixDofConstraint>().unwrap();
            let states: serde_json::Map<String, Value> = AXES
                .iter()
                .zip(SixDofAxis::ALL)
                .map(|(n, a)| (n.to_string(), json!(state_name(s.motor_state(a)))))
                .collect();
            json!({"states": states, "target_velocity": s.target_velocity_cs().to_array(),
                "target_angular_velocity": s.target_angular_velocity_cs().to_array(),
                "target_position": s.target_position_cs().to_array(), "target_orientation": s.target_orientation_cs().to_array()})
        }
        ConstraintSubType::Path => {
            let p = c.downcast_ref::<PathConstraint>().unwrap();
            json!({"state": state_name(p.position_motor_state()), "target_velocity": p.target_velocity(), "target_path_fraction": p.target_path_fraction()})
        }
        _ => Value::Null,
    }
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

/// What `physics.constraint.get` reports: type, bodies, enabled, lambdas, motor and the current
/// angle (hinge), position (slider), path fraction (path) or rope length (pulley).
pub fn joint_info(world: &mut World, entity: Entity) -> Result<Value, String> {
    let id = joint_id(world, entity)?;
    let pj = *world.get::<PhysicsJoint>(entity).unwrap();
    let physics = world.resource_mut::<Physics>().unwrap();
    let w = &mut physics.world;
    let c = w.constraint(id).unwrap();
    let (lambdas, motor, sub) = (lambdas_json(c), motor_json(c), c.sub_type());
    let current = match sub {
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
    let c = w.constraint(id).unwrap();
    Ok(json!({
        "entity": entity.to_bits(),
        "type": JOINT_TYPES[pj.kind as usize],
        "body1": pj.body1,
        "body2": pj.body2,
        "enabled": c.enabled(),
        "active": c.is_active(),
        "lambdas": lambdas,
        "motor": motor,
        "current": current.unwrap_or(Value::Null),
    }))
}

/// Every joint: entity, type, bodies and whether it is enabled, in entity order.
pub fn list_joints(world: &World) -> Result<Vec<Value>, String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    Ok(physics
        .objects
        .joints
        .keys()
        .filter_map(|&e| {
            let pj = world.get::<PhysicsJoint>(e)?;
            Some(json!({"entity": e.to_bits(), "type": JOINT_TYPES[pj.kind as usize], "body1": pj.body1, "body2": pj.body2, "enabled": pj.enabled}))
        })
        .collect())
}
