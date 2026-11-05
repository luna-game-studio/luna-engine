//! The vehicle constraint's own features on the reference tests' car.

use std::sync::Mutex;

use super::*;
use crate::test_util::assert_approx;
use crate::vehicle::{VehicleCollisionTester, VehicleCollisionTesterCastCylinder};

/// Seconds to settle on the floor.
const SETTLE: f32 = 2.0;

fn roll(c: &mut Ctx, body: BodyId) -> f32 {
    let up = c.body(body).rotation() * Vec3A::Y;
    up.x.atan2(up.y)
}

#[test]
fn ray_sphere_and_cylinder_testers_all_put_every_wheel_on_the_floor() {
    let testers: [Arc<dyn VehicleCollisionTester>; 3] = [
        Arc::new(VehicleCollisionTesterRay::with_layer(layers::MOVING)),
        Arc::new(VehicleCollisionTesterCastSphere::with_layer(
            layers::MOVING,
            0.05,
        )),
        Arc::new(VehicleCollisionTesterCastCylinder::with_layer(
            layers::MOVING,
        )),
    ];
    for tester in testers {
        let mut c = Ctx::default();
        let floor = c.create_floor();
        let (id, body) = add_car(&mut c, &CarSettings::default());
        vehicle(&mut c, id).set_vehicle_collision_tester(tester);
        c.simulate(SETTLE);
        for w in vehicle(&mut c, id).wheels() {
            assert_eq!(w.contact_body_id(), floor);
            assert!((w.contact_normal() - Vec3A::Y).length() < 1.0e-4);
            assert_approx(crate::math::to_vec3a(w.contact_position()).y, 0.0, 1.0e-3);
            assert!(w.suspension_length() > 0.3 && w.suspension_length() < 0.5);
        }
        // Every tester ends up within a centimeter of the same height.
        assert_approx(c.position(body).y, 0.8447, 0.01);
    }
}

#[test]
fn wheels_ignore_what_the_tester_layer_does_not_collide_with() {
    let mut c = Ctx::default();
    c.create_floor();
    let (id, body) = add_car(&mut c, &CarSettings::default());
    // Static layers do not collide with each other.
    vehicle(&mut c, id).set_vehicle_collision_tester(Arc::new(
        VehicleCollisionTesterRay::with_layer(layers::NON_MOVING),
    ));
    c.simulate(SETTLE);
    assert!(
        vehicle(&mut c, id)
            .wheels()
            .iter()
            .all(|w| !w.has_contact())
    );
    // Down on its belly.
    assert_approx(
        c.position(body).y,
        CarSettings::default().half_vehicle_height,
        0.02,
    );
}

#[test]
fn gravity_override_replaces_world_gravity_for_the_vehicle_body() {
    let half = Vec3A::new(0.0, -4.905, 0.0);
    let mut c = Ctx::default();
    let (id, body) = add_car(&mut c, &CarSettings::default());
    vehicle(&mut c, id).override_gravity(half);
    // The same car in a world with half gravity.
    let mut reference = Ctx::default();
    reference.w.set_gravity(half);
    let (_, reference_body) = add_car(&mut reference, &CarSettings::default());
    c.simulate(0.5);
    reference.simulate(0.5);
    assert_approx(
        c.position(body).y,
        reference.position(reference_body).y,
        1.0e-4,
    );
    assert_approx(
        c.velocity(body).y,
        reference.velocity(reference_body).y,
        1.0e-4,
    );

    // World gravity again from the next step on.
    vehicle(&mut c, id).reset_gravity_override();
    let before = c.velocity(body).y;
    c.simulate(0.25);
    let gained = c.velocity(body).y - before;
    assert_approx(gained, -9.81 * 0.25, 0.05);
}

#[test]
fn pitch_roll_limit_stops_the_body_tipping_further_than_the_max_angle() {
    for (limit, expect_limited) in [(30.0f32.to_radians(), true), (std::f32::consts::PI, false)] {
        let mut c = Ctx::default();
        c.w.set_gravity(Vec3A::ZERO);
        let (id, body) = add_car(&mut c, &CarSettings::default());
        vehicle(&mut c, id).set_max_pitch_roll_angle(limit);
        c.w.set_angular_velocity(body, Vec3A::new(0.0, 0.0, 2.0));
        let mut max_roll = 0.0f32;
        for _ in 0..60 {
            c.simulate_single_step();
            max_roll = max_roll.max(roll(&mut c, body).abs());
        }
        if expect_limited {
            assert!(max_roll < limit + 0.02, "rolled to {max_roll}");
        } else {
            assert!(max_roll > 1.5, "rolled to {max_roll}");
        }
    }
}

#[test]
fn anti_roll_bars_reduce_body_roll_in_a_turn() {
    let max_roll = |anti_rollbar: bool| {
        let mut c = Ctx::default();
        c.create_floor();
        let (id, body) = add_car(
            &mut c,
            &CarSettings {
                anti_rollbar,
                ..Default::default()
            },
        );
        c.simulate(1.0);
        controller(&mut c, id).set_driver_input(1.0, 1.0, 0.0, 0.0);
        c.w.activate_body(body);
        let mut max_roll = 0.0f32;
        for _ in 0..3 * 60 {
            c.simulate_single_step();
            max_roll = max_roll.max(roll(&mut c, body).abs());
        }
        max_roll
    };
    let (with, without) = (max_roll(true), max_roll(false));
    assert!(
        with < 0.8 * without,
        "roll {with} with bars, {without} without"
    );
}

#[test]
fn step_callbacks_run_before_and_after_collision_and_after_the_step() {
    let mut c = Ctx::default();
    c.create_floor();
    let (id, _) = add_car(&mut c, &CarSettings::default());
    let log = Arc::new(Mutex::new(Vec::new()));
    let v = vehicle(&mut c, id);
    let entry = |name: &'static str| -> crate::vehicle::VehicleStepCallback {
        let log = log.clone();
        Box::new(move |_, _, _| log.lock().unwrap().push(name))
    };
    v.set_pre_step_callback(Some(entry("pre")));
    v.set_post_collide_callback(Some(entry("collide")));
    v.set_post_step_callback(Some(entry("post")));
    c.simulate_single_step();
    c.simulate_single_step();
    assert_eq!(
        *log.lock().unwrap(),
        ["pre", "collide", "post", "pre", "collide", "post"]
    );
}

#[test]
fn combine_friction_decides_the_grip_of_each_wheel() {
    let mut c = Ctx::default();
    c.create_floor();
    let (id, body) = add_car(&mut c, &CarSettings::default());
    vehicle(&mut c, id).set_combine_friction(Arc::new(|_, longitudinal, lateral, _, _| {
        *longitudinal = 0.0;
        *lateral = 0.0;
    }));
    c.simulate(1.0);
    controller(&mut c, id).set_driver_input(1.0, 0.0, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(2.0);
    // No grip: the driven wheels spin, the car stays.
    assert!(c.position(body).z.abs() < 0.01);
    assert!(vehicle(&mut c, id).wheel(FL).angular_velocity() > 10.0);
}

#[test]
fn a_car_held_on_the_brake_with_the_throttle_down_stays_awake() {
    let mut c = Ctx::default();
    c.create_floor();
    let (id, body) = add_car(&mut c, &CarSettings::default());
    controller(&mut c, id).set_driver_input(1.0, 0.0, 1.0, 1.0);
    c.simulate(5.0);
    assert!(c.w.is_active(body));
    // Released, it settles and sleeps.
    controller(&mut c, id).set_driver_input(0.0, 0.0, 1.0, 0.0);
    c.simulate(5.0);
    assert!(!c.w.is_active(body));
}

#[test]
fn restoring_the_world_state_replays_the_same_drive() {
    use crate::state::{StateRecorder, StateRecorderState};

    let mut c = Ctx::default();
    c.create_floor();
    let (id, body) = add_car(&mut c, &CarSettings::default());
    c.simulate(1.0);
    controller(&mut c, id).set_driver_input(1.0, 0.5, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(1.0);

    let mut saved = StateRecorder::new();
    c.w.save_state(&mut saved, StateRecorderState::ALL, None);
    let run = |c: &mut Ctx| {
        (0..60)
            .map(|_| {
                c.simulate_single_step();
                let wheel = vehicle(c, id).wheel(FL);
                let wheel = (wheel.angular_velocity(), wheel.suspension_lambda());
                let rpm = controller(c, id).engine().current_rpm();
                let b = c.body(body);
                (b.position(), b.rotation(), wheel, rpm)
            })
            .collect::<Vec<_>>()
    };
    let first = run(&mut c);

    // The driver input is vehicle state too.
    controller(&mut c, id).set_driver_input(0.0, 0.0, 1.0, 0.0);
    saved.rewind();
    assert!(c.w.restore_state(&mut saved, None));
    assert_eq!(controller(&mut c, id).forward_input(), 1.0);
    let mut again = StateRecorder::new();
    c.w.save_state(&mut again, StateRecorderState::ALL, None);
    assert!(again.is_equal(&saved));
    assert_eq!(run(&mut c), first);
}
