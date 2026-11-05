//! Jointed scenes: chains and pendulums stay together, limits hold, gears and racks keep their
//! ratios, pulleys keep their rope length, and the solve order follows the priorities.

use super::*;
use crate::body::Body;
use crate::constraints::parts::SwingTwistConstraintPart;
use crate::constraints::util::{center_angle_around_zero, swing_twist};
use crate::constraints::{
    ConeConstraint, ConeConstraintSettings, DistanceConstraintSettings, FixedConstraintSettings,
    GearConstraint, GearConstraintSettings, HingeConstraint, HingeConstraintSettings, MotorState,
    PointConstraintSettings, PulleyConstraint, PulleyConstraintSettings, RackAndPinionConstraint,
    RackAndPinionConstraintSettings, SliderConstraint, SliderConstraintSettings,
    SwingTwistConstraint, SwingTwistConstraintSettings, SwingType,
};
use crate::layers::tests::layers::MOVING;
use crate::math::{PI, RVec3, acos, to_rvec3, to_vec3a};

/// World space anchors of a constraint on body 1 and body 2.
fn anchors(c: &Ctx, id: ConstraintId) -> (Vec3A, Vec3A) {
    let k = c.w.constraint(id).unwrap();
    let at = |body: BodyId, local: Vec3A| {
        let b = c.w.body_or_world(body).unwrap();
        to_vec3a(b.center_of_mass_position()) + b.rotation() * local
    };
    (
        at(k.body1(), k.constraint_to_body1_matrix().translation),
        at(k.body2(), k.constraint_to_body2_matrix().translation),
    )
}

fn joint_gap(c: &Ctx, id: ConstraintId) -> f32 {
    let (a, b) = anchors(c, id);
    a.distance(b)
}

#[derive(Clone, Copy, Debug)]
enum Joint {
    Point,
    Distance,
    Hinge,
    Fixed,
    Cone,
    SwingTwist,
}

/// A horizontal chain of `n` links hanging from the world at `(0, 10, 0)`, one joint per link.
fn chain(c: &mut Ctx, joint: Joint, n: usize) -> (Vec<BodyId>, Vec<ConstraintId>) {
    let half = Vec3A::new(0.5, 0.1, 0.1);
    let links: Vec<BodyId> = (0..n)
        .map(|i| {
            let b = c.create_box(
                Vec3A::new(i as f32 + 0.5, 10.0, 0.0),
                Quat::IDENTITY,
                MotionType::Dynamic,
                MOVING,
                half,
            );
            c.body_mut(b).set_allow_sleeping(false);
            b
        })
        .collect();
    no_collision_between(c, &links);
    let joints = (0..n)
        .map(|i| {
            let p = to_rvec3(Vec3A::new(i as f32, 10.0, 0.0));
            let parent = if i == 0 {
                BodyId::INVALID
            } else {
                links[i - 1]
            };
            let settings: Box<dyn TwoBodyConstraintSettings> = match joint {
                Joint::Point => Box::new(PointConstraintSettings {
                    point1: p,
                    point2: p,
                    ..Default::default()
                }),
                Joint::Distance => Box::new(DistanceConstraintSettings {
                    point1: p - RVec3::new(0.1, 0.0, 0.0),
                    point2: p + RVec3::new(0.1, 0.0, 0.0),
                    ..Default::default()
                }),
                Joint::Hinge => Box::new(HingeConstraintSettings {
                    point1: p,
                    point2: p,
                    hinge_axis1: Vec3A::Z,
                    hinge_axis2: Vec3A::Z,
                    ..Default::default()
                }),
                Joint::Fixed => Box::new(FixedConstraintSettings {
                    point1: p,
                    point2: p,
                    ..Default::default()
                }),
                Joint::Cone => Box::new(ConeConstraintSettings {
                    point1: p,
                    point2: p,
                    half_cone_angle: 0.25 * PI,
                    ..Default::default()
                }),
                Joint::SwingTwist => Box::new(SwingTwistConstraintSettings {
                    position1: p,
                    position2: p,
                    normal_half_cone_angle: 0.25 * PI,
                    plane_half_cone_angle: 0.25 * PI,
                    twist_min_angle: -0.1 * PI,
                    twist_max_angle: 0.1 * PI,
                    ..Default::default()
                }),
            };
            add(c, settings.as_ref(), parent, links[i])
        })
        .collect();
    (links, joints)
}

#[test]
fn chains_of_every_joint_type_stay_together_while_they_swing() {
    for joint in [
        Joint::Point,
        Joint::Distance,
        Joint::Hinge,
        Joint::Fixed,
        Joint::Cone,
        Joint::SwingTwist,
    ] {
        let mut c = Ctx::default();
        let (links, joints) = chain(&mut c, joint, 10);
        let rest = if matches!(joint, Joint::Distance) {
            0.2
        } else {
            0.0
        };
        let start = c.position(*links.last().unwrap());
        let mut worst = 0.0f32;
        for _ in 0..180 {
            c.simulate_single_step();
            for &j in &joints {
                worst = worst.max((joint_gap(&c, j) - rest).abs());
            }
        }
        assert!(worst < 0.08, "{joint:?} chain stretched by {worst}");
        for &l in &links {
            assert!(c.position(l).is_finite());
        }
        let end = c.position(*links.last().unwrap());
        if matches!(joint, Joint::Fixed) {
            // A rigid chain only sags.
            assert!(end.distance(start) < 1.0, "{joint:?} chain moved to {end}");
        } else {
            assert!(
                end.y < start.y - 0.5 || end.distance(start) > 2.0,
                "{joint:?} chain did not move: {end}"
            );
        }
    }
}

#[test]
fn a_hinge_pendulum_keeps_its_length_and_swings_in_its_plane() {
    let mut c = Ctx::default();
    let bob = sphere(&mut c, Vec3A::new(2.0, 10.0, 0.0), 0.2);
    let hinge = HingeConstraintSettings {
        point1: RVec3::new(0.0, 10.0, 0.0),
        point2: RVec3::new(0.0, 10.0, 0.0),
        hinge_axis1: Vec3A::Z,
        hinge_axis2: Vec3A::Z,
        ..Default::default()
    };
    let id = add(&mut c, &hinge, BodyId::INVALID, bob);
    let mut lowest = 10.0f32;
    for _ in 0..120 {
        c.simulate_single_step();
        let p = c.position(bob);
        assert!(joint_gap(&c, id) < 0.01);
        assert!(((p - Vec3A::new(0.0, 10.0, 0.0)).length() - 2.0).abs() < 0.01);
        assert!(p.z.abs() < 1.0e-4);
        lowest = lowest.min(p.y);
    }
    assert!(
        lowest < 8.1,
        "the pendulum did not swing through the bottom: {lowest}"
    );
}

#[test]
fn a_cone_keeps_the_twist_axes_within_its_half_angle() {
    let mut c = Ctx::default();
    let body = c.create_box(
        Vec3A::new(0.0, 9.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MOVING,
        Vec3A::new(0.1, 1.0, 0.1),
    );
    let half_angle = 20.0f32.to_radians();
    let s = ConeConstraintSettings {
        point1: RVec3::new(0.0, 10.0, 0.0),
        point2: RVec3::new(0.0, 10.0, 0.0),
        twist_axis1: -Vec3A::Y,
        twist_axis2: -Vec3A::Y,
        half_cone_angle: half_angle,
        ..Default::default()
    };
    let id = add(&mut c, &s, BodyId::INVALID, body);
    c.w.set_angular_velocity(body, Vec3A::new(4.0, 1.0, 3.0));
    let (mut largest, mut pushed) = (0.0f32, false);
    for _ in 0..120 {
        c.simulate_single_step();
        let axis = c.body(body).rotation() * -Vec3A::Y;
        largest = largest.max(acos(axis.dot(-Vec3A::Y)));
        assert!(joint_gap(&c, id) < 0.01);
        pushed |= get::<ConeConstraint>(&mut c, id).total_lambda_rotation() != 0.0;
    }
    assert!(largest < half_angle + 2.0f32.to_radians(), "{largest}");
    assert!(
        largest > half_angle - 2.0f32.to_radians(),
        "never reached the cone: {largest}"
    );
    assert!(pushed);
    let k = get::<ConeConstraint>(&mut c, id);
    assert!((k.cos_half_cone_angle() - half_angle.cos()).abs() < 1.0e-6);
}

#[test]
fn a_swing_twist_keeps_swing_and_twist_within_the_limits_for_both_swing_types() {
    for swing_type in [SwingType::Cone, SwingType::Pyramid] {
        let mut c = Ctx::default();
        let body = c.create_box(
            Vec3A::new(1.0, 10.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            MOVING,
            Vec3A::new(1.0, 0.1, 0.1),
        );
        c.body_mut(body).set_allow_sleeping(false);
        let (normal, plane, twist) = (0.2 * PI, 0.3 * PI, 0.1 * PI);
        let s = SwingTwistConstraintSettings {
            position1: RVec3::new(0.0, 10.0, 0.0),
            position2: RVec3::new(0.0, 10.0, 0.0),
            swing_type,
            normal_half_cone_angle: normal,
            plane_half_cone_angle: plane,
            twist_min_angle: -twist,
            twist_max_angle: twist,
            ..Default::default()
        };
        let id = add(&mut c, &s, BodyId::INVALID, body);
        c.w.set_angular_velocity(body, Vec3A::new(3.0, 1.5, -2.0));

        // The limits a few degrees wider: nothing the solver lets through gets clamped.
        let margin = 2.0f32.to_radians();
        let mut wider = SwingTwistConstraintPart::default();
        wider.set_swing_type(swing_type);
        wider.set_limits(
            -twist - margin,
            twist + margin,
            -plane - margin,
            plane + margin,
            -normal - margin,
            normal + margin,
        );
        let mut reached_limit = false;
        for _ in 0..120 {
            c.simulate_single_step();
            let b = c.body(body);
            let q =
                c.w.constraint_as::<SwingTwistConstraint>(id)
                    .unwrap()
                    .rotation_in_constraint_space(Body::fixed_to_world(), b);
            let (mut swing, mut twist_q) = swing_twist(q);
            assert_eq!(
                wider.clamp_swing_twist(&mut swing, &mut twist_q),
                0,
                "{swing_type:?} limits exceeded by {q}"
            );
            let gap = joint_gap(&c, id);
            assert!(gap < 0.02, "{swing_type:?} gap {gap}");
            let k = c.w.constraint_as::<SwingTwistConstraint>(id).unwrap();
            reached_limit |= k.total_lambda_twist() != 0.0
                || k.total_lambda_swing_y() != 0.0
                || k.total_lambda_swing_z() != 0.0;
        }
        assert!(reached_limit);
    }
}

#[test]
fn a_swing_twist_velocity_motor_spins_the_body_at_the_target_rate() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let body = sphere(&mut c, Vec3A::ZERO, 0.5);
    let s = SwingTwistConstraintSettings {
        normal_half_cone_angle: PI,
        plane_half_cone_angle: PI,
        twist_min_angle: -PI,
        twist_max_angle: PI,
        ..Default::default()
    };
    let id = add(&mut c, &s, BodyId::INVALID, body);
    let k = get::<SwingTwistConstraint>(&mut c, id);
    k.set_twist_motor_state(MotorState::Velocity);
    k.set_target_angular_velocity_cs(Vec3A::new(2.0, 0.0, 0.0));
    c.simulate(0.5);
    let w = c.body(body).angular_velocity();
    assert!((w - Vec3A::new(2.0, 0.0, 0.0)).length() < 1.0e-3, "{w}");
}

#[test]
fn a_swing_twist_position_motor_turns_the_body_to_the_target_orientation() {
    for swing_type in [SwingType::Cone, SwingType::Pyramid] {
        let mut c = Ctx::default();
        c.zero_gravity();
        let body = sphere(&mut c, Vec3A::ZERO, 0.5);
        let s = SwingTwistConstraintSettings {
            swing_type,
            normal_half_cone_angle: 0.5 * PI,
            plane_half_cone_angle: 0.5 * PI,
            twist_min_angle: -0.5 * PI,
            twist_max_angle: 0.5 * PI,
            ..Default::default()
        };
        let id = add(&mut c, &s, BodyId::INVALID, body);
        let target = Quat::from_xyzw(0.1, 0.2, 0.15, 1.0).normalize();
        let k = get::<SwingTwistConstraint>(&mut c, id);
        k.set_swing_motor_state(MotorState::Position);
        k.set_twist_motor_state(MotorState::Position);
        k.set_target_orientation_cs(target);
        // The constraint frame has its twist axis on X and its plane axis on Z.
        let expected = k.constraint_to_body1() * target * k.constraint_to_body2().conjugate();
        c.simulate(5.0);
        let q = c.body(body).rotation();
        assert!(
            q.dot(expected).abs() > 1.0 - 1.0e-4,
            "{swing_type:?}: {q} != {expected}"
        );
    }
}

/// Two spheres hinged to the world at their centers.
fn hinged_pair(c: &mut Ctx, r1: f32, r2: f32) -> ([BodyId; 2], [ConstraintId; 2]) {
    let p1 = Vec3A::new(0.0, 3.0, 0.0);
    let p2 = p1 + Vec3A::new(r1 + r2 + 0.02, 0.0, 0.0);
    let bodies = [sphere(c, p1, r1), sphere(c, p2, r2)];
    no_collision_between(c, &bodies);
    let hinges = [p1, p2].map(|p| HingeConstraintSettings {
        point1: to_rvec3(p),
        point2: to_rvec3(p),
        hinge_axis1: Vec3A::Z,
        hinge_axis2: Vec3A::Z,
        ..Default::default()
    });
    let ids = [
        add(c, &hinges[0], BodyId::INVALID, bodies[0]),
        add(c, &hinges[1], BodyId::INVALID, bodies[1]),
    ];
    (bodies, ids)
}

#[test]
fn gears_turn_at_the_ratio_of_their_teeth() {
    let mut c = Ctx::default();
    let ([gear1, gear2], [hinge1, hinge2]) = hinged_pair(&mut c, 0.5, 2.0);
    let mut s = GearConstraintSettings {
        hinge_axis1: Vec3A::Z,
        hinge_axis2: Vec3A::Z,
        ..Default::default()
    };
    s.set_ratio(100, 400);
    assert_eq!(s.ratio, 4.0);
    let gear = add(&mut c, &s, gear1, gear2);
    let h1 =
        c.w.constraint_as::<HingeConstraint>(hinge1)
            .unwrap()
            .clone();
    let h2 =
        c.w.constraint_as::<HingeConstraint>(hinge2)
            .unwrap()
            .clone();
    get::<GearConstraint>(&mut c, gear).set_constraints(&h1, &h2);
    c.w.set_angular_velocity(gear2, Vec3A::new(0.0, 0.0, 3.0));

    for _ in 0..240 {
        c.simulate_single_step();
        let w1 = c.body(gear1).angular_velocity().z;
        let w2 = c.body(gear2).angular_velocity().z;
        assert!((w1 + 4.0 * w2).abs() < 1.0e-3, "{w1} {w2}");
        let a1 = h1.current_angle(Body::fixed_to_world(), c.body(gear1));
        let a2 = h2.current_angle(Body::fixed_to_world(), c.body(gear2));
        let error = center_angle_around_zero((a1 + 4.0 * a2) % (2.0 * PI));
        assert!(error.abs() < 1.0e-3, "angles {a1} {a2}");
    }
    assert!(c.body(gear1).angular_velocity().z < -1.0);
    assert!(get::<GearConstraint>(&mut c, gear).total_lambda() != 0.0);
}

#[test]
fn the_gear_position_correction_removes_drift_from_the_ratio() {
    let mut c = Ctx::default();
    c.zero_gravity();
    let ([gear1, gear2], [hinge1, hinge2]) = hinged_pair(&mut c, 0.5, 1.0);
    let s = GearConstraintSettings {
        hinge_axis1: Vec3A::Z,
        hinge_axis2: Vec3A::Z,
        ratio: 2.0,
        ..Default::default()
    };
    let gear = add(&mut c, &s, gear1, gear2);
    let h1 =
        c.w.constraint_as::<HingeConstraint>(hinge1)
            .unwrap()
            .clone();
    let h2 =
        c.w.constraint_as::<HingeConstraint>(hinge2)
            .unwrap()
            .clone();
    get::<GearConstraint>(&mut c, gear).set_constraints(&h1, &h2);
    // Turn gear 1 out of mesh.
    c.w.set_rotation(gear1, Quat::from_rotation_z(0.2), Activation::Activate);
    let error = |c: &Ctx| {
        let a1 = h1.current_angle(Body::fixed_to_world(), c.body(gear1));
        let a2 = h2.current_angle(Body::fixed_to_world(), c.body(gear2));
        center_angle_around_zero((a1 + 2.0 * a2) % (2.0 * PI))
    };
    assert!((error(&c) - 0.2).abs() < 1.0e-5);
    c.simulate(1.0);
    assert!(error(&c).abs() < 1.0e-3, "{}", error(&c));
}

#[test]
fn a_rack_moves_with_its_pinion_at_the_ratio() {
    let mut c = Ctx::default();
    let pinion = sphere(&mut c, Vec3A::new(0.0, 3.0, 0.0), 0.5);
    let rack = c.create_box(
        Vec3A::new(0.0, 2.4, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MOVING,
        Vec3A::new(5.0, 0.1, 0.1),
    );
    no_collision_between(&mut c, &[pinion, rack]);
    let hinge = add(
        &mut c,
        &HingeConstraintSettings {
            point1: RVec3::new(0.0, 3.0, 0.0),
            point2: RVec3::new(0.0, 3.0, 0.0),
            hinge_axis1: Vec3A::Z,
            hinge_axis2: Vec3A::Z,
            ..Default::default()
        },
        BodyId::INVALID,
        pinion,
    );
    let slider = add(
        &mut c,
        &SliderConstraintSettings {
            point1: RVec3::new(0.0, 2.4, 0.0),
            point2: RVec3::new(0.0, 2.4, 0.0),
            slider_axis1: Vec3A::X,
            slider_axis2: Vec3A::X,
            normal_axis1: Vec3A::Y,
            normal_axis2: Vec3A::Y,
            ..Default::default()
        },
        BodyId::INVALID,
        rack,
    );
    let mut s = RackAndPinionConstraintSettings {
        hinge_axis: Vec3A::Z,
        slider_axis: Vec3A::X,
        ..Default::default()
    };
    // 10 teeth over 10 m on the rack, 1 tooth on the pinion: one turn per 1 m.
    s.set_ratio(10, 10.0, 1);
    assert!((s.ratio - 2.0 * PI).abs() < 1.0e-6);
    let s = RackAndPinionConstraintSettings { ratio: 2.0, ..s };
    let rp = add(&mut c, &s, pinion, rack);
    let h = c.w.constraint_as::<HingeConstraint>(hinge).unwrap().clone();
    let sl =
        c.w.constraint_as::<SliderConstraint>(slider)
            .unwrap()
            .clone();
    get::<RackAndPinionConstraint>(&mut c, rp).set_constraints(&h, &sl);
    c.w.set_angular_velocity(pinion, Vec3A::new(0.0, 0.0, 3.0));

    for _ in 0..120 {
        c.simulate_single_step();
        let w = c.body(pinion).angular_velocity().z;
        let v = c.body(rack).linear_velocity().x;
        assert!((w - 2.0 * v).abs() < 1.0e-3, "{w} {v}");
        let rotation = h.current_angle(Body::fixed_to_world(), c.body(pinion));
        let translation = sl.current_position(Body::fixed_to_world(), c.body(rack));
        let error = center_angle_around_zero((rotation - 2.0 * translation) % (2.0 * PI));
        assert!(error.abs() < 1.0e-3, "{rotation} {translation}");
    }
    assert!(c.body(rack).linear_velocity().x > 0.1);
}

#[test]
fn a_pulley_keeps_the_rope_length_while_the_heavier_body_pulls_the_lighter_up() {
    let mut c = Ctx::default();
    let heavy = c.create_box(
        Vec3A::new(-2.0, 5.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MOVING,
        Vec3A::splat(0.5),
    );
    let light = c.create_box(
        Vec3A::new(2.0, 5.0, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MOVING,
        Vec3A::splat(0.25),
    );
    let s = PulleyConstraintSettings {
        body_point1: RVec3::new(-2.0, 5.5, 0.0),
        fixed_point1: RVec3::new(-2.0, 10.0, 0.0),
        body_point2: RVec3::new(2.0, 5.25, 0.0),
        fixed_point2: RVec3::new(2.0, 10.0, 0.0),
        ..Default::default()
    };
    let id = add(&mut c, &s, heavy, light);
    let length = 4.5 + 4.75;
    let k = get::<PulleyConstraint>(&mut c, id);
    assert!((k.max_length() - length).abs() < 1.0e-5);
    assert_eq!(k.min_length(), 0.0);
    for _ in 0..60 {
        c.simulate_single_step();
        let current = get::<PulleyConstraint>(&mut c, id).current_length();
        assert!(current < length + 0.01, "{current}");
    }
    let fallen = 5.0 - c.position(heavy).y;
    let risen = c.position(light).y - 5.0;
    assert!(fallen > 0.5, "{fallen}");
    assert!((fallen - risen).abs() < 0.02, "{fallen} {risen}");
}

/// A hinge chain whose joints have unique priorities, added in the given order.
fn prioritized_chain(reverse: bool) -> Vec<Vec3A> {
    let mut c = Ctx::default();
    let links: Vec<BodyId> = (0..6)
        .map(|i| sphere(&mut c, Vec3A::new(i as f32 + 1.0, 10.0, 0.0), 0.2))
        .collect();
    let mut order: Vec<usize> = (0..links.len()).collect();
    if reverse {
        order.reverse();
    }
    for i in order {
        let p = to_rvec3(Vec3A::new(i as f32, 10.0, 0.0));
        let mut s = PointConstraintSettings {
            point1: p,
            point2: p,
            ..Default::default()
        };
        s.common.constraint_priority = i as u32;
        let parent = if i == 0 {
            BodyId::INVALID
        } else {
            links[i - 1]
        };
        add(&mut c, &s, parent, links[i]);
    }
    c.simulate(1.0);
    links.iter().map(|&l| c.position(l)).collect()
}

#[test]
fn unique_priorities_make_the_result_independent_of_the_order_constraints_were_added() {
    assert_eq!(prioritized_chain(false), prioritized_chain(true));
}

#[test]
fn a_body_teleported_into_a_singular_pose_is_pulled_back_by_its_joint() {
    let poses = [
        (Vec3A::new(0.0, 0.0, 4.0), Quat::from_rotation_y(PI)),
        (
            Vec3A::new(0.0, 0.0, 4.0),
            Quat::from_rotation_y(-0.5 * PI) * Quat::from_rotation_x(PI),
        ),
        (
            Vec3A::new(4.0, 0.0, 0.0),
            Quat::from_rotation_y(0.5 * PI) * Quat::from_rotation_z(0.5 * PI),
        ),
        (
            Vec3A::new(-4.0, 0.0, 0.0),
            Quat::from_rotation_y(0.5 * PI) * Quat::from_rotation_z(0.5 * PI),
        ),
    ];
    for hinge in [true, false] {
        for (offset, rotation) in poses {
            let mut c = Ctx::default();
            let origin = Vec3A::new(0.0, 10.0, 0.0);
            let anchor = c.create_box(
                origin,
                Quat::IDENTITY,
                MotionType::Static,
                crate::layers::tests::layers::NON_MOVING,
                Vec3A::splat(2.0),
            );
            let body = c.create_box(
                origin + Vec3A::new(4.0, 0.0, 0.0),
                Quat::IDENTITY,
                MotionType::Dynamic,
                MOVING,
                Vec3A::splat(2.0),
            );
            no_collision_between(&mut c, &[anchor, body]);
            let id = if hinge {
                let p = to_rvec3(origin + Vec3A::new(2.0, 0.0, 2.0));
                add(
                    &mut c,
                    &HingeConstraintSettings {
                        point1: p,
                        point2: p,
                        limits_min: -0.01,
                        limits_max: 0.01,
                        ..Default::default()
                    },
                    anchor,
                    body,
                )
            } else {
                add(
                    &mut c,
                    &FixedConstraintSettings {
                        auto_detect_point: true,
                        ..Default::default()
                    },
                    anchor,
                    body,
                )
            };
            c.w.set_position_and_rotation(
                body,
                to_rvec3(origin + offset),
                rotation,
                Activation::Activate,
            );
            c.simulate(5.0);
            let gap = joint_gap(&c, id);
            assert!(gap < 0.01, "hinge {hinge}, pose {offset}: gap {gap}");
            assert!(c.position(body).is_finite());
        }
    }
}

/// Last link of a 3 link chain after 30 and 60 steps, and gear 1 of the gear scene, as the
/// reference implementation simulates them (center of mass position, rotation; nothing sleeps).
#[allow(clippy::excessive_precision)]
#[test]
fn jointed_scenes_match_the_reference_implementation() {
    #[rustfmt::skip]
    let expected: [(Joint, [[f32; 7]; 2]); 6] = [
        (Joint::Point, [
            [1.9377043, 8.7061472, 0.0, 0.0, 0.0, 0.0504219, 0.9987280],
            [-1.2616071, 7.8916364, 0.0, 0.0, 0.0, -0.9393337, 0.3430047],
        ]),
        (Joint::Distance, [
            [1.9481896, 8.7235374, 0.0, 0.0, 0.0, 0.0215968, 0.9997668],
            [-1.2898765, 7.7588086, -0.0000002, 0.0000006, -0.0000014, -0.9698429, 0.2437310],
        ]),
        (Joint::Hinge, [
            [1.9377043, 8.7061472, 0.0, 0.0, 0.0, 0.0504219, 0.9987280],
            [-1.2616071, 7.8916364, 0.0, 0.0, 0.0, -0.9393337, 0.3430047],
        ]),
        (Joint::Fixed, [
            [2.4997098, 9.9620571, 0.0, 0.0, 0.0, -0.0095749, 0.9999542],
            [2.4998405, 9.9726009, 0.0, 0.0, 0.0, -0.0067299, 0.9999774],
        ]),
        (Joint::Cone, [
            [1.9852315, 8.6903057, 0.0, 0.0, 0.0, 0.0525093, 0.9986205],
            [0.3885443, 7.9034309, 0.0, -0.0000005, 0.0000006, -0.9142674, 0.4051113],
        ]),
        (Joint::SwingTwist, [
            [1.9852231, 8.6901855, 0.0, 0.0, 0.0, 0.0519250, 0.9986510],
            [0.3959254, 7.8923383, -0.0000007, -0.0000003, -0.0000007, -0.9099164, 0.4147916],
        ]),
    ];
    for (joint, frames) in expected {
        let mut c = Ctx::default();
        let (links, _) = chain(&mut c, joint, 3);
        for (k, e) in frames.iter().enumerate() {
            c.simulate(0.5);
            let b = c.body(links[2]);
            let p = to_vec3a(b.center_of_mass_position());
            let q = b.rotation();
            assert!(
                p.distance(Vec3A::new(e[0], e[1], e[2])) < 1.0e-4,
                "{joint:?} {k}: {p}"
            );
            let eq = Quat::from_xyzw(e[3], e[4], e[5], e[6]);
            assert!(q.dot(eq).abs() > 1.0 - 1.0e-5, "{joint:?} {k}: {q}");
        }
    }

    let mut c = Ctx::default();
    let ([gear1, gear2], [hinge1, hinge2]) = hinged_pair(&mut c, 0.5, 2.0);
    let mut s = GearConstraintSettings {
        hinge_axis1: Vec3A::Z,
        hinge_axis2: Vec3A::Z,
        ..Default::default()
    };
    s.set_ratio(100, 400);
    let gear = add(&mut c, &s, gear1, gear2);
    let h1 =
        c.w.constraint_as::<HingeConstraint>(hinge1)
            .unwrap()
            .clone();
    let h2 =
        c.w.constraint_as::<HingeConstraint>(hinge2)
            .unwrap()
            .clone();
    get::<GearConstraint>(&mut c, gear).set_constraints(&h1, &h2);
    c.w.set_angular_velocity(gear2, Vec3A::new(0.0, 0.0, 3.0));
    for q_expected in [
        Quat::from_xyzw(0.0, 0.0, -0.1866453, -0.9824274),
        Quat::from_xyzw(0.0, 0.0, 0.3667311, 0.9303270),
    ] {
        c.simulate(0.5);
        let (w1, w2) = (
            c.body(gear1).angular_velocity().z,
            c.body(gear2).angular_velocity().z,
        );
        assert!((w1 - -11.8153849).abs() < 1.0e-4, "{w1}");
        assert!((w2 - 2.9538462).abs() < 1.0e-4, "{w2}");
        assert!(c.body(gear1).rotation().dot(q_expected).abs() > 1.0 - 1.0e-5);
    }
}
