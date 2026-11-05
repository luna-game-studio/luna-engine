//! The reference wheeled vehicle tests.

use std::sync::Arc;

use super::*;
use crate::body::MotionQuality;
use crate::test_util::assert_approx;

/// Rests between the shortest and longest suspension with every wheel on `ground`.
#[track_caller]
fn check_on_ground(c: &mut Ctx, id: ConstraintId, body: BodyId, s: &CarSettings, ground: BodyId) {
    let y = c.position(body).y;
    let base = s.wheel_offset_vertical + s.half_vehicle_height;
    assert!(y > s.suspension_min_length + base, "too low: {y}");
    assert!(y < s.suspension_max_length + base, "too high: {y}");
    for w in vehicle(c, id).wheels() {
        assert_eq!(w.contact_body_id(), ground);
    }
}

#[test]
fn basic_wheeled_vehicle_drives_brakes_reverses_and_turns() {
    let mut c = Ctx::default();
    let floor = c.create_floor();
    let s = CarSettings::default();
    let (id, body) = add_car(&mut c, &s);
    assert_eq!(c.position(body), crate::math::to_vec3a(s.position));

    // Not on the ground after one step.
    c.simulate_single_step();
    assert!(
        vehicle(&mut c, id)
            .wheels()
            .iter()
            .all(|w| !w.contact_body_id().is_valid())
    );
    assert_eq!(controller(&mut c, id).transmission().current_gear(), 0);

    // On the ground after a second, not moving sideways.
    c.simulate(1.0);
    check_on_ground(&mut c, id, body, &s, floor);
    let pos1 = c.position(body);
    assert_approx(pos1.x, 0.0, 1.0e-4);
    assert_approx(pos1.z, 0.0, 1.0e-4);
    assert_eq!(controller(&mut c, id).transmission().current_gear(), 0);

    // Forward.
    controller(&mut c, id).set_driver_input(1.0, 0.0, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(2.0);
    check_on_ground(&mut c, id, body, &s, floor);
    let pos2 = c.position(body);
    assert_approx(pos2.x, 0.0, 1.0e-2);
    assert!(pos2.z > pos1.z + 1.0);
    let vel = c.velocity(body);
    assert_approx(vel.x, 0.0, 2.0e-2);
    assert!(vel.z > 1.0);
    assert!(controller(&mut c, id).transmission().current_gear() > 0);

    // Brake to a stop and fall asleep.
    controller(&mut c, id).set_driver_input(0.0, 0.0, 1.0, 0.0);
    c.w.activate_body(body);
    c.simulate(5.0);
    check_on_ground(&mut c, id, body, &s, floor);
    assert!(!c.w.is_active(body));
    let pos3 = c.position(body);
    assert_approx(pos3.x, 0.0, 2.0e-2);
    assert!(pos3.z > pos2.z + 1.0);
    assert!(c.velocity(body).length() <= 1.0e-3);

    // Backwards.
    controller(&mut c, id).set_driver_input(-1.0, 0.0, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(2.0);
    check_on_ground(&mut c, id, body, &s, floor);
    let pos4 = c.position(body);
    assert_approx(pos4.x, 0.0, 3.0e-2);
    assert!(pos4.z < pos3.z - 1.0);
    let vel = c.velocity(body);
    assert_approx(vel.x, 0.0, 5.0e-2);
    assert!(vel.z < -1.0);
    assert!(controller(&mut c, id).transmission().current_gear() < 0);

    // Brake again.
    controller(&mut c, id).set_driver_input(0.0, 0.0, 1.0, 0.0);
    c.w.activate_body(body);
    c.simulate(5.0);
    check_on_ground(&mut c, id, body, &s, floor);
    assert!(!c.w.is_active(body));
    let pos5 = c.position(body);
    assert_approx(pos5.x, 0.0, 7.0e-2);
    assert!(pos5.z < pos4.z - 1.0);
    assert!(c.velocity(body).length() <= 1.0e-3);

    // Turn right: rotates clockwise seen from above.
    controller(&mut c, id).set_driver_input(1.0, 1.0, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(2.0);
    check_on_ground(&mut c, id, body, &s, floor);
    assert!(c.body(body).angular_velocity().y < -0.4);
    assert!(controller(&mut c, id).transmission().current_gear() > 0);

    // Hand brake to a stop.
    controller(&mut c, id).set_driver_input(0.0, 0.0, 0.0, 1.0);
    c.w.activate_body(body);
    c.simulate(7.0);
    check_on_ground(&mut c, id, body, &s, floor);
    assert!(!c.w.is_active(body));
    assert!(c.velocity(body).length() <= 1.0e-3);

    // Turn left.
    controller(&mut c, id).set_driver_input(1.0, -1.0, 0.0, 0.0);
    c.w.activate_body(body);
    c.simulate(2.0);
    check_on_ground(&mut c, id, body, &s, floor);
    assert!(c.body(body).angular_velocity().y > 0.4);
    assert!(controller(&mut c, id).transmission().current_gear() > 0);
}

#[test]
fn limited_slip_differentials_let_a_car_drive_off_a_block() {
    struct Case {
        block: Vec3A,
        four_wheel_drive: bool,
        front_back_ratio: f32,
        left_right_ratio: f32,
        /// FL, FR, BL, BR on the floor before driving.
        on_floor: [bool; 4],
        should_move: bool,
    }
    let open = f32::MAX;
    let case = |block: [f32; 3],
                four_wheel_drive,
                front_back_ratio,
                left_right_ratio,
                on_floor,
                should_move| Case {
        block: Vec3A::from_array(block),
        four_wheel_drive,
        front_back_ratio,
        left_right_ratio,
        on_floor,
        should_move,
    };
    let cases = [
        // Block left: only a left-right limited slip gets the car off.
        case(
            [1.0, 0.5, 0.0],
            true,
            open,
            open,
            [false, true, false, true],
            false,
        ),
        case(
            [1.0, 0.5, 0.0],
            true,
            1.4,
            open,
            [false, true, false, true],
            false,
        ),
        case(
            [1.0, 0.5, 0.0],
            true,
            1.4,
            1.4,
            [false, true, false, true],
            true,
        ),
        // Block right.
        case(
            [-1.0, 0.5, 0.0],
            true,
            open,
            open,
            [true, false, true, false],
            false,
        ),
        case(
            [-1.0, 0.5, 0.0],
            true,
            1.4,
            open,
            [true, false, true, false],
            false,
        ),
        case(
            [-1.0, 0.5, 0.0],
            true,
            1.4,
            1.4,
            [true, false, true, false],
            true,
        ),
        // Block front: front-back limited slip moves a 4WD car; 2WD drives the lifted wheels.
        case(
            [0.0, 0.5, 1.5],
            true,
            open,
            open,
            [false, false, true, true],
            false,
        ),
        case(
            [0.0, 0.5, 1.5],
            true,
            1.4,
            open,
            [false, false, true, true],
            true,
        ),
        case(
            [0.0, 0.5, 1.5],
            true,
            1.4,
            1.4,
            [false, false, true, true],
            true,
        ),
        case(
            [0.0, 0.5, 1.5],
            false,
            1.4,
            1.4,
            [false, false, true, true],
            false,
        ),
        // Block back.
        case(
            [0.0, 0.5, -1.5],
            true,
            open,
            open,
            [true, true, false, false],
            false,
        ),
        case(
            [0.0, 0.5, -1.5],
            true,
            1.4,
            open,
            [true, true, false, false],
            true,
        ),
        case(
            [0.0, 0.5, -1.5],
            true,
            1.4,
            1.4,
            [true, true, false, false],
            true,
        ),
        case(
            [0.0, 0.5, -1.5],
            false,
            1.4,
            1.4,
            [true, true, false, false],
            true,
        ),
    ];
    for (n, t) in cases.iter().enumerate() {
        let mut c = Ctx::default();
        let floor = c.create_floor();
        let block = c.create_shape_body(
            Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
            t.block,
            Quat::IDENTITY,
            MotionType::Static,
            MotionQuality::Discrete,
            layers::NON_MOVING,
            Activation::DontActivate,
        );
        c.body_mut(block).set_friction(1.0);
        let s = CarSettings {
            four_wheel_drive: t.four_wheel_drive,
            front_back_limited_slip_ratio: t.front_back_ratio,
            left_right_limited_slip_ratio: t.left_right_ratio,
            ..Default::default()
        };
        let (id, body) = add_car(&mut c, &s);
        // Extra grip.
        controller(&mut c, id).set_tire_max_impulse_callback(Arc::new(
            |_, suspension, longitudinal, lateral, _, _, _| {
                (10.0 * longitudinal * suspension, lateral * suspension)
            },
        ));

        // Rest on the block.
        let mut on_floor = false;
        for _ in 0..(2.0 * 60.0) as u32 {
            c.simulate_single_step();
            let v = vehicle(&mut c, id);
            let expected = |wheel: usize| {
                if t.on_floor[wheel] {
                    floor
                } else {
                    BodyId::INVALID
                }
            };
            if (0..4).all(|w| v.wheel(w).contact_body_id() == expected(w)) {
                on_floor = true;
                break;
            }
        }
        assert!(on_floor, "case {n}: wheels never touched as expected");
        assert_approx(c.position(body).z, 0.0, 0.03);

        controller(&mut c, id).set_driver_input(1.0, 0.0, 0.0, 0.0);
        c.w.activate_body(body);
        c.simulate(2.0);
        let z = c.position(body).z;
        if t.should_move {
            assert!(z > 0.5, "case {n}: should drive off, z = {z}");
        } else {
            assert_approx(z, 0.0, 0.06);
        }
    }
}
