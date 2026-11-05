//! Every joint type saves and restores its state, so a rollback repeats a jointed scene exactly.

use super::*;
use crate::constraints::{
    ConeConstraintSettings, DistanceConstraintSettings, FixedConstraintSettings, GearConstraint,
    GearConstraintSettings, HingeConstraint, HingeConstraintSettings, MotorState, PathConstraint,
    PathConstraintPathHermite, PathConstraintSettings, PathRotationConstraintType,
    PointConstraintSettings, PulleyConstraintSettings, RackAndPinionConstraint,
    RackAndPinionConstraintSettings, SixDofAxis, SixDofConstraint, SixDofConstraintSettings,
    SliderConstraint, SliderConstraintSettings, SpringMode, SpringSettings, SwingTwistConstraint,
    SwingTwistConstraintSettings,
};
use crate::layers::tests::layers::MOVING;
use crate::math::{RVec3, to_rvec3};
use crate::state::{StateRecorder, StateRecorderState};
use crate::step::tests::Ctx;

fn moving_box(c: &mut Ctx, p: Vec3A, w: Vec3A) -> BodyId {
    let id = c.create_box(
        p,
        Quat::from_rotation_y(0.3),
        MotionType::Dynamic,
        MOVING,
        Vec3A::new(0.4, 0.2, 0.3),
    );
    c.body_mut(id).set_allow_sleeping(false);
    c.w.set_linear_and_angular_velocity(id, Vec3A::new(1.0, 2.0, -0.5), w);
    id
}

/// One body per joint type hanging from the world (gears, rack and pulley use two), each joint
/// with limits, springs or motors that keep it working, plus a floor to land on.
fn jointed_scene() -> (Ctx, Vec<BodyId>) {
    let mut c = Ctx::default();
    c.create_floor();
    let world = BodyId::INVALID;
    let mut bodies = Vec::new();
    let at = |i: usize| Vec3A::new(3.0 * i as f32, 4.0, 0.0);
    let w = Vec3A::new(0.5, 3.0, 1.0);
    let p = |v: Vec3A| to_rvec3(v);

    let b = moving_box(&mut c, at(0), w);
    add(
        &mut c,
        &PointConstraintSettings {
            point1: p(at(0) + Vec3A::Y),
            point2: p(at(0) + Vec3A::Y),
            ..Default::default()
        },
        world,
        b,
    );
    bodies.push(b);

    let b = moving_box(&mut c, at(1), w);
    add(
        &mut c,
        &DistanceConstraintSettings {
            point1: p(at(1) + 2.0 * Vec3A::Y),
            point2: p(at(1)),
            min_distance: 1.5,
            max_distance: 2.5,
            limits_spring_settings: SpringSettings::new(SpringMode::FrequencyAndDamping, 2.0, 0.1),
            ..Default::default()
        },
        world,
        b,
    );
    bodies.push(b);

    let b = moving_box(&mut c, at(2), w);
    let hinge = add(
        &mut c,
        &HingeConstraintSettings {
            point1: p(at(2) + Vec3A::Y),
            point2: p(at(2) + Vec3A::Y),
            hinge_axis1: Vec3A::Z,
            hinge_axis2: Vec3A::Z,
            limits_min: -1.0,
            limits_max: 1.0,
            ..Default::default()
        },
        world,
        b,
    );
    let k = get::<HingeConstraint>(&mut c, hinge);
    k.set_motor_state(MotorState::Velocity);
    k.set_target_angular_velocity(2.0);
    bodies.push(b);

    let b = moving_box(&mut c, at(3), w);
    add(
        &mut c,
        &FixedConstraintSettings {
            auto_detect_point: true,
            ..Default::default()
        },
        world,
        b,
    );
    bodies.push(b);

    let b = moving_box(&mut c, at(4), w);
    add(
        &mut c,
        &ConeConstraintSettings {
            point1: p(at(4) + Vec3A::Y),
            point2: p(at(4) + Vec3A::Y),
            twist_axis1: -Vec3A::Y,
            twist_axis2: -Vec3A::Y,
            half_cone_angle: 0.4,
            ..Default::default()
        },
        world,
        b,
    );
    bodies.push(b);

    let b = moving_box(&mut c, at(5), w);
    let st = add(
        &mut c,
        &SwingTwistConstraintSettings {
            position1: p(at(5) + Vec3A::Y),
            position2: p(at(5) + Vec3A::Y),
            twist_axis1: -Vec3A::Y,
            twist_axis2: -Vec3A::Y,
            plane_axis1: Vec3A::X,
            plane_axis2: Vec3A::X,
            normal_half_cone_angle: 0.5,
            plane_half_cone_angle: 0.3,
            twist_min_angle: -0.2,
            twist_max_angle: 0.3,
            ..Default::default()
        },
        world,
        b,
    );
    let k = get::<SwingTwistConstraint>(&mut c, st);
    k.set_swing_motor_state(MotorState::Position);
    k.set_twist_motor_state(MotorState::Velocity);
    k.set_target_angular_velocity_cs(Vec3A::new(1.0, 0.0, 0.0));
    k.set_target_orientation_cs(Quat::from_rotation_z(0.2));
    bodies.push(b);

    let b = moving_box(&mut c, at(6), w);
    let slider = add(
        &mut c,
        &SliderConstraintSettings {
            auto_detect_point: true,
            slider_axis1: Vec3A::X,
            slider_axis2: Vec3A::X,
            normal_axis1: Vec3A::Y,
            normal_axis2: Vec3A::Y,
            limits_min: -1.0,
            limits_max: 1.0,
            max_friction_force: 2.0,
            ..Default::default()
        },
        world,
        b,
    );
    let k = get::<SliderConstraint>(&mut c, slider);
    k.set_motor_state(MotorState::Position);
    k.set_target_position(0.5);
    bodies.push(b);

    let b = moving_box(&mut c, at(7), w);
    let mut s = SixDofConstraintSettings {
        position1: p(at(7) + Vec3A::Y),
        position2: p(at(7) + Vec3A::Y),
        ..Default::default()
    };
    s.make_fixed_axis(SixDofAxis::TranslationX);
    s.make_fixed_axis(SixDofAxis::TranslationZ);
    s.set_limited_axis(SixDofAxis::TranslationY, -0.5, 0.2);
    s.make_free_axis(SixDofAxis::RotationY);
    s.set_limited_axis(SixDofAxis::RotationX, -0.3, 0.3);
    s.set_limited_axis(SixDofAxis::RotationZ, -0.3, 0.3);
    let six = add(&mut c, &s, world, b);
    let k = get::<SixDofConstraint>(&mut c, six);
    k.set_motor_state(SixDofAxis::RotationY, MotorState::Velocity);
    k.set_motor_state(SixDofAxis::TranslationY, MotorState::Position);
    k.set_target_angular_velocity_cs(Vec3A::new(0.0, 1.5, 0.0));
    k.set_target_position_cs(Vec3A::new(0.0, -0.2, 0.0));
    bodies.push(b);

    let b = moving_box(&mut c, at(8), w);
    let mut path = PathConstraintPathHermite::new();
    path.add_point(Vec3A::ZERO, Vec3A::new(2.0, 0.0, 0.0), Vec3A::Y);
    path.add_point(
        Vec3A::new(2.0, 0.0, 1.0),
        Vec3A::new(2.0, 0.0, 0.0),
        Vec3A::Y,
    );
    let path_id = add(
        &mut c,
        &PathConstraintSettings {
            path: Some(Arc::new(path)),
            path_position: at(8),
            rotation_constraint_type: PathRotationConstraintType::ConstrainAroundTangent,
            max_friction_force: 1.0,
            ..Default::default()
        },
        world,
        b,
    );
    let k = get::<PathConstraint>(&mut c, path_id);
    k.set_position_motor_state(MotorState::Position);
    k.set_target_path_fraction(0.8);
    bodies.push(b);

    // Gears and a rack driven by their hinges.
    let o = at(9);
    let g1 = sphere(&mut c, o, 0.5);
    let g2 = sphere(&mut c, o + Vec3A::new(1.52, 0.0, 0.0), 1.0);
    let r = c.create_box(
        o + Vec3A::new(0.0, -0.6, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        MOVING,
        Vec3A::new(2.0, 0.1, 0.1),
    );
    no_collision_between(&mut c, &[g1, g2, r]);
    let hinge_at = |c: &mut Ctx, b: BodyId| {
        let q = c.body(b).center_of_mass_position();
        add(
            c,
            &HingeConstraintSettings {
                point1: q,
                point2: q,
                hinge_axis1: Vec3A::Z,
                hinge_axis2: Vec3A::Z,
                ..Default::default()
            },
            BodyId::INVALID,
            b,
        )
    };
    let h1 = hinge_at(&mut c, g1);
    let h2 = hinge_at(&mut c, g2);
    let rq = c.body(r).center_of_mass_position();
    let rs = add(
        &mut c,
        &SliderConstraintSettings {
            point1: rq,
            point2: rq,
            slider_axis1: Vec3A::X,
            slider_axis2: Vec3A::X,
            normal_axis1: Vec3A::Y,
            normal_axis2: Vec3A::Y,
            ..Default::default()
        },
        world,
        r,
    );
    let gear = add(
        &mut c,
        &GearConstraintSettings {
            hinge_axis1: Vec3A::Z,
            hinge_axis2: Vec3A::Z,
            ratio: 2.0,
            ..Default::default()
        },
        g1,
        g2,
    );
    let rack = add(
        &mut c,
        &RackAndPinionConstraintSettings {
            hinge_axis: Vec3A::Z,
            slider_axis: Vec3A::X,
            ratio: 2.0,
            ..Default::default()
        },
        g1,
        r,
    );
    let hc1 = c.w.constraint_as::<HingeConstraint>(h1).unwrap().clone();
    let hc2 = c.w.constraint_as::<HingeConstraint>(h2).unwrap().clone();
    let sc = c.w.constraint_as::<SliderConstraint>(rs).unwrap().clone();
    get::<GearConstraint>(&mut c, gear).set_constraints(&hc1, &hc2);
    get::<RackAndPinionConstraint>(&mut c, rack).set_constraints(&hc1, &sc);
    c.w.set_angular_velocity(g2, Vec3A::new(0.0, 0.0, 3.0));
    bodies.extend([g1, g2, r]);

    let o = at(11);
    let a = moving_box(&mut c, o, w);
    let b = moving_box(&mut c, o + Vec3A::new(1.0, 0.0, 0.0), w);
    add(
        &mut c,
        &PulleyConstraintSettings {
            body_point1: p(o),
            fixed_point1: p(o + 3.0 * Vec3A::Y),
            body_point2: p(o + Vec3A::X),
            fixed_point2: p(o + Vec3A::X + 3.0 * Vec3A::Y),
            ..Default::default()
        },
        a,
        b,
    );
    bodies.extend([a, b]);
    (c, bodies)
}

fn poses(c: &Ctx, ids: &[BodyId]) -> Vec<(RVec3, Quat, Vec3A, Vec3A)> {
    ids.iter()
        .map(|&id| {
            let b = c.body(id);
            (
                b.center_of_mass_position(),
                b.rotation(),
                b.linear_velocity(),
                b.angular_velocity(),
            )
        })
        .collect()
}

fn run(c: &mut Ctx, ids: &[BodyId], frames: usize) -> Vec<Vec<(RVec3, Quat, Vec3A, Vec3A)>> {
    (0..frames)
        .map(|_| {
            c.simulate_single_step();
            poses(c, ids)
        })
        .collect()
}

#[test]
fn every_joint_type_resumes_bit_for_bit_after_a_rollback() {
    let (mut c, ids) = jointed_scene();
    c.simulate(0.5);
    let mut start = StateRecorder::new();
    c.w.save_state(&mut start, StateRecorderState::ALL, None);
    let first = run(&mut c, &ids, 60);
    let mut end = StateRecorder::new();
    c.w.save_state(&mut end, StateRecorderState::ALL, None);

    assert!(c.w.restore_state(&mut start.clone(), None));
    let again = run(&mut c, &ids, 60);
    assert_eq!(first.iter().zip(&again).position(|(a, b)| a != b), None);
    let mut end_again = StateRecorder::new();
    c.w.save_state(&mut end_again, StateRecorderState::ALL, None);
    assert!(end_again.is_equal(&end));

    // Without the constraint state (accumulated impulses, motor targets), warm starting differs.
    let mut no_constraints = StateRecorder::new();
    let (mut c2, _) = jointed_scene();
    c2.simulate(0.5);
    c2.w.save_state(
        &mut no_constraints,
        StateRecorderState::ALL ^ StateRecorderState::CONSTRAINTS,
        None,
    );
    assert!(c.w.restore_state(&mut no_constraints, None));
    assert_ne!(run(&mut c, &ids, 60), first);
}

#[test]
fn a_restore_brings_back_motor_states_and_targets() {
    let (mut c, _) = jointed_scene();
    let hinge = c.w.constraints().ids()[2];
    let mut r = StateRecorder::new();
    c.w.save_state(&mut r, StateRecorderState::CONSTRAINTS, None);
    let k = get::<HingeConstraint>(&mut c, hinge);
    k.set_motor_state(MotorState::Off);
    k.set_target_angular_velocity(-7.0);
    k.set_enabled(false);
    assert!(c.w.restore_state(&mut r, None));
    let k = get::<HingeConstraint>(&mut c, hinge);
    assert_eq!(k.motor_state(), MotorState::Velocity);
    assert_eq!(k.target_angular_velocity(), 2.0);
    assert!(k.enabled());
}
