//! Corrupted object streams, text and binary: reading fails, or what was read creates its
//! shapes, bodies, constraints, vehicles and ragdolls in a world that steps.

use super::*;
use crate::object_stream::tests::jolt_asset;
use crate::object_stream::{OsObject, StreamType, read_object, write_object};
use crate::ragdoll::RagdollSettings;
use crate::shape::ShapeSettings;
use crate::shape::serialize::check_restored;
use crate::skeleton::{SkeletalAnimation, Skeleton};
use crate::vehicle::VehicleConstraintSettings;

/// `name` from the reference files (or the sample assets), as text and as binary.
fn inputs<T: OsObject>(name: &str) -> [Vec<u8>; 2] {
    let text = jolt_asset(name);
    let object: T = read_object(&text).unwrap();
    [text, write_object(&object, StreamType::Binary).unwrap()]
}

fn fuzz_file<T: OsObject>(
    failures: &mut Vec<String>,
    name: &str,
    cases: usize,
    seed: u64,
    use_it: impl Fn(T),
) {
    for (i, valid) in inputs::<T>(name).iter().enumerate() {
        let label = format!("{name} ({})", ["text", "binary"][i]);
        let restore = |d: &[u8]| read_object::<T>(d).ok();
        fuzz(
            failures,
            &label,
            valid,
            cases,
            seed + i as u64,
            restore,
            &use_it,
        );
    }
}

/// A scene read from a stream, with its soft body settings prepared (rods framed, constraints
/// grouped) as the reader leaves to the caller.
fn use_read_scene(mut scene: crate::scene::PhysicsScene) {
    for b in &mut scene.soft_bodies {
        let settings = Arc::make_mut(&mut b.settings);
        settings.calculate_rod_properties();
        settings.optimize();
    }
    super::settings::use_scene(scene);
}

fn use_shape_settings(settings: Arc<dyn ShapeSettings>) {
    // Bodies check the shapes they create from read settings the same way.
    let shape = settings
        .create()
        .ok()
        .filter(|s| check_restored(&**s).is_ok());
    if let Some(shape) = shape {
        use_shape(shape);
    }
}

fn fuzz_object_streams(cases: usize) {
    use super::settings::{use_animation, use_ragdoll, use_skeleton, use_vehicle};
    let mut failures = Vec::new();
    let f = &mut failures;
    fuzz_file(f, "reference/shapes.tof", cases, 2000, use_shape_settings);
    fuzz_file(
        f,
        "reference/settings_scene.tof",
        cases,
        2010,
        use_read_scene,
    );
    fuzz_file(f, "reference/bodies_scene.tof", cases, 2020, use_read_scene);
    fuzz_file::<RagdollSettings>(f, "reference/ragdoll.tof", cases, 2030, use_ragdoll);
    for (i, name) in ["wheeled_vehicle", "motorcycle", "tracked_vehicle"]
        .iter()
        .enumerate()
    {
        let name = format!("reference/{name}.tof");
        fuzz_file::<VehicleConstraintSettings>(f, &name, cases, 2040 + 2 * i as u64, use_vehicle);
    }
    fuzz_file::<SkeletalAnimation>(f, "reference/animation.tof", cases, 2050, use_animation);
    fuzz_file::<Skeleton>(f, "Human/skeleton_hd.tof", cases, 2060, use_skeleton);
    fuzz_file::<RagdollSettings>(f, "Human.tof", cases / 4, 2070, use_ragdoll);
    assert_no_failures(&failures);
}

#[test]
fn corrupted_object_streams_fail_or_read_objects_that_work() {
    fuzz_object_streams(CASES);
}

#[test]
#[ignore = "long run"]
fn corrupted_object_streams_fail_or_read_objects_that_work_long_run() {
    fuzz_object_streams(CASES * LONG_RUN);
}
