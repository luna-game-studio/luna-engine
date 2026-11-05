//! The reference engine's ragdoll unit tests, then acceptance scenes after its rig samples.

mod human;
mod samples;

use std::sync::Arc;

use super::*;
use crate::body::{Activation, MotionType, OverrideMassProperties};
use crate::constraints::{
    AnyConstraintSettings, ConstraintSubType, DistanceConstraintSettings, HingeConstraint,
    HingeConstraintSettings, MotorSettings, MotorState, SwingTwistConstraint,
    SwingTwistConstraintSettings,
};
use crate::layers::tests::{layers, test_layer_setup};
use crate::layers::{CollisionGroup, GroupFilter};
use crate::math::{Affine3A, PI, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::shape::{BoxShape, MassProperties, ShapeSubType};
use crate::skeleton::{Skeleton, SkeletonPose, slerp};
use crate::step::tests::{Ctx, assert_quat_approx};
use crate::stream::StreamReader;
use crate::test_util::assert_vec_approx;
use crate::world::PhysicsWorld;

const NUM_PARTS: usize = 4;
const HALF_EXTENT: f32 = 0.25;

/// Rest positions of the parts.
const POSITIONS: [Vec3A; NUM_PARTS] = [
    Vec3A::new(0.0, 0.0, 0.0),
    Vec3A::new(1.0, 0.0, 0.0),
    Vec3A::new(2.0, 0.0, 0.0),
    Vec3A::new(-1.0, 0.0, 0.0),
];

/// A ragdoll `3 -- 0 -- 1 -- 2`: 0 is the root, 1 and 3 hang on 0 with swing twist
/// constraints, 2 on 1 with a hinge.
fn create_settings(
    motion_type: MotionType,
    densities: Option<[f32; NUM_PARTS]>,
) -> RagdollSettings {
    let mut skeleton = Skeleton::new();
    skeleton.add_joint("Root", None);
    skeleton.add_joint("Child1", Some(0));
    skeleton.add_joint("Child2", Some(1));
    skeleton.add_joint("Child3", Some(0));

    let shape = Arc::new(BoxShape::new(Vec3A::splat(HALF_EXTENT), 0.05));
    let mut settings = RagdollSettings {
        skeleton: Arc::new(skeleton),
        ..Default::default()
    };
    for p in 0..NUM_PARTS {
        let mut body = BodyCreationSettings::new(
            shape.clone(),
            to_rvec3(POSITIONS[p]),
            Quat::IDENTITY,
            motion_type,
            layers::MOVING,
        );
        if let Some(d) = densities {
            body.override_mass_properties = OverrideMassProperties::CalculateInertia;
            body.mass_properties_override.mass = d[p] * (2.0 * HALF_EXTENT).powi(3);
        }
        settings.parts.push(RagdollPart {
            body,
            to_parent: None,
        });
    }

    for p in [1, 3] {
        let position = to_rvec3(0.5 * (POSITIONS[0] + POSITIONS[p]));
        let twist = (POSITIONS[p] - POSITIONS[0]).normalize();
        settings.parts[p].to_parent = Some(
            SwingTwistConstraintSettings {
                position1: position,
                position2: position,
                twist_axis1: twist,
                twist_axis2: twist,
                plane_axis1: Vec3A::Y,
                plane_axis2: Vec3A::Y,
                normal_half_cone_angle: 80.0f32.to_radians(),
                plane_half_cone_angle: 80.0f32.to_radians(),
                twist_min_angle: (-80.0f32).to_radians(),
                twist_max_angle: 80.0f32.to_radians(),
                ..Default::default()
            }
            .into(),
        );
    }

    let point = to_rvec3(0.5 * (POSITIONS[1] + POSITIONS[2]));
    settings.parts[2].to_parent = Some(
        HingeConstraintSettings {
            point1: point,
            point2: point,
            hinge_axis1: Vec3A::Z,
            hinge_axis2: Vec3A::Z,
            normal_axis1: Vec3A::X,
            normal_axis2: Vec3A::X,
            ..Default::default()
        }
        .into(),
    );

    settings.calculate_body_index_to_constraint_index();
    settings.calculate_constraint_index_to_body_idx_pair();
    settings
}

fn distance_constraint() -> AnyConstraintSettings {
    DistanceConstraintSettings::default().into()
}

/// Whether the group filter of the ragdoll lets parts `a` and `b` collide.
fn collision_enabled(filter: &Arc<dyn GroupFilter>, a: u32, b: u32) -> bool {
    let group = |sub| CollisionGroup::new(Some(filter.clone()), 0, sub);
    group(a).can_collide(&group(b))
}

/// Every part shares one filter and has its joint index as sub group.
fn shared_filter(settings: &RagdollSettings) -> Arc<dyn GroupFilter> {
    let filter = settings.parts[0]
        .body
        .collision_group
        .group_filter
        .clone()
        .unwrap();
    for (p, part) in settings.parts.iter().enumerate() {
        assert!(
            part.body
                .collision_group
                .same_filter(&settings.parts[0].body.collision_group)
        );
        assert_eq!(part.body.collision_group.sub_group_id, p as u32);
    }
    filter
}

fn diagonal(m: &MassProperties) -> Vec3A {
    Vec3A::new(m.inertia.x_axis.x, m.inertia.y_axis.y, m.inertia.z_axis.z)
}

#[test]
fn stabilize_without_joints_succeeds() {
    let mut settings = RagdollSettings::default();
    assert!(settings.stabilize());
}

#[test]
fn stabilize_limits_mass_ratios_and_raises_parent_inertia() {
    let densities = [1000.0, 10.0, 1000.0, 500.0];
    let mut settings = create_settings(MotionType::Dynamic, Some(densities));
    let original: Vec<MassProperties> = settings
        .parts
        .iter()
        .map(|p| p.body.mass_properties())
        .collect();
    let original_total: f32 = original.iter().map(|m| m.mass).sum();

    assert!(settings.stabilize());

    let mut total = 0.0;
    for p in &settings.parts {
        assert_eq!(
            p.body.override_mass_properties,
            OverrideMassProperties::MassAndInertiaProvided
        );
        total += p.body.mass_properties_override.mass;
    }
    // The total mass is kept.
    assert!((total - original_total).abs() <= 1.0e-3 * original_total);

    // Parent to child mass ratios are limited.
    for p in 1..NUM_PARTS {
        let parent = settings.skeleton.joint(p).parent_joint_index.unwrap();
        let ratio = settings.parts[p].body.mass_properties_override.mass
            / settings.parts[parent].body.mass_properties_override.mass;
        assert!(
            (0.8 - 1.0e-5..=1.2 + 1.0e-5).contains(&ratio),
            "ratio {ratio}"
        );
    }

    // The inertia is at least the original scaled to the new mass; the leaves get exactly that.
    for (p, (part, original)) in settings.parts.iter().zip(&original).enumerate() {
        let part = &part.body.mass_properties_override;
        let scaled = diagonal(original) * (part.mass / original.mass);
        let inertia = diagonal(part);
        if p == 2 || p == 3 {
            assert_vec_approx(inertia, scaled, 1.0e-3 * scaled.length());
        } else {
            assert!(inertia.cmpge(scaled * (1.0 - 1.0e-5)).all());
        }
    }

    // The root has two children: its inertia went up.
    let root = &settings.parts[0].body.mass_properties_override;
    let root_scaled = diagonal(&original[0]) * (root.mass / original[0].mass);
    assert!(diagonal(root).cmpgt(1.1 * root_scaled).all());
}

#[test]
fn stabilize_leaves_a_static_root_alone_and_starts_a_chain_per_child() {
    let densities = [1000.0, 10.0, 1000.0, 500.0];
    let mut settings = create_settings(MotionType::Dynamic, Some(densities));
    settings.parts[0].body.motion_type = MotionType::Static;
    let part3 = settings.parts[3].body.mass_properties();

    assert!(settings.stabilize());

    assert_eq!(
        settings.parts[0].body.override_mass_properties,
        OverrideMassProperties::CalculateInertia
    );

    // Part 3 is a chain on its own and keeps its mass.
    let p3 = &settings.parts[3].body;
    assert_eq!(
        p3.override_mass_properties,
        OverrideMassProperties::MassAndInertiaProvided
    );
    assert!((p3.mass_properties_override.mass - part3.mass).abs() <= 1.0e-6 * part3.mass);
    assert!(
        p3.mass_properties_override
            .inertia
            .abs_diff_eq(part3.inertia, 1.0e-6 * part3.mass)
    );

    // Parts 1 and 2 form a chain whose mass ratio is limited.
    let ratio = settings.parts[2].body.mass_properties_override.mass
        / settings.parts[1].body.mass_properties_override.mass;
    assert!((ratio - 1.2).abs() <= 1.0e-5);
}

#[test]
fn constraint_priorities_grow_towards_the_root() {
    let mut settings = create_settings(MotionType::Dynamic, None);
    settings.additional_constraints.push(AdditionalConstraint {
        body_idx: [1, 3],
        constraint: distance_constraint(),
    });
    const BASE: u32 = 10;
    settings.calculate_constraint_priorities(BASE);

    let priority = |p: usize| {
        settings.parts[p]
            .to_parent
            .as_ref()
            .unwrap()
            .common()
            .constraint_priority
    };
    assert_eq!(priority(1), BASE + 1);
    assert_eq!(priority(2), BASE);
    assert_eq!(priority(3), BASE);
    // An additional constraint takes the lower priority of its two bodies.
    assert_eq!(
        settings.additional_constraints[0]
            .constraint
            .common()
            .constraint_priority,
        BASE
    );
}

#[test]
fn parent_child_collisions_are_disabled_and_optionally_overlapping_parts_too() {
    {
        // Without a pose only parents and children stop colliding.
        let mut settings = create_settings(MotionType::Dynamic, None);
        settings.disable_parent_child_collisions(None, 0.0);
        let f = shared_filter(&settings);
        assert!(!collision_enabled(&f, 0, 1));
        assert!(!collision_enabled(&f, 1, 2));
        assert!(!collision_enabled(&f, 0, 3));
        assert!(collision_enabled(&f, 0, 2));
        assert!(collision_enabled(&f, 1, 3));
        assert!(collision_enabled(&f, 2, 3));
    }

    // A pose where 2 overlaps 0 and 3 is close to 1.
    let t = |x: f32, y: f32| Affine3A::from_translation(glam::Vec3::new(x, y, 0.0));
    let joint_matrices = [
        t(0.0, 0.0),
        t(1.0, 0.0),
        t(0.0, 0.4),
        t(1.0, 2.0 * HALF_EXTENT + 0.1),
    ];

    {
        // Overlapping parts stop colliding.
        let mut settings = create_settings(MotionType::Dynamic, None);
        settings.disable_parent_child_collisions(Some(&joint_matrices), 0.0);
        let f = shared_filter(&settings);
        assert!(!collision_enabled(&f, 0, 1));
        assert!(!collision_enabled(&f, 1, 2));
        assert!(!collision_enabled(&f, 0, 3));
        assert!(!collision_enabled(&f, 0, 2));
        assert!(collision_enabled(&f, 1, 3));
        assert!(collision_enabled(&f, 2, 3));
    }

    {
        // Parts closer than the separation distance too; the root is static (static vs dynamic).
        let mut settings = create_settings(MotionType::Dynamic, None);
        settings.parts[0].body.motion_type = MotionType::Static;
        settings.disable_parent_child_collisions(Some(&joint_matrices), 0.2);
        let f = shared_filter(&settings);
        assert!(!collision_enabled(&f, 0, 1));
        assert!(!collision_enabled(&f, 1, 2));
        assert!(!collision_enabled(&f, 0, 3));
        assert!(!collision_enabled(&f, 0, 2));
        assert!(!collision_enabled(&f, 1, 3));
        assert!(collision_enabled(&f, 2, 3));
    }

    {
        // Two static parts are not tested.
        let mut settings = create_settings(MotionType::Static, None);
        settings.disable_parent_child_collisions(Some(&joint_matrices), 0.2);
        let f = shared_filter(&settings);
        assert!(collision_enabled(&f, 0, 2));
        assert!(collision_enabled(&f, 1, 3));
    }
}

#[test]
fn settings_survive_a_binary_round_trip() {
    let mut settings = create_settings(MotionType::Dynamic, None);
    settings.additional_constraints.push(AdditionalConstraint {
        body_idx: [2, 3],
        constraint: distance_constraint(),
    });
    settings.disable_parent_child_collisions(None, 0.0);

    let mut data = Vec::new();
    settings.save_binary_state(&mut data);
    let restored = RagdollSettings::restore_binary_state(&mut StreamReader::new(&data)).unwrap();

    assert_eq!(*restored.skeleton, *settings.skeleton);
    assert_eq!(restored.parts.len(), NUM_PARTS);
    for (original, restored_part) in settings.parts.iter().zip(&restored.parts) {
        let (o, r) = (&original.body, &restored_part.body);
        assert_eq!(r.position, o.position);
        assert_eq!(r.motion_type, o.motion_type);
        assert_eq!(r.shape.sub_type(), ShapeSubType::Box);
        assert_eq!(
            r.collision_group.sub_group_id,
            o.collision_group.sub_group_id
        );
        assert!(r.collision_group.group_filter.is_some());
        assert!(
            r.collision_group
                .same_filter(&restored.parts[0].body.collision_group)
        );
        assert_eq!(
            restored_part
                .to_parent
                .as_ref()
                .map(AnyConstraintSettings::sub_type),
            original
                .to_parent
                .as_ref()
                .map(AnyConstraintSettings::sub_type)
        );
    }
    // Every part shares one shape again.
    assert!(Arc::ptr_eq(
        &restored.parts[0].body.shape,
        &restored.parts[3].body.shape
    ));

    let f = restored.parts[0]
        .body
        .collision_group
        .group_filter
        .clone()
        .unwrap();
    assert!(!collision_enabled(&f, 0, 1));
    assert!(!collision_enabled(&f, 1, 2));
    assert!(!collision_enabled(&f, 0, 3));
    assert!(collision_enabled(&f, 0, 2));

    assert_eq!(restored.additional_constraints.len(), 1);
    assert_eq!(restored.additional_constraints[0].body_idx, [2, 3]);
    assert_eq!(
        restored.additional_constraints[0].constraint.sub_type(),
        ConstraintSubType::Distance
    );

    // The lookup tables are rebuilt.
    assert_eq!(
        restored.body_index_to_constraint_index(),
        [None, Some(0), Some(1), Some(2)]
    );
    assert_eq!(
        restored.constraint_index_to_body_idx_pair(),
        [(0, 1), (1, 2), (0, 3), (2, 3)]
    );
    assert_eq!(restored.constraint_index_for_body_index(2), Some(1));
    assert_eq!(restored.body_indices_for_constraint_index(3), (2, 3));

    // Cut off data fails.
    assert!(
        RagdollSettings::restore_binary_state(&mut StreamReader::new(&data[..data.len() - 3]))
            .is_err()
    );
}

fn small_world(max_bodies: u32) -> PhysicsWorld {
    let (bp, obj_vs_bp, pairs) = test_layer_setup();
    PhysicsWorld::new(max_bodies, bp, obj_vs_bp, pairs)
}

#[test]
fn creating_a_ragdoll_without_room_for_its_bodies_fails_and_leaves_nothing_behind() {
    let mut w = small_world(2);
    let settings = Arc::new(create_settings(MotionType::Dynamic, None));
    assert!(settings.create_ragdoll(0, 0, &mut w).is_none());
    assert_eq!(w.num_bodies(), 0);
}

#[test]
fn ragdoll_life_cycle() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let mut s = create_settings(MotionType::Dynamic, None);
    s.additional_constraints.push(AdditionalConstraint {
        body_idx: [2, 3],
        constraint: distance_constraint(),
    });
    s.calculate_constraint_index_to_body_idx_pair();
    let settings = Arc::new(s);

    const USER_DATA: u64 = 0x1234567890abcdef;
    let mut ragdoll = settings.create_ragdoll(5, USER_DATA, &mut c.w).unwrap();
    assert!(Arc::ptr_eq(ragdoll.settings(), &settings));
    assert_eq!(ragdoll.body_count(), NUM_PARTS);
    assert_eq!(ragdoll.body_ids().len(), NUM_PARTS);
    assert_eq!(ragdoll.constraint_count(), NUM_PARTS);
    assert_eq!(c.w.num_bodies(), NUM_PARTS as u32);

    for (&id, position) in ragdoll.body_ids().iter().zip(POSITIONS) {
        assert_eq!(c.w.user_data(id), USER_DATA);
        assert_eq!(c.body(id).position(), to_rvec3(position));
        assert!(!c.w.is_added(id));
    }

    // The constraints join the right bodies.
    for i in 0..ragdoll.constraint_count() {
        let (b1, b2) = settings.body_indices_for_constraint_index(i);
        let constraint = ragdoll.constraint(&c.w, i);
        assert_eq!(constraint.body1(), ragdoll.body_id(b1));
        assert_eq!(constraint.body2(), ragdoll.body_id(b2));
    }
    assert_eq!(
        ragdoll.constraint(&c.w, 1).sub_type(),
        ConstraintSubType::Hinge
    );

    // Group ids.
    assert_eq!(c.body(ragdoll.body_id(2)).collision_group().group_id, 5);
    ragdoll.set_group_id(&mut c.w, 6);
    for &id in ragdoll.body_ids() {
        assert_eq!(c.body(id).collision_group().group_id, 6);
    }

    // Add without waking.
    ragdoll.add_to_physics_system(&mut c.w, Activation::DontActivate);
    for &id in ragdoll.body_ids() {
        assert!(c.w.is_added(id));
    }
    assert_eq!(c.w.constraints().len(), NUM_PARTS);
    assert!(!ragdoll.is_active(&c.w));
    // Constraints are reached through the world once added.
    assert_eq!(
        ragdoll.constraint(&c.w, 1).sub_type(),
        ConstraintSubType::Hinge
    );

    ragdoll.activate(&mut c.w);
    assert!(ragdoll.is_active(&c.w));

    let (root_position, root_rotation) = ragdoll.root_transform(&c.w);
    assert_eq!(root_position, to_rvec3(POSITIONS[0]));
    assert_eq!(root_rotation, Quat::IDENTITY);

    let bounds = ragdoll.world_space_bounds(&c.w);
    assert_vec_approx(
        bounds.min,
        Vec3A::new(-1.0 - HALF_EXTENT, -HALF_EXTENT, -HALF_EXTENT),
        1.0e-6,
    );
    assert_vec_approx(
        bounds.max,
        Vec3A::new(2.0 + HALF_EXTENT, HALF_EXTENT, HALF_EXTENT),
        1.0e-6,
    );

    // Velocities.
    let v = Vec3A::new(1.0, 2.0, 3.0);
    let w = Vec3A::new(0.1, 0.2, 0.3);
    ragdoll.set_linear_and_angular_velocity(&mut c.w, v, w);
    for &id in ragdoll.body_ids() {
        assert_eq!(c.w.linear_velocity(id), v);
        assert_eq!(c.w.angular_velocity(id), w);
    }
    ragdoll.set_linear_velocity(&mut c.w, 2.0 * v);
    for &id in ragdoll.body_ids() {
        assert_eq!(c.w.linear_velocity(id), 2.0 * v);
    }
    ragdoll.add_linear_velocity(&mut c.w, v);
    for &id in ragdoll.body_ids() {
        assert_vec_approx(c.w.linear_velocity(id), 3.0 * v, 1.0e-6);
    }
    ragdoll.set_linear_velocity(&mut c.w, Vec3A::ZERO);
    let impulse = Vec3A::new(10.0, 0.0, 0.0);
    ragdoll.add_impulse(&mut c.w, impulse);
    for &id in ragdoll.body_ids() {
        let inv_mass = c.body(id).motion_properties().unwrap().inverse_mass();
        assert_vec_approx(c.w.linear_velocity(id), impulse * inv_mass, 1.0e-6);
    }

    // Forget the warm start impulses and step: nothing breaks.
    ragdoll.reset_warm_start(&mut c.w);
    c.simulate_single_step();

    ragdoll.remove_from_physics_system(&mut c.w);
    for &id in ragdoll.body_ids() {
        assert!(!c.w.is_added(id));
    }
    assert!(c.w.constraints().is_empty());

    // Again.
    ragdoll.add_to_physics_system(&mut c.w, Activation::Activate);
    assert!(ragdoll.is_active(&c.w));
    ragdoll.remove_from_physics_system(&mut c.w);
    assert!(c.w.constraints().is_empty());

    // Destroying the ragdoll destroys its bodies.
    ragdoll.destroy(&mut c.w);
    assert_eq!(c.w.num_bodies(), 0);
}

#[test]
fn set_pose_teleports_the_bodies_and_get_pose_reads_it_back() {
    let mut c = Ctx::default();
    let settings = Arc::new(create_settings(MotionType::Dynamic, None));
    let mut ragdoll = settings.create_ragdoll(0, 0, &mut c.w).unwrap();
    ragdoll.add_to_physics_system(&mut c.w, Activation::DontActivate);

    let mut pose = SkeletonPose::new(settings.skeleton.clone());
    pose.set_root_offset(RVec3::new(5.0, 6.0, 7.0));
    pose.joints[0].rotation = Quat::from_rotation_y(0.1 * PI);
    pose.joints[1].translation = Vec3A::new(1.0, 0.0, 0.0);
    pose.joints[1].rotation = Quat::from_rotation_z(0.2 * PI);
    pose.joints[2].translation = Vec3A::new(1.0, 0.0, 0.0);
    pose.joints[2].rotation = Quat::from_rotation_z(0.3 * PI);
    pose.joints[3].translation = Vec3A::new(-1.0, 0.0, 0.0);
    pose.joints[3].rotation = Quat::from_rotation_x(0.4 * PI);
    pose.calculate_joint_matrices();

    ragdoll.set_pose(&mut c.w, &pose);
    for p in 0..NUM_PARTS {
        let body = c.body(ragdoll.body_id(p));
        let expected = pose.root_offset() + to_rvec3(pose.joint_matrices[p].translation);
        assert_vec_approx(to_vec3a(body.position()), to_vec3a(expected), 1.0e-5);
        let expected_rotation = Quat::from_mat3a(&pose.joint_matrices[p].matrix3);
        assert_quat_approx(body.rotation(), expected_rotation, 1.0e-5);
    }

    let mut result = SkeletonPose::new(settings.skeleton.clone());
    ragdoll.get_pose(&c.w, &mut result);
    assert_vec_approx(
        to_vec3a(result.root_offset()),
        to_vec3a(pose.root_offset()),
        1.0e-5,
    );
    for p in 0..NUM_PARTS {
        assert!(result.joint_matrices[p].abs_diff_eq(pose.joint_matrices[p], 1.0e-5));
    }

    // Back to the identity pose.
    ragdoll.set_pose_matrices(&mut c.w, RVec3::ZERO, &[Affine3A::IDENTITY; NUM_PARTS]);
    let (position, rotation) = ragdoll.root_transform(&c.w);
    assert_eq!(position, RVec3::ZERO);
    assert_eq!(rotation, Quat::IDENTITY);

    ragdoll.remove_from_physics_system(&mut c.w);
}

#[test]
fn a_kinematic_ragdoll_reaches_the_pose_it_is_driven_to_in_one_step() {
    let mut c = Ctx::default();
    let settings = Arc::new(create_settings(MotionType::Kinematic, None));
    let mut ragdoll = settings.create_ragdoll(0, 0, &mut c.w).unwrap();
    ragdoll.add_to_physics_system(&mut c.w, Activation::Activate);

    let mut pose = SkeletonPose::new(settings.skeleton.clone());
    pose.set_root_offset(RVec3::new(1.0, 2.0, 3.0));
    pose.joints[0].rotation = Quat::from_rotation_y(0.1 * PI);
    for (p, joint) in pose.joints.iter_mut().enumerate().skip(1) {
        let parent = settings.skeleton.joint(p).parent_joint_index.unwrap();
        joint.translation = POSITIONS[p] - POSITIONS[parent];
    }
    pose.joints[2].rotation = Quat::from_rotation_z(0.25 * PI);
    pose.calculate_joint_matrices();

    for use_matrices in [false, true] {
        if use_matrices {
            ragdoll.drive_to_pose_using_kinematics_matrices(
                &mut c.w,
                pose.root_offset(),
                &pose.joint_matrices,
                c.dt,
            );
        } else {
            ragdoll.drive_to_pose_using_kinematics(&mut c.w, &pose, c.dt);
        }
        c.simulate_single_step();

        for p in 0..NUM_PARTS {
            let body = c.body(ragdoll.body_id(p));
            let expected = pose.root_offset() + to_rvec3(pose.joint_matrices[p].translation);
            assert_vec_approx(to_vec3a(body.position()), to_vec3a(expected), 1.0e-4);
            let expected_rotation = Quat::from_mat3a(&pose.joint_matrices[p].matrix3);
            assert_quat_approx(body.rotation(), expected_rotation, 1.0e-4);
        }

        pose.set_root_offset(pose.root_offset() + RVec3::new(0.0, 1.0, 0.0));
    }

    ragdoll.remove_from_physics_system(&mut c.w);
}

#[test]
fn motors_drive_the_ragdoll_to_a_pose() {
    for use_velocity in [false, true] {
        let mut c = Ctx::default();
        c.zero_gravity();

        // A static root.
        let mut s = create_settings(MotionType::Dynamic, None);
        s.parts[0].body.motion_type = MotionType::Static;
        s.disable_parent_child_collisions(None, 0.0);

        // The default motors are too weak to reach the pose.
        let motor = MotorSettings::new(10.0, 1.0, f32::MAX, f32::MAX);
        for part in &mut s.parts {
            part.body.allow_sleeping = false;
            match &mut part.to_parent {
                Some(AnyConstraintSettings::SwingTwist(st)) => {
                    st.swing_motor_settings = motor;
                    st.twist_motor_settings = motor;
                }
                Some(AnyConstraintSettings::Hinge(h)) => h.motor_settings = motor,
                _ => {}
            }
        }
        let settings = Arc::new(s);
        let mut ragdoll = settings.create_ragdoll(0, 0, &mut c.w).unwrap();
        ragdoll.add_to_physics_system(&mut c.w, Activation::Activate);

        let mut target = SkeletonPose::new(settings.skeleton.clone());
        target.joints[1].rotation = Quat::from_rotation_y(30.0f32.to_radians());
        target.joints[2].rotation = Quat::from_rotation_z(45.0f32.to_radians());
        target.joints[3].rotation = Quat::from_rotation_x(20.0f32.to_radians());

        if use_velocity {
            // Interpolate from the rest pose to the target over 1 s, then settle for 1 s.
            let mut prev = SkeletonPose::new(settings.skeleton.clone());
            let num_steps = (1.0 / c.dt).round() as u32;
            for step in 1..=2 * num_steps {
                let mut pose = SkeletonPose::new(settings.skeleton.clone());
                let fraction = (step as f32 / num_steps as f32).min(1.0);
                for p in 0..NUM_PARTS {
                    pose.joints[p].rotation =
                        slerp(Quat::IDENTITY, target.joints[p].rotation, fraction);
                }
                ragdoll.drive_to_pose_using_motors_with_velocity(&mut c.w, &prev, &pose, c.dt);
                c.simulate_single_step();
                prev = pose;
            }
        } else {
            ragdoll.drive_to_pose_using_motors(&mut c.w, &target);
            c.simulate(3.0);
        }

        let expected = if use_velocity {
            MotorState::PositionAndVelocity
        } else {
            MotorState::Position
        };
        let st_index = settings.constraint_index_for_body_index(1).unwrap();
        let st = ragdoll
            .constraint(&c.w, st_index)
            .downcast_ref::<SwingTwistConstraint>()
            .unwrap();
        assert_eq!(st.swing_motor_state(), expected);
        assert_eq!(st.twist_motor_state(), expected);
        let hinge_index = settings.constraint_index_for_body_index(2).unwrap();
        let hinge = ragdoll
            .constraint(&c.w, hinge_index)
            .downcast_ref::<HingeConstraint>()
            .unwrap();
        assert_eq!(hinge.motor_state(), expected);

        let mut result = SkeletonPose::new(settings.skeleton.clone());
        ragdoll.get_pose(&c.w, &mut result);
        result.calculate_joint_states();
        for p in 1..NUM_PARTS {
            assert_quat_approx(result.joints[p].rotation, target.joints[p].rotation, 1.0e-2);
        }

        ragdoll.remove_from_physics_system(&mut c.w);
    }
}

#[test]
fn a_ragdoll_assembled_from_its_bodies_and_constraints_poses_them() {
    let mut c = Ctx::default();
    let settings = Arc::new(create_settings(MotionType::Dynamic, None));
    let mut original = settings.create_ragdoll(1, 0, &mut c.w).unwrap();
    original.add_to_physics_system(&mut c.w, Activation::Activate);
    let bodies = original.body_ids().to_vec();
    let constraints: Vec<ConstraintId> = (0..original.constraint_count())
        .map(|i| original.constraint_id(i).unwrap())
        .collect();
    let ragdoll = Ragdoll::from_parts(settings.clone(), bodies.clone(), constraints.clone());
    assert_eq!(ragdoll.body_ids(), &bodies[..]);
    assert_eq!(ragdoll.constraint_id(1), Some(constraints[1]));
    let mut pose = SkeletonPose::new(settings.skeleton.clone());
    ragdoll.get_pose(&c.w, &mut pose);
    pose.set_root_offset(pose.root_offset() + RVec3::new(0.0, 3.0, 0.0));
    ragdoll.set_pose(&mut c.w, &pose);
    assert_vec_approx(
        to_vec3a(c.w.body(bodies[0]).unwrap().position()),
        Vec3A::new(0.0, 3.0, 0.0),
        1.0e-5,
    );
}
