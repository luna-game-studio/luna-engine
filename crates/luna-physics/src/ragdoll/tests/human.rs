//! A 12 part human ragdoll built in code (the reference samples build the same one), its
//! constraint type variants, and procedural poses and animations for it.

use std::sync::Arc;

use crate::body::BodyCreationSettings;
use crate::body::MotionType;
use crate::constraints::{
    AnyConstraintSettings, ConeConstraintSettings, FixedConstraintSettings,
    HingeConstraintSettings, MotorSettings, PointConstraintSettings, SliderConstraintSettings,
    SwingTwistConstraintSettings,
};
use crate::layers::tests::layers;
use crate::math::{Affine3A, PI, Quat, RVec3, Vec3A, normalized_perpendicular, to_vec3a};
use crate::ragdoll::{RagdollPart, RagdollSettings};
use crate::shape::{CapsuleShape, ShapeRef};
use crate::skeleton::{AnimatedJoint, Keyframe, SkeletalAnimation, Skeleton, SkeletonPose};

pub(super) const JOINTS: [&str; 12] = [
    "LowerBody",
    "MidBody",
    "UpperBody",
    "Head",
    "UpperArmL",
    "UpperArmR",
    "LowerArmL",
    "LowerArmR",
    "UpperLegL",
    "UpperLegR",
    "LowerLegL",
    "LowerLegR",
];

/// Body positions (x, y) in the rest pose.
const POSITIONS: [(f32, f32); 12] = [
    (0.0, 1.15),
    (0.0, 1.35),
    (0.0, 1.55),
    (0.0, 1.825),
    (-0.425, 1.55),
    (0.425, 1.55),
    (-0.8, 1.55),
    (0.8, 1.55),
    (-0.15, 0.8),
    (0.15, 0.8),
    (-0.15, 0.3),
    (0.15, 0.3),
];

/// Where each part's constraint attaches it to its parent (x, y), in the rest pose.
const CONSTRAINT_POSITIONS: [(f32, f32); 12] = [
    (0.0, 0.0),
    (0.0, 1.25),
    (0.0, 1.45),
    (0.0, 1.65),
    (-0.225, 1.55),
    (0.225, 1.55),
    (-0.65, 1.55),
    (0.65, 1.55),
    (-0.15, 1.05),
    (0.15, 1.05),
    (-0.15, 0.55),
    (0.15, 0.55),
];

/// Which constraint joins the parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConstraintType {
    Fixed,
    Point,
    Hinge,
    Slider,
    Cone,
    SwingTwist,
}

pub(super) fn skeleton() -> Skeleton {
    let mut s = Skeleton::new();
    let lower_body = s.add_joint("LowerBody", None);
    let mid_body = s.add_joint("MidBody", Some(lower_body));
    let upper_body = s.add_joint("UpperBody", Some(mid_body));
    s.add_joint("Head", Some(upper_body));
    let upper_arm_l = s.add_joint("UpperArmL", Some(upper_body));
    let upper_arm_r = s.add_joint("UpperArmR", Some(upper_body));
    s.add_joint("LowerArmL", Some(upper_arm_l));
    s.add_joint("LowerArmR", Some(upper_arm_r));
    let upper_leg_l = s.add_joint("UpperLegL", Some(lower_body));
    let upper_leg_r = s.add_joint("UpperLegR", Some(lower_body));
    s.add_joint("LowerLegL", Some(upper_leg_l));
    s.add_joint("LowerLegR", Some(upper_leg_r));
    s
}

/// The human standing on y = 0, stabilized, with priorities, parent and child collisions off and
/// the lookup tables built.
pub(super) fn settings(
    motion_type: MotionType,
    constraint_type: ConstraintType,
) -> RagdollSettings {
    let capsule = |half_height: f32, radius: f32| -> ShapeRef {
        Arc::new(CapsuleShape::new(half_height, radius))
    };
    let shapes = [
        capsule(0.15, 0.10),
        capsule(0.15, 0.10),
        capsule(0.15, 0.10),
        capsule(0.075, 0.10),
        capsule(0.15, 0.06),
        capsule(0.15, 0.06),
        capsule(0.15, 0.05),
        capsule(0.15, 0.05),
        capsule(0.2, 0.075),
        capsule(0.2, 0.075),
        capsule(0.2, 0.06),
        capsule(0.2, 0.06),
    ];
    // Torso and arms lie along X, head and legs along Y.
    let lying = Quat::from_rotation_z(0.5 * PI);
    let rotations = [
        lying,
        lying,
        lying,
        Quat::IDENTITY,
        lying,
        lying,
        lying,
        lying,
        Quat::IDENTITY,
        Quat::IDENTITY,
        Quat::IDENTITY,
        Quat::IDENTITY,
    ];
    let twist_axes = [
        Vec3A::ZERO,
        Vec3A::Y,
        Vec3A::Y,
        Vec3A::Y,
        -Vec3A::X,
        Vec3A::X,
        -Vec3A::X,
        Vec3A::X,
        -Vec3A::Y,
        -Vec3A::Y,
        -Vec3A::Y,
        -Vec3A::Y,
    ];
    let twist_angle = [
        0.0, 5.0, 5.0, 90.0, 45.0, 45.0, 45.0, 45.0, 45.0, 45.0, 45.0, 45.0,
    ];
    let normal_angle = [
        0.0, 10.0, 10.0, 45.0, 90.0, 90.0, 0.0, 0.0, 45.0, 45.0, 0.0, 0.0,
    ];
    // A knee is not symmetric; the reference cheats with a symmetric 60 degree cone too.
    let plane_angle = [
        0.0, 10.0, 10.0, 45.0, 45.0, 45.0, 90.0, 90.0, 45.0, 45.0, 60.0, 60.0,
    ];

    let mut settings = RagdollSettings {
        skeleton: Arc::new(skeleton()),
        ..Default::default()
    };
    for p in 0..JOINTS.len() {
        let (x, y) = POSITIONS[p];
        let body = BodyCreationSettings::new(
            shapes[p].clone(),
            RVec3::new(x as _, y as _, 0.0),
            rotations[p],
            motion_type,
            layers::MOVING,
        );
        let to_parent = (p > 0).then(|| {
            let (cx, cy) = CONSTRAINT_POSITIONS[p];
            let position = RVec3::new(cx as _, cy as _, 0.0);
            let swing_twist = SwingTwistConstraintSettings {
                position1: position,
                position2: position,
                twist_axis1: twist_axes[p],
                twist_axis2: twist_axes[p],
                plane_axis1: Vec3A::Z,
                plane_axis2: Vec3A::Z,
                twist_min_angle: -(twist_angle[p] as f32).to_radians(),
                twist_max_angle: (twist_angle[p] as f32).to_radians(),
                normal_half_cone_angle: (normal_angle[p] as f32).to_radians(),
                plane_half_cone_angle: (plane_angle[p] as f32).to_radians(),
                common: crate::constraints::ConstraintSettings {
                    draw_constraint_size: 0.1,
                    ..Default::default()
                },
                ..Default::default()
            };
            replace_constraint(swing_twist, constraint_type)
        });
        settings.parts.push(RagdollPart { body, to_parent });
    }
    assert!(settings.stabilize());
    settings.calculate_constraint_priorities(0);
    settings.disable_parent_child_collisions(None, 0.0);
    settings.calculate_body_index_to_constraint_index();
    settings.calculate_constraint_index_to_body_idx_pair();
    settings
}

/// The human with the motors and friction of the reference's human asset: 20 Hz, damping 2,
/// at most 1000 N m, and 5 N m of friction when the motors are off.
pub(super) fn powered_settings(motion_type: MotionType) -> RagdollSettings {
    let mut s = settings(motion_type, ConstraintType::SwingTwist);
    let mut motor = MotorSettings::new(20.0, 2.0, f32::MAX, 1000.0);
    motor.set_force_limits(-f32::MAX, f32::MAX);
    for part in &mut s.parts {
        if let Some(AnyConstraintSettings::SwingTwist(st)) = &mut part.to_parent {
            st.swing_motor_settings = motor;
            st.twist_motor_settings = motor;
            st.max_friction_torque = 5.0;
        }
    }
    s
}

/// The swing twist constraint, or another type built from it the way the reference's rig loader
/// does.
fn replace_constraint(
    st: SwingTwistConstraintSettings,
    t: ConstraintType,
) -> AnyConstraintSettings {
    match t {
        ConstraintType::Fixed => FixedConstraintSettings {
            point1: st.position1,
            point2: st.position1,
            ..Default::default()
        }
        .into(),
        ConstraintType::Point => PointConstraintSettings {
            point1: st.position1,
            point2: st.position1,
            ..Default::default()
        }
        .into(),
        ConstraintType::Hinge => {
            // Hinge around the plane axis; the elbows only swing around the other axis.
            let (axis, limit) = if st.normal_half_cone_angle > 0.0 {
                (st.plane_axis1, st.normal_half_cone_angle)
            } else {
                (
                    st.plane_axis1.cross(st.twist_axis1),
                    st.plane_half_cone_angle,
                )
            };
            HingeConstraintSettings {
                point1: st.position1,
                hinge_axis1: axis,
                normal_axis1: st.twist_axis1,
                point2: st.position2,
                hinge_axis2: axis,
                normal_axis2: st.twist_axis2,
                limits_min: -limit,
                limits_max: limit,
                max_friction_torque: st.max_friction_torque,
                motor_settings: st.swing_motor_settings,
                ..Default::default()
            }
            .into()
        }
        ConstraintType::Slider => SliderConstraintSettings {
            point1: st.position1,
            point2: st.position1,
            slider_axis1: st.twist_axis1,
            slider_axis2: st.twist_axis1,
            normal_axis1: normalized_perpendicular(st.twist_axis1),
            normal_axis2: normalized_perpendicular(st.twist_axis1),
            limits_min: -1.0,
            limits_max: 1.0,
            max_friction_force: st.max_friction_torque,
            motor_settings: st.swing_motor_settings,
            ..Default::default()
        }
        .into(),
        ConstraintType::Cone => ConeConstraintSettings {
            point1: st.position1,
            twist_axis1: st.twist_axis1,
            point2: st.position2,
            twist_axis2: st.twist_axis2,
            half_cone_angle: st.normal_half_cone_angle,
            ..Default::default()
        }
        .into(),
        ConstraintType::SwingTwist => st.into(),
    }
}

/// The rest pose, with joint states and model space matrices.
pub(super) fn rest_pose(settings: &RagdollSettings) -> SkeletonPose {
    posed(settings, &[])
}

/// The pose of the human's bodies: the rest pose with joints turned around world axes through
/// their constraint points, each joint carrying its children along. `turns` lists (joint,
/// axis, angle); a joint listed twice turns twice.
pub(super) fn posed(settings: &RagdollSettings, turns: &[(&str, Vec3A, f32)]) -> SkeletonPose {
    let skeleton = &settings.skeleton;
    let n = skeleton.joint_count();
    let mut motion = vec![Affine3A::IDENTITY; n];
    for j in 0..n {
        let pivot = Vec3A::new(CONSTRAINT_POSITIONS[j].0, CONSTRAINT_POSITIONS[j].1, 0.0);
        let mut turn = Affine3A::IDENTITY;
        for &(_, axis, angle) in turns.iter().filter(|t| t.0 == JOINTS[j]) {
            turn = Affine3A::from_translation(pivot.into())
                * Affine3A::from_axis_angle(axis.into(), angle)
                * Affine3A::from_translation((-pivot).into())
                * turn;
        }
        let parent = skeleton
            .joint(j)
            .parent_joint_index
            .map_or(Affine3A::IDENTITY, |p| motion[p]);
        motion[j] = parent * turn;
    }
    let mut pose = SkeletonPose::new(skeleton.clone());
    for (j, (m, p)) in pose
        .joint_matrices
        .iter_mut()
        .zip(&settings.parts)
        .enumerate()
    {
        let rest =
            Affine3A::from_rotation_translation(p.body.rotation, to_vec3a(p.body.position).into());
        *m = motion[j] * rest;
    }
    pose.calculate_joint_states();
    pose
}

/// A 1 s walk cycle on the spot: legs and arms swing around X in opposite phase, knees and
/// elbows bend, sampled into 8 keyframes.
pub(super) fn walk_animation(settings: &RagdollSettings) -> SkeletalAnimation {
    let keys: Vec<SkeletonPose> = (0..=8)
        .map(|k| {
            let s = (2.0 * PI * k as f32 / 8.0).sin();
            posed(
                settings,
                &[
                    ("UpperLegL", Vec3A::X, 0.5 * s),
                    ("UpperLegR", Vec3A::X, -0.5 * s),
                    ("LowerLegL", Vec3A::X, 0.6 * s.max(0.0)),
                    ("LowerLegR", Vec3A::X, 0.6 * (-s).max(0.0)),
                    ("UpperArmL", Vec3A::Y, -0.4 * s),
                    ("UpperArmR", Vec3A::Y, -0.4 * s),
                    ("LowerArmL", Vec3A::Y, 0.3 * s.abs()),
                    ("LowerArmR", Vec3A::Y, -0.3 * s.abs()),
                ],
            )
        })
        .collect();
    let animated_joints = JOINTS
        .iter()
        .enumerate()
        .map(|(j, name)| AnimatedJoint {
            joint_name: (*name).into(),
            keyframes: keys
                .iter()
                .enumerate()
                .map(|(k, pose)| Keyframe {
                    time: k as f32 / 8.0,
                    state: pose.joints[j],
                })
                .collect(),
        })
        .collect();
    SkeletalAnimation {
        animated_joints,
        is_looping: true,
    }
}

/// One of four "dead" poses: lying on the back with the legs spread, knees and elbows a little
/// bent and the head tilted, so ragdolls stacked 0.6 m apart do not start inside each other.
pub(super) fn dead_pose(settings: &RagdollSettings, variant: usize) -> SkeletonPose {
    let bends: [[f32; 5]; 4] = [
        [0.4, 0.5, 0.3, 0.4, 0.2],
        [-0.3, 0.3, 0.6, 0.2, -0.3],
        [0.2, 0.4, 0.8, 0.5, 0.1],
        [-0.5, 0.2, 0.2, 0.3, 0.3],
    ];
    let [hip, knee, shoulder, elbow, head] = bends[variant % 4];
    posed(
        settings,
        &[
            ("LowerBody", Vec3A::X, -0.5 * PI),
            ("UpperLegL", Vec3A::Z, -hip),
            ("UpperLegR", Vec3A::Z, 0.5 * hip),
            ("LowerLegL", Vec3A::X, -knee),
            ("LowerLegR", Vec3A::X, -0.7 * knee),
            ("UpperArmL", Vec3A::Z, -shoulder),
            ("UpperArmR", Vec3A::Z, shoulder),
            ("LowerArmL", Vec3A::Y, elbow),
            ("LowerArmR", Vec3A::Y, -0.5 * elbow),
            ("Head", Vec3A::X, head),
        ],
    )
}
