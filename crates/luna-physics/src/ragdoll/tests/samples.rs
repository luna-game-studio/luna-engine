//! Acceptance scenes after the reference engine's rig samples, and a falling human checked
//! against the reference engine. The samples load their human and its animations from asset
//! files; here the same human is built in code and the animations are procedural.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::human::{self, ConstraintType};
use crate::body::{Activation, BodyCreationSettings, BodyId, MotionType};
use crate::layers::tests::layers;
use crate::math::{Affine3A, PI, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::ragdoll::{Ragdoll, RagdollSettings};
use crate::shape::BoxShape;
use crate::skeleton::{Skeleton, SkeletonMapper, SkeletonPose};
use crate::state::{StateRecorder, StateRecorderState};
use crate::step::tests::{Ctx, assert_quat_approx};
use crate::stream::StreamReader;
use crate::test_util::TestRandom;

fn human(motion_type: MotionType) -> Arc<RagdollSettings> {
    Arc::new(human::settings(motion_type, ConstraintType::SwingTwist))
}

fn add_ragdoll(c: &mut Ctx, settings: &Arc<RagdollSettings>, group_id: u32) -> Ragdoll {
    let mut ragdoll = settings.create_ragdoll(group_id, 0, &mut c.w).unwrap();
    ragdoll.add_to_physics_system(&mut c.w, Activation::Activate);
    ragdoll
}

/// The human on the floor, lifted by 0.5 m and tipped forward by 0.3 rad around its root.
fn tipped_human(c: &mut Ctx, settings: &Arc<RagdollSettings>) -> Ragdoll {
    let ragdoll = add_ragdoll(c, settings, 1);
    let mut pose = SkeletonPose::new(settings.skeleton.clone());
    ragdoll.get_pose(&c.w, &mut pose);
    pose.set_root_offset(pose.root_offset() + RVec3::new(0.0, 0.5, 0.0));
    let tip = Affine3A::from_rotation_x(0.3);
    for m in &mut pose.joint_matrices {
        *m = tip * *m;
    }
    ragdoll.set_pose(&mut c.w, &pose);
    ragdoll
}

/// World space distance between the two attachment points of a constraint.
fn constraint_gap(c: &Ctx, ragdoll: &Ragdoll, index: usize) -> f32 {
    let constraint = ragdoll.constraint(&c.w, index);
    let point = |id, m: Affine3A| {
        let body = c.body(id);
        to_vec3a(body.center_of_mass_position()) + body.rotation() * m.translation
    };
    let p1 = point(constraint.body1(), constraint.constraint_to_body1_matrix());
    let p2 = point(constraint.body2(), constraint.constraint_to_body2_matrix());
    (p1 - p2).length()
}

fn max_constraint_gap(c: &Ctx, ragdoll: &Ragdoll) -> f32 {
    (0..ragdoll.constraint_count())
        .map(|i| constraint_gap(c, ragdoll, i))
        .fold(0.0, f32::max)
}

/// Lowest point of any body of the ragdoll.
fn lowest_point(c: &Ctx, ragdoll: &Ragdoll) -> f32 {
    ragdoll.world_space_bounds(&c.w).min.y
}

fn max_speed(c: &Ctx, ragdoll: &Ragdoll) -> f32 {
    ragdoll
        .body_ids()
        .iter()
        .map(|&id| c.w.linear_velocity(id).length())
        .fold(0.0, f32::max)
}

fn hash_ragdolls(c: &Ctx, ragdolls: &[Ragdoll]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for &id in ragdolls.iter().flat_map(|r| r.body_ids()) {
        let b = c.body(id);
        b.position().to_array().map(|v| v.to_bits()).hash(&mut h);
        b.rotation().to_array().map(f32::to_bits).hash(&mut h);
        b.linear_velocity()
            .to_array()
            .map(f32::to_bits)
            .hash(&mut h);
        b.angular_velocity()
            .to_array()
            .map(f32::to_bits)
            .hash(&mut h);
        b.is_active().hash(&mut h);
    }
    h.finish()
}

fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

/// Body positions and rotations (x y z, x y z w) of the falling human in the reference engine.
const REFERENCE_STEP_30: [[f32; 7]; 12] = [
    [
        0.000507, 0.687290, 0.102419, 0.086788, -0.084334, 0.699225, 0.704585,
    ],
    [
        0.000628, 0.878783, 0.153353, 0.099404, -0.100252, 0.702659, 0.697379,
    ],
    [
        -0.000025, 1.067798, 0.209505, 0.104204, -0.104143, 0.699193, 0.699589,
    ],
    [
        -0.000035, 1.330673, 0.289871, 0.148108, -0.000027, 0.000174, 0.988971,
    ],
    [
        -0.391843, 0.956192, 0.174218, 0.068565, -0.133997, 0.875898, 0.458417,
    ],
    [
        0.391655, 0.956141, 0.174202, 0.133975, -0.068606, 0.458692, 0.875754,
    ],
    [
        -0.702875, 0.751076, 0.110284, 0.069873, -0.131415, 0.875866, 0.459028,
    ],
    [
        0.702816, 0.751166, 0.110312, 0.131398, -0.069906, 0.459239, 0.875755,
    ],
    [
        -0.151884, 0.356720, -0.005281, 0.176970, -0.002518, -0.003136, 0.984208,
    ],
    [
        0.149777, 0.354523, -0.005480, 0.175932, -0.000191, -0.000135, 0.984402,
    ],
    [
        -0.152268, 0.088101, -0.340744, 0.653741, -0.010111, -0.006563, 0.756622,
    ],
    [
        0.149759, 0.087319, -0.340245, 0.654963, -0.000718, -0.000485, 0.755660,
    ],
];

/// Body positions of the human at rest, after 3 s, in the reference engine.
const REFERENCE_STEP_180: [[f32; 3]; 12] = [
    [-0.004889, 0.098325, 0.754670],
    [-0.009230, 0.098922, 0.953890],
    [-0.014317, 0.099695, 1.153095],
    [-0.007219, 0.093303, 1.426889],
    [-0.411288, 0.075536, 1.052803],
    [0.407238, 0.076290, 1.125697],
    [-0.729022, 0.048431, 0.857158],
    [0.776073, 0.049904, 1.067527],
    [-0.156746, 0.078308, 0.405688],
    [0.144488, 0.077923, 0.404909],
    [-0.159397, 0.062556, -0.094014],
    [0.144013, 0.062226, -0.094791],
];

#[test]
fn a_falling_human_matches_the_reference_engine() {
    let mut c = Ctx::default();
    c.create_floor();
    let settings = human(MotionType::Dynamic);

    // Stabilized masses and inertias (x, y, z diagonal) and priorities, as the reference has them.
    let expected_mass = [
        (9.688_877, [0.3592338, 0.3592338, 0.3592338]),
        (7.751_102, [0.0735785, 0.0351079, 0.0735785]),
        (7.751_102, [0.1014823, 0.0740583, 0.1014823]),
        (6.200_882, [0.0740583, 0.0074692, 0.0740583]),
        (7.751_102, [0.1743352, 0.1256781, 0.1743352]),
        (6.200_882, [0.1256781, 0.0107895, 0.1256781]),
    ];
    let mass_of_part = [0, 0, 0, 1, 2, 2, 3, 3, 4, 4, 5, 5];
    for (p, part) in settings.parts.iter().enumerate() {
        let (mass, inertia) = expected_mass[mass_of_part[p]];
        let m = &part.body.mass_properties_override;
        assert!((m.mass - mass).abs() < 1.0e-5, "part {p} mass {}", m.mass);
        let diagonal = Vec3A::new(m.inertia.x_axis.x, m.inertia.y_axis.y, m.inertia.z_axis.z);
        assert!(
            diagonal.abs_diff_eq(Vec3A::from_array(inertia), 1.0e-6),
            "part {p} {diagonal}"
        );
    }
    let priorities: Vec<u32> = settings
        .parts
        .iter()
        .map(|p| {
            p.to_parent
                .as_ref()
                .map_or(0, |c| c.common().constraint_priority)
        })
        .collect();
    assert_eq!(priorities, [0, 3, 2, 0, 1, 1, 0, 0, 1, 1, 0, 0]);

    let ragdoll = tipped_human(&mut c, &settings);
    c.simulate(0.5);
    // Just before the feet land: the same to a few micrometers.
    for (b, r) in REFERENCE_STEP_30.iter().enumerate() {
        let body = c.body(ragdoll.body_id(b));
        assert!(
            to_vec3a(body.position()).abs_diff_eq(Vec3A::new(r[0], r[1], r[2]), 2.0e-5),
            "body {b} at {}",
            body.position()
        );
        assert_quat_approx(
            body.rotation(),
            Quat::from_xyzw(r[3], r[4], r[5], r[6]),
            2.0e-5,
        );
    }

    // After the fall both engines bring it to rest and put it to sleep; the arms flop
    // chaotically, the torso and legs come to rest within millimeters of the reference.
    c.simulate(2.5);
    assert!(!ragdoll.is_active(&c.w));
    for (b, r) in REFERENCE_STEP_180.iter().enumerate() {
        let p = to_vec3a(c.body(ragdoll.body_id(b)).position());
        let tolerance = if (4..8).contains(&b) { 0.06 } else { 3.0e-3 };
        assert!(
            p.abs_diff_eq(Vec3A::from_array(*r), tolerance),
            "body {b} at {p}"
        );
    }
}

#[test]
fn a_rigid_human_sinks_into_the_floor_as_deep_as_in_the_reference_engine() {
    let mut c = Ctx::default();
    c.create_floor();
    let settings = Arc::new(human::settings(MotionType::Dynamic, ConstraintType::Fixed));
    let ragdoll = tipped_human(&mut c, &settings);
    let mut deepest = f32::MAX;
    for _ in 0..600 {
        c.simulate_single_step();
        deepest = deepest.min(lowest_point(&c, &ragdoll));
    }
    // The reference: -0.059785 when it lands, -0.020360 at rest (within the penetration slop).
    assert!((deepest + 0.059785).abs() < 1.0e-4, "deepest {deepest}");
    assert!((lowest_point(&c, &ragdoll) + 0.020360).abs() < 1.0e-4);
    assert!(!ragdoll.is_active(&c.w));
}

#[test]
fn every_constraint_type_falls_and_comes_to_rest_without_exploding() {
    use ConstraintType as T;
    for t in [
        T::Fixed,
        T::Point,
        T::Hinge,
        T::Slider,
        T::Cone,
        T::SwingTwist,
    ] {
        let mut c = Ctx::default();
        c.create_floor();
        let settings = Arc::new(human::settings(MotionType::Dynamic, t));
        let ragdoll = tipped_human(&mut c, &settings);
        let mut worst_gap = 0.0f32;
        for _ in 0..(8.0 / c.dt) as u32 {
            c.simulate_single_step();
            assert!(max_speed(&c, &ragdoll) < 20.0, "{t:?} explodes");
            if t != T::Slider {
                worst_gap = worst_gap.max(max_constraint_gap(&c, &ragdoll));
            }
            // A fast fall sinks in for a step or two before the contact pushes it out.
            assert!(
                lowest_point(&c, &ragdoll) > -0.1,
                "{t:?} falls through the floor"
            );
        }
        // Sliders let the parts move along their twist axes, the others keep them together.
        assert!(worst_gap < 0.05, "{t:?} pulls apart by {worst_gap}");
        // Point and cone joints do not limit the twist; their limbs keep the body awake (in the
        // reference engine too) but slow down.
        if matches!(t, T::Point | T::Cone) {
            assert!(max_speed(&c, &ragdoll) < 0.5, "{t:?} keeps moving");
        } else {
            assert!(!ragdoll.is_active(&c.w), "{t:?} does not come to rest");
        }
        // Contacts allow the penetration slop of 2 cm.
        assert!(
            lowest_point(&c, &ragdoll) > -0.025,
            "{t:?} rests in the floor"
        );
        assert!(
            ragdoll.world_space_bounds(&c.w).max.y < 0.8,
            "{t:?} is still standing"
        );
    }
}

#[test]
fn a_restored_rig_simulates_bit_for_bit_like_the_original() {
    let original = human(MotionType::Dynamic);
    let mut data = Vec::new();
    original.save_binary_state(&mut data);
    let restored =
        Arc::new(RagdollSettings::restore_binary_state(&mut StreamReader::new(&data)).unwrap());

    let run = |settings: &Arc<RagdollSettings>| {
        let mut c = Ctx::default();
        c.create_floor();
        let ragdoll = tipped_human(&mut c, settings);
        (0..120)
            .map(|_| {
                c.simulate_single_step();
                hash_ragdolls(&c, std::slice::from_ref(&ragdoll))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(run(&original), run(&restored));
}

/// A wall of boxes behind the human and a static bar, as in the kinematic rig sample; returns
/// the bar.
fn wall_and_bar(c: &mut Ctx, bar: RVec3) -> BodyId {
    let box_shape = Arc::new(BoxShape::new(Vec3A::splat(0.2), 0.01));
    for i in 0..3 {
        for j in i / 2..10 - (i + 1) / 2 {
            let x = -2.0 + j as f32 * 0.4 + if i & 1 == 1 { 0.2 } else { 0.0 };
            let s = BodyCreationSettings::new(
                box_shape.clone(),
                RVec3::new(x as _, (0.2 + i as f32 * 0.4) as _, -2.0),
                Quat::IDENTITY,
                MotionType::Dynamic,
                layers::MOVING,
            );
            c.w.create_and_add_body(&s, Activation::DontActivate)
                .unwrap();
        }
    }
    let bar = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::new(2.0, 0.1, 0.1), 0.01)),
        bar,
        Quat::IDENTITY,
        MotionType::Static,
        layers::NON_MOVING,
    );
    c.w.create_and_add_body(&bar, Activation::DontActivate)
        .unwrap()
}

#[test]
fn a_kinematic_rig_follows_its_animation_through_obstacles() {
    let mut c = Ctx::default();
    c.create_floor();
    // Through the chest.
    let _ = wall_and_bar(&mut c, RVec3::new(0.0, 1.3, 0.0));
    let settings = human(MotionType::Kinematic);
    let ragdoll = add_ragdoll(&mut c, &settings, 0);
    let animation = human::walk_animation(&settings);
    let mut pose = SkeletonPose::new(settings.skeleton.clone());
    animation.sample(0.0, &mut pose);
    pose.calculate_joint_matrices();
    ragdoll.set_pose(&mut c.w, &pose);

    let mut time = 0.0;
    for _ in 0..150 {
        time += c.dt;
        animation.sample(time, &mut pose);
        pose.calculate_joint_matrices();
        ragdoll.drive_to_pose_using_kinematics(&mut c.w, &pose, c.dt);
        c.simulate_single_step();
        // The bar does not stop it: every body is where the animation wants it.
        for (b, &id) in ragdoll.body_ids().iter().enumerate() {
            let expected = pose.root_offset() + to_rvec3(pose.joint_matrices[b].translation);
            assert!(to_vec3a(c.body(id).position()).abs_diff_eq(to_vec3a(expected), 1.0e-4));
        }
    }
}

#[test]
fn a_dynamic_rig_driven_by_kinematics_follows_its_animation_closely() {
    let mut c = Ctx::default();
    c.create_floor();
    // In front of the arms, which hit it when they swing forward.
    let bar = wall_and_bar(&mut c, RVec3::new(0.0, 1.55, 0.45));
    let mut s = human::settings(MotionType::Dynamic, ConstraintType::SwingTwist);
    // Limits the jitter where the arms touch the bar.
    for p in &mut s.parts {
        p.body.max_linear_velocity = 10.0;
    }
    let settings = Arc::new(s);
    let ragdoll = add_ragdoll(&mut c, &settings, 0);
    let animation = human::walk_animation(&settings);
    let mut pose = SkeletonPose::new(settings.skeleton.clone());
    animation.sample(0.0, &mut pose);
    pose.calculate_joint_matrices();
    ragdoll.set_pose(&mut c.w, &pose);

    let gravity = c.w.gravity();
    let mut time = 0.0;
    let mut worst = 0.0f32;
    let mut touched = false;
    for _ in 0..150 {
        time += c.dt;
        animation.sample(time, &mut pose);
        pose.calculate_joint_matrices();
        ragdoll.drive_to_pose_using_kinematics(&mut c.w, &pose, c.dt);
        // Cancel the gravity the next step applies.
        ragdoll.add_linear_velocity(&mut c.w, -gravity * c.dt);
        c.simulate_single_step();
        for (b, &id) in ragdoll.body_ids().iter().enumerate() {
            let expected = pose.root_offset() + to_rvec3(pose.joint_matrices[b].translation);
            worst = worst.max((to_vec3a(c.body(id).position()) - to_vec3a(expected)).length());
            touched |= c.w.were_bodies_in_contact(id, bar);
        }
    }
    assert!(touched, "the arms never reach the bar");
    // The bodies are pushed by the bar and pulled by the constraints, but stay with the
    // animation.
    assert!(worst < 0.05, "strays {worst} from the animation");
    assert!(max_constraint_gap(&c, &ragdoll) < 0.02);
}

/// Largest angle between the joint rotations (relative to their parents) of the ragdoll and
/// of `target`.
fn worst_joint_angle(c: &Ctx, ragdoll: &Ragdoll, target: &SkeletonPose) -> f32 {
    let mut pose = SkeletonPose::new(ragdoll.settings().skeleton.clone());
    ragdoll.get_pose(&c.w, &mut pose);
    pose.calculate_joint_states();
    (1..pose.joint_count())
        .map(|j| {
            pose.joints[j]
                .rotation
                .angle_between(target.joints[j].rotation)
        })
        .fold(0.0, f32::max)
}

#[test]
fn motors_hold_a_pose_against_gravity() {
    // The pelvis is held in place; the motors have to carry the limbs.
    let run = |motors: bool| {
        let mut c = Ctx::default();
        let mut s = human::powered_settings(MotionType::Dynamic);
        s.parts[0].body.motion_type = MotionType::Static;
        let settings = Arc::new(s);
        let mut ragdoll = add_ragdoll(&mut c, &settings, 0);
        // Arms forward, one leg raised.
        let target = human::posed(
            &settings,
            &[
                ("UpperArmL", Vec3A::Y, -0.5),
                ("UpperArmR", Vec3A::Y, 0.5),
                ("UpperLegL", Vec3A::X, -0.6),
                ("LowerLegL", Vec3A::X, 0.6),
            ],
        );
        if motors {
            ragdoll.drive_to_pose_using_motors(&mut c.w, &target);
        }
        c.simulate(3.0);
        worst_joint_angle(&c, &ragdoll, &target)
    };
    let held = run(true);
    let hanging = run(false);
    assert!(held < 0.1, "the motors let the limbs sag by {held} rad");
    assert!(
        hanging > 0.5,
        "without motors the limbs only sag by {hanging} rad"
    );
}

#[test]
fn a_powered_rig_follows_its_animation_with_position_and_velocity_motors() {
    // Standing on the floor with the pelvis held, the legs and arms walk in the air.
    let mut errors = Vec::new();
    for with_velocity in [false, true] {
        let mut c = Ctx::default();
        c.create_floor();
        let mut s = human::powered_settings(MotionType::Dynamic);
        s.parts[0].body.motion_type = MotionType::Static;
        let settings = Arc::new(s);
        let mut ragdoll = add_ragdoll(&mut c, &settings, 0);
        let animation = human::walk_animation(&settings);
        let mut pose = SkeletonPose::new(settings.skeleton.clone());
        let mut prev_pose = pose.clone();
        let mut time = 0.0;
        let mut total_error = 0.0;
        let mut samples = 0;
        for frame in 0..180 {
            let prev_time = time;
            time += c.dt;
            animation.sample(time, &mut pose);
            animation.sample(prev_time, &mut prev_pose);
            // Measure how far the joints are from the target of the last frame, in world space.
            if frame >= 60 {
                prev_pose.calculate_joint_matrices();
                for j in 1..pose.joint_count() {
                    let target =
                        prev_pose.root_offset() + to_rvec3(prev_pose.joint_matrices[j].translation);
                    let actual = c.body(ragdoll.body_id(j)).position();
                    total_error += to_vec3a(actual - target).length();
                    samples += 1;
                }
            }
            if with_velocity {
                ragdoll.drive_to_pose_using_motors_with_velocity(&mut c.w, &prev_pose, &pose, c.dt);
            } else {
                ragdoll.drive_to_pose_using_motors(&mut c.w, &pose);
            }
            c.simulate_single_step();
        }
        let average = total_error / samples as f32;
        assert!(
            average < 0.05,
            "average error {average} (velocity {with_velocity})"
        );
        errors.push(average);
    }
    // Aiming for the velocity too keeps the joints closer to the animation.
    assert!(errors[1] < errors[0]);
}

/// The animation skeleton of the human: a root above the pelvis, a spine joint between the
/// pelvis and the mid body, a neck, clavicles, and hands, feet and a head top below the leaves.
/// The ragdoll's joints keep their names.
fn detailed_skeleton(ragdoll: &RagdollSettings) -> (Skeleton, Vec<Affine3A>) {
    let rest_matrix = |name: &str| {
        let j = ragdoll.skeleton.joint_index(name).unwrap();
        Affine3A::from_rotation_translation(
            ragdoll.parts[j].body.rotation,
            to_vec3a(ragdoll.parts[j].body.position).into(),
        )
    };
    let between = |a: &str, b: &str| {
        let (ma, mb) = (rest_matrix(a), rest_matrix(b));
        Affine3A::from_rotation_translation(
            Quat::from_mat3a(&ma.matrix3),
            (0.5 * (ma.translation + mb.translation)).into(),
        )
    };
    let below = |a: &str, offset: Vec3A| rest_matrix(a) * Affine3A::from_translation(offset.into());
    let joints: Vec<(&str, Option<&str>, Affine3A)> = vec![
        ("Root", None, Affine3A::from_translation(glam::Vec3::ZERO)),
        ("LowerBody", Some("Root"), rest_matrix("LowerBody")),
        ("Spine", Some("LowerBody"), between("LowerBody", "MidBody")),
        ("MidBody", Some("Spine"), rest_matrix("MidBody")),
        ("UpperBody", Some("MidBody"), rest_matrix("UpperBody")),
        ("Neck", Some("UpperBody"), between("UpperBody", "Head")),
        ("Head", Some("Neck"), rest_matrix("Head")),
        (
            "HeadTop",
            Some("Head"),
            below("Head", Vec3A::new(0.0, 0.15, 0.0)),
        ),
        (
            "ClavicleL",
            Some("UpperBody"),
            between("UpperBody", "UpperArmL"),
        ),
        ("UpperArmL", Some("ClavicleL"), rest_matrix("UpperArmL")),
        ("LowerArmL", Some("UpperArmL"), rest_matrix("LowerArmL")),
        (
            "HandL",
            Some("LowerArmL"),
            below("LowerArmL", Vec3A::new(0.0, 0.2, 0.0)),
        ),
        (
            "ClavicleR",
            Some("UpperBody"),
            between("UpperBody", "UpperArmR"),
        ),
        ("UpperArmR", Some("ClavicleR"), rest_matrix("UpperArmR")),
        ("LowerArmR", Some("UpperArmR"), rest_matrix("LowerArmR")),
        (
            "HandR",
            Some("LowerArmR"),
            below("LowerArmR", Vec3A::new(0.0, -0.2, 0.0)),
        ),
        ("UpperLegL", Some("LowerBody"), rest_matrix("UpperLegL")),
        ("LowerLegL", Some("UpperLegL"), rest_matrix("LowerLegL")),
        (
            "FootL",
            Some("LowerLegL"),
            below("LowerLegL", Vec3A::new(0.0, -0.25, 0.1)),
        ),
        ("UpperLegR", Some("LowerBody"), rest_matrix("UpperLegR")),
        ("LowerLegR", Some("UpperLegR"), rest_matrix("LowerLegR")),
        (
            "FootR",
            Some("LowerLegR"),
            below("LowerLegR", Vec3A::new(0.0, -0.25, 0.1)),
        ),
    ];
    let mut skeleton = Skeleton::new();
    for (name, parent, _) in &joints {
        let parent = parent.map(|p| skeleton.joint_index(p).unwrap());
        skeleton.add_joint(name, parent);
    }
    (skeleton, joints.iter().map(|j| j.2).collect())
}

/// Local space matrices of a model space pose.
fn local_space(skeleton: &Skeleton, model: &[Affine3A]) -> Vec<Affine3A> {
    (0..model.len())
        .map(|i| match skeleton.joint(i).parent_joint_index {
            Some(p) => model[p].inverse() * model[i],
            None => model[i],
        })
        .collect()
}

#[test]
fn skeleton_mapper_maps_a_detailed_skeleton_to_the_ragdoll_and_back() {
    for lock_translations in [false, true] {
        let mut c = Ctx::default();
        c.create_floor();
        let settings = human(MotionType::Dynamic);
        let (detailed, neutral2) = detailed_skeleton(&settings);
        let detailed = Arc::new(detailed);
        let neutral1 = human::rest_pose(&settings);

        let mut mapper = SkeletonMapper::default();
        mapper.initialize(
            &settings.skeleton,
            &neutral1.joint_matrices,
            &detailed,
            &neutral2,
            SkeletonMapper::default_can_map_joint,
        );
        if lock_translations {
            mapper.lock_all_translations(&detailed, &neutral2);
        }
        // Every ragdoll joint has a detailed joint of the same name; the spine and neck sit in
        // chains, the root, head top, clavicles, hands and feet are unmapped.
        assert_eq!(mapper.mappings().len(), 12);
        for m in mapper.mappings() {
            assert_eq!(
                settings.skeleton.joint(m.joint_idx1).name,
                detailed.joint(m.joint_idx2).name
            );
        }
        let chain_names: Vec<Vec<&str>> = mapper
            .chains()
            .iter()
            .map(|ch| {
                ch.joint_indices2
                    .iter()
                    .map(|&j| detailed.joint(j).name.as_str())
                    .collect()
            })
            .collect();
        assert_eq!(
            chain_names,
            [
                vec!["LowerBody", "Spine", "MidBody"],
                vec!["UpperBody", "Neck", "Head"]
            ]
        );
        let unmapped: Vec<&str> = mapper
            .unmapped()
            .iter()
            .map(|u| detailed.joint(u.joint_idx).name.as_str())
            .collect();
        assert_eq!(
            unmapped,
            [
                "Root",
                "HeadTop",
                "ClavicleL",
                "HandL",
                "ClavicleR",
                "HandR",
                "FootL",
                "FootR"
            ]
        );

        // The detailed neutral pose maps back to the ragdoll's rest pose.
        let mut ragdoll_pose = vec![Affine3A::IDENTITY; 12];
        mapper.map_reverse(&neutral2, &mut ragdoll_pose);
        for (a, b) in ragdoll_pose.iter().zip(&neutral1.joint_matrices) {
            assert!(a.abs_diff_eq(*b, 1.0e-5));
        }

        // Animate the detailed skeleton (the ragdoll walk mapped onto it), drive the ragdoll
        // with motors to the reverse mapped pose, and map the simulated ragdoll back.
        let mut ragdoll = add_ragdoll(&mut c, &settings, 0);
        let walk = human::walk_animation(&settings);
        let local2 = local_space(&detailed, &neutral2);
        let neutral_length = |j: usize| {
            let p = detailed.joint(j).parent_joint_index.unwrap();
            (neutral2[j].translation - neutral2[p].translation).length()
        };
        let mut walk_pose = SkeletonPose::new(settings.skeleton.clone());
        let mut detailed_pose = vec![Affine3A::IDENTITY; detailed.joint_count()];
        let mut target = SkeletonPose::new(settings.skeleton.clone());
        let mut time = 0.0;
        for _ in 0..90 {
            time += c.dt;
            walk.sample(time, &mut walk_pose);
            walk_pose.calculate_joint_matrices();
            mapper.map(&walk_pose.joint_matrices, &local2, &mut detailed_pose);
            mapper.map_reverse(&detailed_pose, &mut target.joint_matrices);
            target.calculate_joint_states();
            ragdoll.drive_to_pose_using_motors(&mut c.w, &target);
            c.simulate_single_step();

            let mut simulated = vec![Affine3A::IDENTITY; 12];
            let root_offset = ragdoll.get_pose_matrices(&c.w, &mut simulated);
            let mut mapped = vec![Affine3A::IDENTITY; detailed.joint_count()];
            mapper.map(&simulated, &local2, &mut mapped);
            // Mapped joints sit on their ragdoll bodies (unless locked to their neutral bone
            // length), extra joints keep their bone lengths.
            for m in mapper.mappings() {
                if !mapper.is_joint_translation_locked(m.joint_idx2) {
                    let body =
                        to_vec3a(c.body(ragdoll.body_id(m.joint_idx1)).position() - root_offset);
                    assert!(mapped[m.joint_idx2].translation.abs_diff_eq(body, 1.0e-5));
                }
            }
            for u in mapper
                .unmapped()
                .iter()
                .filter(|u| u.parent_joint_idx.is_some())
            {
                let p = u.parent_joint_idx.unwrap();
                let length = (mapped[u.joint_idx].translation - mapped[p].translation).length();
                assert!((length - neutral_length(u.joint_idx)).abs() < 1.0e-5);
            }
            if lock_translations {
                for l in mapper.locked_translations() {
                    let p = l.parent_joint_idx.unwrap();
                    let length = (mapped[l.joint_idx].translation - mapped[p].translation).length();
                    assert!((length - neutral_length(l.joint_idx)).abs() < 1.0e-5);
                }
            }
        }
        assert!(max_constraint_gap(&c, &ragdoll) < 0.02);
    }
}

/// Piles of ragdolls in random dead poses dropped on the floor, each pile on its own spot, as
/// in the rig pile sample. Each ragdoll is posed, its motors aim for the pose, and it gets its
/// own collision group id.
fn rig_pile(
    c: &mut Ctx,
    origin: RVec3,
    piles_per_axis: usize,
    pile_size: usize,
    group_id: &mut u32,
) -> Vec<Ragdoll> {
    let settings = Arc::new(human::powered_settings(MotionType::Dynamic));
    let poses: Vec<SkeletonPose> = (0..4).map(|v| human::dead_pose(&settings, v)).collect();
    let mut random = TestRandom::new(1);
    let mut ragdolls = Vec::new();
    for row in 0..piles_per_axis {
        for col in 0..piles_per_axis {
            let half = (piles_per_axis - 1) as f32 / 2.0;
            let start = origin
                + RVec3::new(
                    (4.0 * (col as f32 - half)) as _,
                    0.0,
                    (4.0 * (row as f32 - half)) as _,
                );
            for i in 0..pile_size {
                let mut ragdoll = settings.create_ragdoll(*group_id, 0, &mut c.w).unwrap();
                *group_id += 1;
                let mut pose = poses[random.next_u64() as usize % poses.len()].clone();
                pose.set_root_offset(start);
                let root = &mut pose.joints[0];
                root.translation = Vec3A::new(0.0, 0.6 * (i + 1) as f32, 0.0);
                root.rotation = Quat::from_rotation_y(random.range(0.0, PI)) * root.rotation;
                pose.calculate_joint_matrices();
                ragdoll.set_pose(&mut c.w, &pose);
                ragdoll.drive_to_pose_using_motors(&mut c.w, &pose);
                ragdoll.add_to_physics_system(&mut c.w, Activation::Activate);
                ragdolls.push(ragdoll);
            }
        }
    }
    ragdolls
}

#[test]
fn a_rig_pile_settles_stably_and_identically_on_one_and_eight_threads() {
    let run = |threads: usize| {
        pool(threads).install(|| {
            let mut c = Ctx::default();
            c.create_floor();
            let ragdolls = rig_pile(&mut c, RVec3::ZERO, 2, 5, &mut 1);
            let mut hashes = Vec::new();
            for _ in 0..240 {
                c.simulate_single_step();
                hashes.push(hash_ragdolls(&c, &ragdolls));
                for r in &ragdolls {
                    assert!(max_speed(&c, r) < 20.0, "a ragdoll explodes");
                    assert!(
                        lowest_point(&c, r) > -0.1,
                        "a ragdoll falls through the floor"
                    );
                }
            }
            for r in &ragdolls {
                assert!(lowest_point(&c, r) > -0.025, "a ragdoll rests in the floor");
                assert!(max_constraint_gap(&c, r) < 0.05);
                // Piles of 5 dropped from up to 3 m end up lower.
                assert!(r.world_space_bounds(&c.w).max.y < 2.5);
            }
            hashes
        })
    };
    assert_eq!(run(1), run(8));
}

#[test]
fn ragdoll_piles_far_from_the_origin_settle_like_the_one_at_the_origin() {
    // Far away piles need double precision positions.
    let distances: &[f64] = if cfg!(feature = "double-precision") {
        &[0.0, 1.0e3, 1.0e5, 1.0e7]
    } else {
        &[0.0, 1.0e3]
    };
    let mut c = Ctx::default();
    let floor_shape = Arc::new(BoxShape::new(Vec3A::new(10.0, 1.0, 10.0), 0.0));
    let mut piles = Vec::new();
    let mut group_id = 1;
    for &d in distances {
        let origin = RVec3::splat((d / 3.0f64.sqrt()) as _);
        let floor = BodyCreationSettings::new(
            floor_shape.clone(),
            origin - RVec3::new(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            MotionType::Static,
            layers::NON_MOVING,
        );
        c.w.create_and_add_body(&floor, Activation::DontActivate)
            .unwrap();
        piles.push((origin, rig_pile(&mut c, origin, 1, 5, &mut group_id)));
    }
    c.simulate(6.0);
    // Positions relative to the pile's origin (world bounds are single precision).
    for (origin, ragdolls) in &piles {
        for &id in ragdolls.iter().flat_map(|r| r.body_ids()) {
            let local = to_vec3a(c.body(id).position() - *origin);
            assert!(local.y > 0.0, "pile at {origin} sinks: {local}");
            assert!(
                local.y < 3.0 && local.x.abs() < 8.0 && local.z.abs() < 8.0,
                "pile at {origin} scatters: {local}"
            );
        }
    }
}

#[test]
fn ragdolls_with_motors_roll_back_bit_for_bit() {
    for threads in [1, 8] {
        pool(threads).install(|| {
            let mut c = Ctx::default();
            c.create_floor();
            let ragdolls = rig_pile(&mut c, RVec3::ZERO, 1, 3, &mut 1);
            c.simulate(0.5);
            let mut recorder = StateRecorder::new();
            c.w.save_state(&mut recorder, StateRecorderState::ALL, None);
            let run = |c: &mut Ctx| {
                (0..60)
                    .map(|_| {
                        c.simulate_single_step();
                        hash_ragdolls(c, &ragdolls)
                    })
                    .collect::<Vec<_>>()
            };
            let first = run(&mut c);
            recorder.rewind();
            assert!(c.w.restore_state(&mut recorder, None));
            assert_eq!(run(&mut c), first);
        });
    }
}
