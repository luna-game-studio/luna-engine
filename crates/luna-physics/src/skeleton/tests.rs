use std::sync::Arc;

use super::*;
use crate::math::{Affine3A, PI, Quat, RVec3, Vec3A};
use crate::stream::StreamReader;
use crate::test_util::assert_vec_approx;

/// Root -> Spine -> Head and Root -> Leg.
fn small_skeleton() -> Skeleton {
    let mut s = Skeleton::new();
    let root = s.add_joint("Root", None);
    let spine = s.add_joint("Spine", Some(root));
    s.add_joint("Head", Some(spine));
    s.add_joint("Leg", Some(root));
    s
}

fn assert_affine_approx(a: &Affine3A, b: &Affine3A, tolerance: f32) {
    assert!(
        a.abs_diff_eq(*b, tolerance),
        "{a:?} differs from {b:?} by more than {tolerance}"
    );
}

#[test]
fn joints_added_by_name_get_their_parent_indices_from_the_names() {
    let mut s = Skeleton::new();
    s.add_joint_named("Head", "Spine");
    s.add_joint_named("Spine", "Root");
    s.add_joint_named("Root", "");
    assert_eq!(s.joint(0).parent_joint_index, None);
    s.calculate_parent_joint_indices();
    assert_eq!(s.joint(0).parent_joint_index, Some(1));
    assert_eq!(s.joint(1).parent_joint_index, Some(2));
    assert_eq!(s.joint(2).parent_joint_index, None);
    assert_eq!(s.joint_index("Spine"), Some(1));
    assert_eq!(s.joint_index("Tail"), None);
    // Children come before their parents here.
    assert!(!s.are_joints_correctly_ordered());
}

#[test]
fn joints_added_by_index_record_the_parent_name_and_are_ordered() {
    let s = small_skeleton();
    assert_eq!(s.joint_count(), 4);
    assert_eq!(s.joint(2).parent_name, "Spine");
    assert_eq!(s.joint(0).parent_name, "");
    assert!(s.are_joints_correctly_ordered());
}

#[test]
fn skeleton_binary_round_trip_keeps_names_and_parents() {
    let s = small_skeleton();
    let mut data = Vec::new();
    s.save_binary_state(&mut data);
    let back = Skeleton::restore_binary_state(&mut StreamReader::new(&data)).unwrap();
    assert_eq!(back, s);
    // Cut off data fails.
    assert!(
        Skeleton::restore_binary_state(&mut StreamReader::new(&data[..data.len() - 1])).is_err()
    );
}

#[test]
fn joint_matrices_concatenate_down_the_hierarchy_and_back() {
    let skeleton = Arc::new(small_skeleton());
    let mut pose = SkeletonPose::new(skeleton);
    pose.joints[0].rotation = Quat::from_rotation_y(0.5 * PI);
    pose.joints[1].translation = Vec3A::new(0.0, 1.0, 0.0);
    pose.joints[2].translation = Vec3A::new(1.0, 0.0, 0.0);
    pose.joints[2].rotation = Quat::from_rotation_z(0.5 * PI);
    pose.joints[3].translation = Vec3A::new(0.0, -1.0, 0.0);
    pose.calculate_joint_matrices();

    // The root turns 90 degrees around Y, so the head's local +X ends up along -Z.
    assert_vec_approx(
        pose.joint_matrices[2].translation,
        Vec3A::new(0.0, 1.0, -1.0),
        1.0e-6,
    );
    assert_vec_approx(
        pose.joint_matrices[3].translation,
        Vec3A::new(0.0, -1.0, 0.0),
        1.0e-6,
    );
    let head_x = pose.joint_matrices[2].transform_vector3a(Vec3A::X);
    // The head is turned 90 degrees around Z inside the turned root: its X points up.
    assert_vec_approx(head_x, Vec3A::Y, 1.0e-6);

    // Model space back to local space.
    let expected = pose.joints.clone();
    for j in &mut pose.joints {
        *j = JointState::default();
    }
    pose.calculate_joint_states();
    for (a, b) in pose.joints.iter().zip(&expected) {
        assert_vec_approx(a.translation, b.translation, 1.0e-6);
        assert!(
            a.rotation.abs_diff_eq(b.rotation, 1.0e-6)
                || a.rotation.abs_diff_eq(-b.rotation, 1.0e-6)
        );
    }

    let mut local = vec![Affine3A::IDENTITY; 4];
    pose.calculate_local_space_joint_matrices(&mut local);
    assert_affine_approx(&local[2], &expected[2].to_matrix(), 1.0e-6);
}

#[test]
fn the_root_offset_is_kept_apart_from_the_joint_matrices() {
    let mut pose = SkeletonPose::new(Arc::new(small_skeleton()));
    pose.set_root_offset(RVec3::new(10.0, 0.0, 0.0));
    pose.calculate_joint_matrices();
    assert_eq!(pose.root_offset(), RVec3::new(10.0, 0.0, 0.0));
    assert_eq!(pose.joint_matrices[0], Affine3A::IDENTITY);
}

fn two_key_animation(looping: bool) -> SkeletalAnimation {
    let key = |time: f32, angle: f32, x: f32| Keyframe {
        time,
        state: JointState {
            rotation: Quat::from_rotation_z(angle),
            translation: Vec3A::new(x, 0.0, 0.0),
        },
    };
    SkeletalAnimation {
        animated_joints: vec![AnimatedJoint {
            joint_name: "Spine".into(),
            keyframes: vec![
                key(0.0, 0.0, 0.0),
                key(1.0, 0.5 * PI, 2.0),
                key(2.0, 0.0, 4.0),
            ],
        }],
        is_looping: looping,
    }
}

#[test]
fn sampling_interpolates_between_keyframes() {
    let anim = two_key_animation(true);
    assert_eq!(anim.duration(), 2.0);
    let mut pose = SkeletonPose::new(Arc::new(small_skeleton()));
    anim.sample(0.5, &mut pose);
    let spine = pose.joints[1];
    assert_vec_approx(spine.translation, Vec3A::new(1.0, 0.0, 0.0), 1.0e-6);
    // Spherical interpolation: halfway is 45 degrees.
    assert!(
        spine
            .rotation
            .abs_diff_eq(Quat::from_rotation_z(0.25 * PI), 1.0e-6)
    );
    // Other joints are left alone.
    assert_eq!(pose.joints[0], JointState::default());
}

#[test]
fn a_looping_animation_wraps_and_a_one_shot_animation_holds_its_last_key() {
    let mut pose = SkeletonPose::new(Arc::new(small_skeleton()));
    two_key_animation(true).sample(2.5, &mut pose);
    assert_vec_approx(
        pose.joints[1].translation,
        Vec3A::new(1.0, 0.0, 0.0),
        1.0e-6,
    );
    two_key_animation(false).sample(2.5, &mut pose);
    assert_vec_approx(
        pose.joints[1].translation,
        Vec3A::new(4.0, 0.0, 0.0),
        1.0e-6,
    );
    // Exactly on a key.
    two_key_animation(false).sample(1.0, &mut pose);
    assert_vec_approx(
        pose.joints[1].translation,
        Vec3A::new(2.0, 0.0, 0.0),
        1.0e-6,
    );
}

#[test]
fn scaling_joints_scales_the_keyframe_translations() {
    let mut anim = two_key_animation(true);
    anim.scale_joints(0.5);
    let mut pose = SkeletonPose::new(Arc::new(small_skeleton()));
    anim.sample(1.0, &mut pose);
    assert_vec_approx(
        pose.joints[1].translation,
        Vec3A::new(1.0, 0.0, 0.0),
        1.0e-6,
    );
}

#[test]
fn animation_binary_round_trip() {
    let anim = two_key_animation(false);
    let mut data = Vec::new();
    anim.save_binary_state(&mut data);
    let back = SkeletalAnimation::restore_binary_state(&mut StreamReader::new(&data)).unwrap();
    assert_eq!(back, anim);
    assert!(SkeletalAnimation::restore_binary_state(&mut StreamReader::new(&data[..5])).is_err());
}

#[test]
fn slerp_takes_the_short_way_and_handles_nearly_equal_rotations() {
    let a = Quat::from_rotation_x(0.1);
    let b = -Quat::from_rotation_x(0.3);
    let half = slerp(a, b, 0.5);
    assert!(half.abs_diff_eq(Quat::from_rotation_x(0.2), 1.0e-6));
    let c = Quat::from_rotation_x(1.0e-5);
    assert!(slerp(a, a * c, 0.5).abs_diff_eq(a * Quat::from_rotation_x(0.5e-5), 1.0e-6));
}

/// Ragdoll skeleton: A -> B -> C.
fn low_detail() -> Skeleton {
    let mut s = Skeleton::new();
    let a = s.add_joint("A", None);
    let b = s.add_joint("B", Some(a));
    s.add_joint("C", Some(b));
    s
}

/// Animation skeleton: Extra -> A -> A1 -> A2 -> B -> C -> CFinger; Extra and CFinger have no
/// ragdoll joint, A1 and A2 sit between mapped joints.
fn high_detail() -> Skeleton {
    let mut s = Skeleton::new();
    let mut parent = None;
    for name in ["Extra", "A", "A1", "A2", "B", "C", "CFinger"] {
        parent = Some(s.add_joint(name, parent));
    }
    s
}

fn translation(x: f32, y: f32, z: f32) -> Affine3A {
    Affine3A::from_translation(glam::Vec3::new(x, y, z))
}

/// Neutral poses: everything stacked along Y; C of the animation skeleton is turned 90 degrees
/// around X relative to the ragdoll's.
fn neutral_poses() -> (Vec<Affine3A>, Vec<Affine3A>) {
    let n1 = vec![
        translation(0.0, 0.0, 0.0),
        translation(0.0, 3.0, 0.0),
        translation(0.0, 4.0, 0.0),
    ];
    let n2 = vec![
        translation(0.0, -1.0, 0.0),
        translation(0.0, 0.0, 0.0),
        translation(0.0, 1.0, 0.0),
        translation(0.0, 2.0, 0.0),
        translation(0.0, 3.0, 0.0),
        translation(0.0, 4.0, 0.0) * Affine3A::from_rotation_x(0.5 * PI),
        translation(0.0, 4.5, 0.0),
    ];
    (n1, n2)
}

fn mapper() -> (SkeletonMapper, Vec<Affine3A>) {
    let (n1, n2) = neutral_poses();
    let mut m = SkeletonMapper::default();
    m.initialize(
        &low_detail(),
        &n1,
        &high_detail(),
        &n2,
        SkeletonMapper::default_can_map_joint,
    );
    // Local space neutral pose of the animation skeleton.
    let s2 = high_detail();
    let local2 = (0..n2.len())
        .map(|i| match s2.joint(i).parent_joint_index {
            Some(p) => n2[p].inverse() * n2[i],
            None => n2[i],
        })
        .collect();
    (m, local2)
}

#[test]
fn mapper_finds_direct_mappings_chains_and_unmapped_joints() {
    let (m, _) = mapper();
    let pairs: Vec<_> = m
        .mappings()
        .iter()
        .map(|m| (m.joint_idx1, m.joint_idx2))
        .collect();
    assert_eq!(pairs, [(0, 1), (1, 4), (2, 5)]);
    assert_eq!(m.chains().len(), 1);
    assert_eq!(m.chains()[0].joint_indices1, [0, 1]);
    assert_eq!(m.chains()[0].joint_indices2, [1, 2, 3, 4]);
    let unmapped: Vec<_> = m
        .unmapped()
        .iter()
        .map(|u| (u.joint_idx, u.parent_joint_idx))
        .collect();
    assert_eq!(unmapped, [(0, None), (6, Some(5))]);
    assert_eq!(m.mapped_joint_idx(1), Some(4));
    assert_eq!(m.mapped_joint_idx(3), None);
    // The transform between the two C joints is the 90 degree turn.
    assert_affine_approx(
        &m.mappings()[2].joint1_to_2,
        &Affine3A::from_rotation_x(0.5 * PI),
        1.0e-6,
    );
}

/// The ragdoll bent over: B and C lie along -X, turned 90 degrees around Z.
fn bent_ragdoll_pose(b_x: f32) -> Vec<Affine3A> {
    let turn = Affine3A::from_rotation_z(0.5 * PI);
    vec![
        Affine3A::IDENTITY,
        translation(b_x, 0.0, 0.0) * turn,
        translation(b_x - 1.0, 0.0, 0.0) * turn,
    ]
}

#[test]
fn mapping_copies_mapped_joints_reorients_chains_and_fills_in_the_rest() {
    let (m, local2) = mapper();
    let pose1 = bent_ragdoll_pose(-3.0);
    let mut pose2 = vec![Affine3A::IDENTITY; 7];
    m.map(&pose1, &local2, &mut pose2);
    let t = |i: usize| pose2[i].translation;
    assert_vec_approx(t(4), Vec3A::new(-3.0, 0.0, 0.0), 1.0e-5);
    assert_vec_approx(t(5), Vec3A::new(-4.0, 0.0, 0.0), 1.0e-5);
    // The chain from A to B is turned to point at B: the in-between joints follow.
    assert_vec_approx(t(2), Vec3A::new(-1.0, 0.0, 0.0), 1.0e-5);
    assert_vec_approx(t(3), Vec3A::new(-2.0, 0.0, 0.0), 1.0e-5);
    assert_vec_approx(pose2[1].transform_vector3a(Vec3A::Y), -Vec3A::X, 1.0e-5);
    // Unmapped joints take their local pose.
    assert_vec_approx(t(0), Vec3A::new(0.0, -1.0, 0.0), 1.0e-5);
    assert_vec_approx(t(6), Vec3A::new(-4.5, 0.0, 0.0), 1.0e-5);

    // And back to the ragdoll. The start of a chain keeps the turn the chain gave it.
    let mut back = vec![Affine3A::IDENTITY; 3];
    m.map_reverse(&pose2, &mut back);
    assert_affine_approx(&back[0], &Affine3A::from_rotation_z(0.5 * PI), 1.0e-5);
    assert_affine_approx(&back[1], &pose1[1], 1.0e-5);
    assert_affine_approx(&back[2], &pose1[2], 1.0e-5);
}

#[test]
fn locked_translations_keep_the_neutral_bone_lengths() {
    let (mut m, local2) = mapper();
    let (_, n2) = neutral_poses();
    m.lock_all_translations(&high_detail(), &n2);
    let locked: Vec<_> = m
        .locked_translations()
        .iter()
        .map(|l| l.joint_idx)
        .collect();
    assert_eq!(locked, [2, 3, 4, 5, 6]);
    assert!(m.is_joint_translation_locked(4));
    assert!(!m.is_joint_translation_locked(1));

    // The ragdoll stretched B half a meter away from A.
    let pose1 = bent_ragdoll_pose(-3.5);
    let mut pose2 = vec![Affine3A::IDENTITY; 7];
    m.map(&pose1, &local2, &mut pose2);
    assert_vec_approx(pose2[4].translation, Vec3A::new(-3.0, 0.0, 0.0), 1.0e-5);
    assert_vec_approx(pose2[5].translation, Vec3A::new(-4.0, 0.0, 0.0), 1.0e-5);
    assert_vec_approx(pose2[6].translation, Vec3A::new(-4.5, 0.0, 0.0), 1.0e-5);
}

#[test]
fn from_to_rotates_one_direction_onto_another() {
    let q = quat_from_to(Vec3A::X, Vec3A::new(0.0, 2.0, 0.0));
    assert_vec_approx(q * Vec3A::X, Vec3A::Y, 1.0e-6);
    // Opposite directions take one of the 180 degree turns.
    let q = quat_from_to(Vec3A::X, -Vec3A::X);
    assert_vec_approx(q * Vec3A::X, -Vec3A::X, 1.0e-6);
    assert_eq!(quat_from_to(Vec3A::ZERO, Vec3A::X), Quat::IDENTITY);
}
