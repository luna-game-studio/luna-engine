//! The reference tests' car driving on the floor, against values printed by a build of the
//! reference implementation without fused multiply-adds (as this crate computes).
//!
//! Braking with locked rear wheels is chaotic: a sideways start velocity of 1e-7 m/s moves the
//! car by up to 8 cm by the end, so the later steps are checked to 10 cm.

use super::*;
use crate::test_util::assert_approx;

/// Settles 60 steps, accelerates 240, brakes 120, then drives right 120, calling `at` after
/// every step.
fn drive(c: &mut Ctx, id: ConstraintId, body: BodyId, mut at: impl FnMut(&mut Ctx, u32)) {
    let mut step = 0;
    let inputs = [
        (60, None),
        (240, Some((1.0, 0.0, 0.0))),
        (120, Some((0.0, 0.0, 1.0))),
        (120, Some((1.0, 1.0, 0.0))),
    ];
    for (n, input) in inputs {
        if let Some((forward, right, brake)) = input {
            controller(c, id).set_driver_input(forward, right, brake, 0.0);
            c.w.activate_body(body);
        }
        for _ in 0..n {
            c.simulate_single_step();
            step += 1;
            at(c, step);
        }
    }
}

#[test]
fn car_drives_brakes_and_turns_like_the_reference_build() {
    let mut c = Ctx::default();
    c.create_floor();
    let (id, body) = add_car(&mut c, &CarSettings::default());
    let mut checked = 0;
    drive(&mut c, id, body, |c, step| {
        let (p, v, w) = (
            c.position(body),
            c.velocity(body),
            c.body(body).angular_velocity(),
        );
        let gear = controller(c, id).transmission().current_gear();
        let rpm = controller(c, id).engine().current_rpm();
        match step {
            // At rest on the suspension.
            60 => {
                assert_approx(p.y, 0.8551329, 1.0e-4);
                // The landing neither rolls nor pitches the car, nor moves it sideways.
                let q = c.body(body).rotation();
                for x in [q.x, q.z, p.x as f32, p.z as f32] {
                    assert_approx(x, 0.0, 1.0e-7);
                }
                assert_eq!(gear, 0);
            }
            // Top of first gear at full throttle.
            300 => {
                assert_approx(p.y, 0.8442821, 1.0e-4);
                assert_approx(p.z, 14.26785, 1.0e-3);
                assert_approx(v.z, 6.974811, 1.0e-4);
                assert_eq!(gear, 1);
                assert_approx(rpm, 6000.0, 0.01);
            }
            // Braked to a stop.
            420 => {
                assert_approx(p.z, 22.241833, 0.1);
                assert_approx(v.z, -0.0442217, 0.01);
                assert_eq!(gear, 0);
            }
            // Turning right: clockwise seen from above.
            540 => {
                assert_approx(p.x, -2.0682704, 0.1);
                assert_approx(p.z, 24.928108, 0.1);
                assert_approx(w.y, -0.6363053, 0.005);
                assert_eq!(gear, 1);
            }
            _ => return,
        }
        checked += 1;
    });
    assert_eq!(checked, 4);
}

/// The car's state as the reference build prints it.
fn dump(c: &mut Ctx, id: ConstraintId, body: BodyId, step: u32) -> String {
    let b = c.body(body);
    let (p, q, v, w) = (
        crate::math::to_vec3a(b.position()),
        b.rotation(),
        b.linear_velocity(),
        b.angular_velocity(),
    );
    let active = c.w.is_active(body);
    let gear = controller(c, id).transmission().current_gear();
    let rpm = controller(c, id).engine().current_rpm();
    let wheels: String = vehicle(c, id)
        .wheels()
        .iter()
        .map(|w| format!("{:.6}/{:.4} ", w.suspension_length(), w.angular_velocity()))
        .collect();
    format!(
        "car {step} p=({:.7}, {:.7}, {:.7}) q=({:.7}, {:.7}, {:.7}, {:.7}) v=({:.7}, {:.7}, {:.7}) w=({:.7}, {:.7}, {:.7}) gear={gear} rpm={rpm:.3} susp={wheels} active={}",
        p.x, p.y, p.z, q.x, q.y, q.z, q.w, v.x, v.y, v.z, w.x, w.y, w.z, active as u32
    )
}

#[test]
#[ignore = "prints the driving scene for comparison with the reference build"]
fn print_driving_scene() {
    let mut c = Ctx::default();
    c.create_floor();
    let (id, body) = add_car(&mut c, &CarSettings::default());
    drive(&mut c, id, body, |c, step| {
        if step % if step <= 60 { 10 } else { 30 } == 0 {
            println!("{}", dump(c, id, body, step));
        }
    });
}
