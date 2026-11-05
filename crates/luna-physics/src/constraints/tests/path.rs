//! Path constraints: closest points on a Hermite path, motors driving a body along a path, the
//! ends of an open path and how each rotation type turns the body.

use super::*;
use crate::constraints::{
    MotorState, PathConstraint, PathConstraintPath, PathConstraintPathHermite,
    PathConstraintSettings, PathRotationConstraintType,
};
use crate::math::PI;
use crate::step::tests::assert_quat_approx;
use crate::test_util::{assert_approx, assert_vec_approx};

#[test]
#[allow(clippy::excessive_precision)] // the values of a reported failure, kept as given
fn a_hermite_path_finds_the_closest_point_to_points_on_and_beyond_it() {
    let p1 = Vec3A::new(1424.96313, 468.565399, 483.655975);
    let t1 = Vec3A::new(61.4222832, 42.8926392, -1.70530257e-13);
    let n1 = Vec3A::new(0.0, 0.0, 1.0);
    let p2 = Vec3A::new(1445.20105, 482.364319, 483.655975);
    let t2 = Vec3A::new(20.2380009, 13.7989082, -5.68434189e-14);
    let n2 = Vec3A::new(0.0, 0.0, 1.0);

    let mut path = PathConstraintPathHermite::new();
    path.add_point(p1, t1, n1);
    path.add_point(p2, t2, n2);

    // Points before the start and past the end map to the ends.
    assert_eq!(path.closest_point(p1 - 0.01 * t1, 0.0), 0.0);
    assert_eq!(path.closest_point(p2 + 0.01 * t2, 0.0), 1.0);

    for i in 0..=10 {
        let fraction = 0.1 * i as f32;
        let position = path.point_on_path(fraction).position;
        assert_approx(path.closest_point(position, 0.0), fraction, 1.0e-4);
    }
}

const RADIUS: f32 = 5.0;
/// Hermite curves through 4 points on a circle approximate it to within 0.03% of the radius
/// (1.4 mm); a body moving a few m/s also drifts outwards by a few mm before it is corrected.
const ON_CIRCLE_TOLERANCE: f32 = 1.0e-2;

/// A circle of `RADIUS` around the origin in the XZ plane through +X, +Z, -X and -Z (in that
/// order), with +Y as normal; with `looping` false it is the half circle from +X to -X.
fn circle_path(looping: bool) -> Arc<PathConstraintPathHermite> {
    // Tangent length of the cubic that best follows a quarter circle.
    let l = 4.0 * (PI / 8.0).tan() * RADIUS;
    let mut path = PathConstraintPathHermite::new();
    let points = [
        (Vec3A::X, Vec3A::Z),
        (Vec3A::Z, -Vec3A::X),
        (-Vec3A::X, -Vec3A::Z),
        (-Vec3A::Z, Vec3A::X),
    ];
    let count = if looping { 4 } else { 3 };
    for &(position, tangent) in &points[..count] {
        path.add_point(RADIUS * position, l * tangent, Vec3A::Y);
    }
    path.set_is_looping(looping);
    Arc::new(path)
}

/// A sphere at the start of a circle path fixed to the world, without gravity.
fn sphere_on_circle(
    looping: bool,
    rotation: PathRotationConstraintType,
) -> (Ctx, BodyId, ConstraintId) {
    let mut c = Ctx::default();
    c.zero_gravity();
    let body = sphere(&mut c, Vec3A::new(RADIUS, 0.0, 0.0), 0.5);
    let s = PathConstraintSettings {
        path: Some(circle_path(looping)),
        rotation_constraint_type: rotation,
        ..Default::default()
    };
    let id = add(&mut c, &s, BodyId::INVALID, body);
    (c, body, id)
}

/// Turns on the position motor towards `target`. Its error is in fractions (a quarter circle,
/// 7.9 m, each), so the damping ratio is lowered by sqrt(7.9) to keep it near critical along the
/// circle.
fn drive_to(c: &mut Ctx, id: ConstraintId, target: f32) {
    let constraint = get::<PathConstraint>(c, id);
    constraint
        .position_motor_settings_mut()
        .spring_settings
        .damping = 0.35;
    constraint.set_position_motor_state(MotorState::Position);
    constraint.set_target_path_fraction(target);
}

#[track_caller]
fn assert_on_circle(c: &Ctx, body: BodyId) {
    let p = c.position(body);
    assert_approx(p.y, 0.0, 1.0e-3);
    assert_approx(p.length(), RADIUS, ON_CIRCLE_TOLERANCE);
}

#[test]
fn a_position_motor_drives_a_body_along_the_path_to_the_target_fraction() {
    // Fraction 1 is the second point (+Z); on the loop fraction 3 (-Z) is reached faster
    // backwards, past fraction 0.
    for (target, expected) in [(1.0, Vec3A::Z), (3.0, -Vec3A::Z)] {
        let (mut c, body, id) = sphere_on_circle(true, PathRotationConstraintType::Free);
        drive_to(&mut c, id, target);
        let mut went_backwards = false;
        for _ in 0..300 {
            c.simulate_single_step();
            assert_on_circle(&c, body);
            went_backwards |= c.position(body).z < -0.1;
        }
        assert_vec_approx(c.position(body), RADIUS * expected, 1.0e-2);
        assert_approx(
            get::<PathConstraint>(&mut c, id).path_fraction(),
            target,
            1.0e-3,
        );
        assert_vec_approx(c.velocity(body), Vec3A::ZERO, 1.0e-2);
        assert_eq!(went_backwards, target == 3.0);
    }
}

#[test]
fn a_velocity_motor_drives_a_body_at_the_target_speed_until_the_end_of_an_open_path() {
    let (mut c, body, id) = sphere_on_circle(false, PathRotationConstraintType::Free);
    let speed = 4.0;
    let constraint = get::<PathConstraint>(&mut c, id);
    constraint
        .position_motor_settings_mut()
        .set_force_limit(1.0e4);
    constraint.set_position_motor_state(MotorState::Velocity);
    constraint.set_target_velocity(speed);
    // Half a circle takes pi R / speed ~ 3.9 s.
    for _ in 0..60 {
        c.simulate_single_step();
        assert_on_circle(&c, body);
    }
    assert_approx(c.velocity(body).length(), speed, 1.0e-2);
    for _ in 0..240 {
        c.simulate_single_step();
        assert_on_circle(&c, body);
    }
    // The end of the path (-X) stops the body.
    assert_vec_approx(c.position(body), Vec3A::new(-RADIUS, 0.0, 0.0), 1.0e-2);
    assert_approx(
        get::<PathConstraint>(&mut c, id).path_fraction(),
        2.0,
        1.0e-3,
    );
}

#[test]
fn each_rotation_type_keeps_its_rule_while_a_body_moves_along_the_path() {
    use PathRotationConstraintType::*;
    let spin = Vec3A::new(1.0, 2.0, 3.0);
    for rotation in [
        Free,
        ConstrainAroundTangent,
        ConstrainAroundNormal,
        ConstrainAroundBinormal,
        ConstrainToPath,
        FullyConstrained,
    ] {
        let (mut c, body, id) = sphere_on_circle(true, rotation);
        c.body_mut(body).set_angular_velocity(spin);
        let constraint = get::<PathConstraint>(&mut c, id);
        constraint.set_position_motor_state(MotorState::Velocity);
        constraint.set_target_velocity(1.0);
        for _ in 0..300 {
            c.simulate_single_step();
            assert_on_circle(&c, body);
            // At the start the path frame is tangent +Z, binormal +X (outwards), normal +Y; on
            // the circle the tangent is the outward direction x +Y.
            let q = c.body(body).rotation();
            let outward = c.position(body).normalize();
            let tangent = outward.cross(Vec3A::Y);
            let tolerance = 1.0e-2;
            // An axis that follows the path lags it by the turn of one step, and starts out
            // disturbed by the spin.
            let follow_tolerance = 5.0e-2;
            match rotation {
                Free => assert_vec_approx(c.body(body).angular_velocity(), spin, 1.0e-4),
                ConstrainAroundTangent => {
                    assert_vec_approx(q * Vec3A::Z, tangent, follow_tolerance)
                }
                ConstrainAroundNormal => assert_vec_approx(q * Vec3A::Y, Vec3A::Y, tolerance),
                ConstrainAroundBinormal => {
                    assert_vec_approx(q * Vec3A::X, outward, follow_tolerance)
                }
                ConstrainToPath => {
                    assert_vec_approx(q * Vec3A::Z, tangent, follow_tolerance);
                    assert_vec_approx(q * Vec3A::X, outward, follow_tolerance);
                }
                FullyConstrained => assert_quat_approx(q, Quat::IDENTITY, tolerance),
            }
        }
        // 5 s at 1 m/s is 5 m along the circle: 1 rad.
        let p = c.position(body);
        assert_approx(p.z.atan2(p.x), 1.0, 2.0e-2);
    }
}
