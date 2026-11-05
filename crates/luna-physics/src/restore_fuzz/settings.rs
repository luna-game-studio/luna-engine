//! Corrupted creation settings, constraint and vehicle settings, scenes, skeletons, animations,
//! ragdolls and group filters.

use std::sync::Arc;

use super::*;
use crate::body::BodyId;
use crate::constraints::AnyConstraintSettings;
use crate::constraints::serialize::tests::{TetherSettings, all_settings, restore_tether};
use crate::layers::{CollisionGroup, GroupFilter, GroupFilterTable};
use crate::object_stream::read_object;
use crate::object_stream::tests::jolt_asset;
use crate::ragdoll::RagdollSettings;
use crate::scene::PhysicsScene;
use crate::scene::tests::scene;
use crate::serialize::{
    GroupFilterToIdMap, IdToGroupFilterMap, register_constraint_type, restore_group_filter,
    save_group_filter,
};
use crate::skeleton::{SkeletalAnimation, Skeleton, SkeletonPose};
use crate::soft_body::{IdToSharedSettingsMap, SharedSettingsToIdMap, SoftBodyCreationSettings};
use crate::stream::StreamIn;
use crate::vehicle::tests::serialize::all_vehicles;
use crate::vehicle::{VehicleCollisionTesterRay, VehicleConstraint, VehicleConstraintSettings};

fn save(f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = Vec::new();
    f(&mut out);
    out
}

fn reader(data: &[u8]) -> StreamReader<'_> {
    StreamReader::new(data)
}

/// A static floor under the origin.
fn add_floor(w: &mut PhysicsWorld) {
    let floor = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::new(50.0, 1.0, 50.0), 0.05)),
        RVec3::new(0.0, -1.0, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        0,
    );
    w.create_and_add_body(&floor, Activation::Activate).unwrap();
}

fn use_body(settings: BodyCreationSettings) {
    let mut w = fuzz_world();
    add_floor(&mut w);
    w.create_and_add_body(&settings, Activation::Activate)
        .unwrap();
    step(&mut w);
}

fn use_soft_body(settings: SoftBodyCreationSettings) {
    let mut w = fuzz_world();
    add_floor(&mut w);
    let id = w.create_soft_body(&settings).unwrap();
    let state = w.add_bodies_prepare(&[id]);
    w.add_bodies_finalize(state, Activation::Activate);
    step(&mut w);
}

/// Two boxes joined by the constraint, on a floor.
fn use_constraint(settings: AnyConstraintSettings) {
    let mut w = fuzz_world();
    add_floor(&mut w);
    let ids: Vec<BodyId> = [0.0, 1.0]
        .map(|x| {
            let b = BodyCreationSettings::new(
                Arc::new(BoxShape::new(Vec3A::splat(0.4), 0.05)),
                RVec3::new(x, 1.0, 0.0),
                Quat::IDENTITY,
                MotionType::Dynamic,
                0,
            );
            w.create_and_add_body(&b, Activation::Activate).unwrap()
        })
        .to_vec();
    w.create_constraint(&settings, ids[0], ids[1]).unwrap();
    step(&mut w);
}

pub(super) fn use_vehicle(settings: VehicleConstraintSettings) {
    let mut w = fuzz_world();
    add_floor(&mut w);
    let body = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::new(0.9, 0.2, 2.0), 0.05)),
        RVec3::new(0.0, 2.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        0,
    );
    let id = w.create_and_add_body(&body, Activation::Activate).unwrap();
    let mut vehicle = VehicleConstraint::new(w.body(id).unwrap(), &settings);
    vehicle.set_vehicle_collision_tester(Arc::new(VehicleCollisionTesterRay::with_layer(0)));
    w.add_vehicle_constraint(vehicle);
    step(&mut w);
}

pub(super) fn use_scene(scene: PhysicsScene) {
    let mut w = fuzz_world();
    scene.create_bodies(&mut w);
    step(&mut w);
}

pub(super) fn use_skeleton(skeleton: Skeleton) {
    let mut pose = SkeletonPose::new(Arc::new(skeleton));
    pose.calculate_joint_matrices();
    pose.calculate_joint_states();
}

pub(super) fn use_animation(animation: SkeletalAnimation) {
    let ragdoll: RagdollSettings = read_object(&jolt_asset("Human.tof")).unwrap();
    let mut pose = SkeletonPose::new(ragdoll.skeleton.clone());
    for time in [0.0, 0.3, 100.0] {
        animation.sample(time, &mut pose);
    }
    pose.calculate_joint_matrices();
}

pub(super) fn use_ragdoll(settings: RagdollSettings) {
    let settings = Arc::new(settings);
    let mut w = fuzz_world();
    add_floor(&mut w);
    let mut ragdoll = settings.create_ragdoll(1, 0, &mut w).unwrap();
    ragdoll.add_to_physics_system(&mut w, Activation::Activate);
    let mut pose = SkeletonPose::new(settings.skeleton.clone());
    ragdoll.get_pose(&w, &mut pose);
    step(&mut w);
}

fn use_group_filter(filter: Arc<dyn GroupFilter>) {
    for (a, b) in [(0, 1), (3, 2), (0, 40), (u32::MAX, 7)] {
        let g1 = CollisionGroup::new(Some(filter.clone()), 0, a);
        let g2 = CollisionGroup::new(Some(filter.clone()), 0, b);
        g1.can_collide(&g2);
    }
}

fn body_inputs() -> Vec<Vec<u8>> {
    scene()
        .bodies
        .iter()
        .map(|b| {
            save(|out| {
                let (mut s, mut m, mut g) = Default::default();
                b.save_with_children(out, &mut s, &mut m, &mut g);
            })
        })
        .collect()
}

fn restore_body(data: &[u8]) -> Option<BodyCreationSettings> {
    let (mut s, mut m, mut g) = (
        IdToShapeMap::new(),
        IdToMaterialMap::new(),
        IdToGroupFilterMap::new(),
    );
    BodyCreationSettings::restore_with_children(&mut reader(data), &mut s, &mut m, &mut g).ok()
}

fn soft_body_input() -> Vec<u8> {
    save(|out| {
        let (mut s, mut m, mut g) = (
            SharedSettingsToIdMap::new(),
            MaterialToIdMap::new(),
            GroupFilterToIdMap::new(),
        );
        scene().soft_bodies[0].save_with_children(out, &mut s, &mut m, &mut g);
    })
}

fn restore_soft_body(data: &[u8]) -> Option<SoftBodyCreationSettings> {
    let (mut s, mut m, mut g) = (
        IdToSharedSettingsMap::new(),
        IdToMaterialMap::new(),
        IdToGroupFilterMap::new(),
    );
    SoftBodyCreationSettings::restore_with_children(&mut reader(data), &mut s, &mut m, &mut g).ok()
}

fn constraint_inputs() -> Vec<Vec<u8>> {
    register_constraint_type::<TetherSettings>(restore_tether);
    let mut all = all_settings();
    all.push(AnyConstraintSettings::User(Box::new(TetherSettings {
        common: Default::default(),
        length: 2.5,
    })));
    all.iter()
        .map(|c| save(|out| c.save_binary_state(out)))
        .collect()
}

fn restore_constraint(data: &[u8]) -> Option<AnyConstraintSettings> {
    AnyConstraintSettings::restore_binary_state(&mut reader(data)).ok()
}

fn human() -> RagdollSettings {
    read_object(&jolt_asset("Human.tof")).unwrap()
}

/// Every settings restore, `cases` corruptions per input.
fn fuzz_settings(cases: usize) {
    let mut failures = Vec::new();
    let f = &mut failures;
    for (i, valid) in body_inputs().iter().enumerate() {
        let label = format!("body {i}");
        fuzz(
            f,
            &label,
            valid,
            cases,
            100 + i as u64,
            restore_body,
            use_body,
        );
    }
    let valid = soft_body_input();
    fuzz(
        f,
        "soft body",
        &valid,
        cases,
        200,
        restore_soft_body,
        use_soft_body,
    );
    for (i, valid) in constraint_inputs().iter().enumerate() {
        let label = format!("constraint {i}");
        let seed = 300 + i as u64;
        fuzz(
            f,
            &label,
            valid,
            cases,
            seed,
            restore_constraint,
            use_constraint,
        );
    }
    for (i, v) in all_vehicles().iter().enumerate() {
        let valid = save(|out| v.save_binary_state(out));
        let restore =
            |d: &[u8]| VehicleConstraintSettings::restore_binary_state(&mut reader(d)).ok();
        fuzz(
            f,
            &format!("vehicle {i}"),
            &valid,
            cases,
            400 + i as u64,
            restore,
            use_vehicle,
        );
    }
    let valid = save(|out| scene().save_binary_state(out));
    let restore = |d: &[u8]| PhysicsScene::restore_from_binary_state(&mut reader(d)).ok();
    fuzz(f, "scene", &valid, cases, 500, restore, use_scene);

    let human = human();
    let valid = save(|out| human.skeleton.save_binary_state(out));
    let restore = |d: &[u8]| Skeleton::restore_binary_state(&mut reader(d)).ok();
    fuzz(f, "skeleton", &valid, cases, 600, restore, use_skeleton);
    let animation: SkeletalAnimation = read_object(&jolt_asset("Human/neutral.tof")).unwrap();
    let valid = save(|out| animation.save_binary_state(out));
    let restore = |d: &[u8]| SkeletalAnimation::restore_binary_state(&mut reader(d)).ok();
    fuzz(f, "animation", &valid, cases, 700, restore, use_animation);
    let valid = save(|out| human.save_binary_state(out));
    let restore = |d: &[u8]| RagdollSettings::restore_binary_state(&mut reader(d)).ok();
    fuzz(f, "ragdoll", &valid, cases, 800, restore, use_ragdoll);

    let mut table = GroupFilterTable::new(6);
    table.disable_collision(1, 4);
    let valid = save(|out| save_group_filter(&table, out));
    let restore = |d: &[u8]| restore_group_filter(&mut reader(d) as &mut dyn StreamIn).ok();
    fuzz(
        f,
        "group filter",
        &valid,
        cases,
        900,
        restore,
        use_group_filter,
    );
    assert_no_failures(&failures);
}

#[test]
fn corrupted_settings_fail_or_restore_usable_settings() {
    fuzz_settings(CASES);
}

#[test]
#[ignore = "long run"]
fn corrupted_settings_fail_or_restore_usable_settings_long_run() {
    fuzz_settings(CASES * LONG_RUN);
}
