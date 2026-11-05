//! Corrupted world states: a failed restore leaves the world as it was, an accepted one steps.

use std::sync::Arc;

use super::*;
use crate::scene::tests::scene;
use crate::state::{StateRecorder, StateRecorderState};
use crate::vehicle::tests::{CarSettings, car_settings};
use crate::vehicle::{VehicleCollisionTesterRay, VehicleConstraint};

/// The scene (stack, compound, chain of joints, soft cube) and a car, run for a while so the
/// contact cache, constraints and the car hold state.
fn busy_world() -> PhysicsWorld {
    let mut w = fuzz_world();
    assert!(scene().create_bodies(&mut w));
    let car = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::new(0.9, 0.2, 2.0), 0.05)),
        RVec3::new(8.0, 1.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        0,
    );
    let id = w.create_and_add_body(&car, Activation::Activate).unwrap();
    let mut vehicle =
        VehicleConstraint::new(w.body(id).unwrap(), &car_settings(&CarSettings::default()));
    vehicle.set_vehicle_collision_tester(Arc::new(VehicleCollisionTesterRay::with_layer(0)));
    w.add_vehicle_constraint(vehicle);
    for _ in 0..20 {
        w.update(1.0 / 60.0, 1);
    }
    w
}

fn saved(w: &PhysicsWorld) -> Vec<u8> {
    let mut r = StateRecorder::new();
    w.save_state(&mut r, StateRecorderState::ALL, None);
    r.data().to_vec()
}

fn fuzz_world_state(cases: usize) {
    let valid = saved(&busy_world());
    let mut failures = Vec::new();
    fuzz(
        &mut failures,
        "world state",
        &valid,
        cases,
        1000,
        |data| {
            let mut w = busy_world();
            let before = saved(&w);
            let mut r = StateRecorder::from_data(data.to_vec());
            if w.restore_state(&mut r, None) {
                Some(w)
            } else {
                assert_eq!(saved(&w), before, "a failed restore changed the world");
                None
            }
        },
        |mut w| step(&mut w),
    );
    assert_no_failures(&failures);
}

#[test]
fn corrupted_world_states_fail_without_changes_or_restore_a_world_that_steps() {
    fuzz_world_state(CASES / 2);
}

#[test]
#[ignore = "long run"]
fn corrupted_world_states_fail_without_changes_or_restore_a_world_that_steps_long_run() {
    fuzz_world_state(CASES * LONG_RUN);
}
