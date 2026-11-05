//! Simulation islands, sleeping and activation.

use super::*;
use crate::body::MotionProperties;
use crate::geometry::AABox;
use crate::layers::NoFilter;
use crate::test_util::assert_vec_approx;

fn island_index(c: &Ctx, id: BodyId) -> u32 {
    let body = c.body(id);
    if body.is_static() {
        MotionProperties::INACTIVE
    } else {
        body.motion_properties().unwrap().island_index()
    }
}

#[test]
fn a_body_falls_asleep_on_the_floor_and_wakes_only_when_activated() {
    for (dt, steps) in [(1.0 / 60.0, 1), (2.0 / 60.0, 2), (4.0 / 60.0, 4)] {
        let mut c = Ctx::new(dt, steps);
        let slop = c.w.settings().penetration_slop;
        let activations = log_activations(&mut c.w);
        let floor = c.create_floor();
        assert!(!c.w.is_active(floor));
        let s = BodyCreationSettings::new(
            Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
            to_rvec3(Vec3A::new(0.0, 5.0, 0.0)),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layers::MOVING,
        );
        let body = c.create_body(&s, Activation::DontActivate);
        assert!(!c.w.is_active(body));
        assert_eq!(activations.count(), 0);

        // A sleeping body does not move by itself.
        c.simulate(1.0);
        assert_eq!(c.position(body), Vec3A::new(0.0, 5.0, 0.0));
        assert!(!c.w.is_active(body));
        assert_eq!(activations.count(), 0);

        c.w.activate_body(body);
        assert!(c.w.is_active(body));
        assert_eq!(c.velocity(body), Vec3A::ZERO);
        assert_eq!(activations.count(), 1);
        assert!(activations.contains(ActivationEvent::Activated(body)));
        activations.clear();

        c.simulate_single_step();
        assert!(c.w.is_active(body));
        assert_eq!(activations.count(), 0);
        assert!(c.velocity(body) != Vec3A::ZERO);

        // It settles on the floor and goes to sleep within 5 seconds.
        c.simulate(5.0);
        assert_vec_approx(c.position(body), Vec3A::new(0.0, 0.5, 0.0), 1.1 * slop);
        assert_eq!(c.velocity(body), Vec3A::ZERO);
        assert_eq!(c.body(body).angular_velocity(), Vec3A::ZERO);
        assert!(!c.w.is_active(body));
        assert_eq!(activations.count(), 1);
        assert!(activations.contains(ActivationEvent::Deactivated(body)));
    }
}

/// A row of overlapping boxes: the left one is shot into the others fast enough to tunnel
/// through its neighbor in one step unless the whole row wakes and collides in that step.
fn row_activates_in_one_step(reverse_create: bool) {
    let mut c = Ctx::default();
    let slop = c.w.settings().penetration_slop;
    let activations = log_activations(&mut c.w);
    let contacts = log_contacts(&mut c.w);
    let n = 10;
    let x = |i: usize| i as f32 * (1.0 - slop);
    let mut ids = vec![BodyId::INVALID; n];
    let order: Vec<usize> = if reverse_create {
        (0..n).rev().collect()
    } else {
        (0..n).collect()
    };
    for i in order {
        ids[i] = c.create_shape_body(
            Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
            Vec3A::new(x(i), 0.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            MotionQuality::Discrete,
            layers::MOVING,
            Activation::DontActivate,
        );
    }
    assert_eq!(activations.count(), 0);
    assert!(ids.iter().all(|&id| !c.w.is_active(id)));

    c.w.set_linear_velocity(ids[0], Vec3A::new(500.0, 0.0, 0.0));
    assert_eq!(activations.count(), 1);
    assert!(activations.contains(ActivationEvent::Activated(ids[0])));
    assert!(ids[1..].iter().all(|&id| !c.w.is_active(id)));
    activations.clear();

    c.simulate_single_step();

    // The others woke and every body collided with its neighbors only.
    assert_eq!(activations.count(), n - 1);
    assert_eq!(contacts.count(), 2 * (n - 1));
    for (i, &id) in ids.iter().enumerate() {
        assert!(c.w.is_active(id));
        assert!(c.position(id).x > x(i), "box {i} did not move right");
    }
    let entries = contacts.entries();
    let find = |kind: EventType, a: BodyId, b: BodyId| {
        entries.iter().position(|e| {
            e.kind == kind && ((e.body1 == a && e.body2 == b) || (e.body1 == b && e.body2 == a))
        })
    };
    for pair in ids.windows(2) {
        assert!(activations.contains(ActivationEvent::Activated(pair[1])));
        let validate = find(EventType::Validate, pair[0], pair[1]).expect("validated");
        let add = find(EventType::Add, pair[0], pair[1]).expect("added");
        assert!(add > validate);
        assert!(c.position(pair[0]).x < c.position(pair[1]).x, "tunneled");
    }
}

#[test]
fn bodies_woken_by_a_contact_collide_in_the_same_step() {
    row_activates_in_one_step(false);
    row_activates_in_one_step(true);
}

#[test]
fn bodies_settle_and_sleep_in_the_layers_they_collide_with() {
    let mut c = Ctx::default();
    let mut settings = *c.w.settings();
    settings.penetration_slop = 0.0;
    c.w.set_settings(settings);
    c.create_floor();
    let mut make = |y: f32, layer| {
        c.create_box(
            Vec3A::new(0.0, y, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            layer,
            Vec3A::splat(0.5),
        )
    };
    let moving = [make(1.0, layers::MOVING), make(2.0, layers::MOVING)];
    let hq = [make(3.0, layers::HQ_DEBRIS), make(4.0, layers::HQ_DEBRIS)];
    let lq = [make(5.0, layers::LQ_DEBRIS), make(6.0, layers::LQ_DEBRIS)];
    let all = [moving, hq, lq].concat();
    let at = |y: f32| Vec3A::new(0.0, y, 0.0);
    let slop = 0.02;

    c.simulate(5.0);
    assert!(all.iter().all(|&id| !c.w.is_active(id)), "not asleep");
    // Moving boxes stack, high quality debris lands on them but not on each other, low
    // quality debris falls through everything but the floor.
    assert_vec_approx(c.position(moving[0]), at(0.5), slop);
    assert_vec_approx(c.position(moving[1]), at(1.5), slop);
    for id in hq {
        assert_vec_approx(c.position(id), at(2.5), slop);
    }
    for id in lq {
        assert_vec_approx(c.position(id), at(0.5), slop);
    }

    // High quality debris becomes low quality debris and falls to the floor.
    for id in hq {
        c.w.set_object_layer(id, layers::LQ_DEBRIS);
        c.w.activate_body(id);
    }
    c.simulate(5.0);
    assert!(all.iter().all(|&id| !c.w.is_active(id)), "not asleep");
    assert_vec_approx(c.position(moving[0]), at(0.5), slop);
    assert_vec_approx(c.position(moving[1]), at(1.5), slop);
    for id in hq.iter().chain(&lq) {
        assert_vec_approx(c.position(*id), at(0.5), slop);
    }

    // Moving boxes become high quality debris (same broadphase layer) and fall through too.
    for id in moving {
        c.w.set_object_layer(id, layers::HQ_DEBRIS);
        c.w.activate_body(id);
    }
    c.simulate(5.0);
    assert!(all.iter().all(|&id| !c.w.is_active(id)), "not asleep");
    for id in all {
        assert_vec_approx(c.position(id), at(0.5), slop);
    }
}

#[test]
fn only_touching_dynamic_bodies_share_an_island() {
    let types = [
        MotionType::Static,
        MotionType::Kinematic,
        MotionType::Dynamic,
    ];
    for m1 in types {
        for m2 in types {
            for m3 in types {
                let mut c = Ctx::default();
                let mut make = |x: f32, m| {
                    c.create_box(
                        Vec3A::new(x, 0.0, 0.0),
                        Quat::IDENTITY,
                        m,
                        layers::MOVING,
                        Vec3A::ONE,
                    )
                };
                let (b1, b2, b3) = (make(0.0, m1), make(1.99, m2), make(3.98, m3));
                c.simulate_single_step();
                let (i1, i2, i3) = (
                    island_index(&c, b1),
                    island_index(&c, b2),
                    island_index(&c, b3),
                );
                let case = format!("{m1:?} {m2:?} {m3:?}");
                let check_end = |m: MotionType, i: u32, middle: u32, other: u32| {
                    if m == MotionType::Dynamic && m2 == MotionType::Dynamic {
                        assert_ne!(i, MotionProperties::INACTIVE, "{case}");
                        assert_eq!(i, middle, "{case}");
                    } else if m != MotionType::Static {
                        assert_ne!(i, MotionProperties::INACTIVE, "{case}");
                        assert_ne!(i, middle, "{case}");
                        assert_ne!(i, other, "{case}");
                    } else {
                        assert_eq!(i, MotionProperties::INACTIVE, "{case}");
                    }
                };
                check_end(m1, i1, i2, i3);
                check_end(m3, i3, i2, i1);
            }
        }
    }
}

#[test]
fn a_stack_of_ten_boxes_falls_asleep_when_the_reference_engine_does() {
    let mut c = Ctx::default();
    c.create_floor();
    let ids: Vec<BodyId> = (0..10)
        .map(|i| {
            c.create_box(
                Vec3A::new(0.0, 0.5 + i as f32, 0.0),
                Quat::IDENTITY,
                MotionType::Dynamic,
                layers::MOVING,
                Vec3A::splat(0.5),
            )
        })
        .collect();
    let mut asleep_at = None;
    for step in 1..=600 {
        c.simulate_single_step();
        if ids.iter().all(|&id| !c.w.is_active(id)) {
            asleep_at = Some(step);
            break;
        }
    }
    // The reference engine puts the whole stack to sleep after 106 steps.
    let step = asleep_at.expect("the stack never fell asleep");
    assert!((100..=112).contains(&step), "asleep after {step} steps");
    #[allow(clippy::excessive_precision)]
    let reference = [
        [0.000444, 0.499864, 0.000267],
        [0.001793, 1.495959, 0.000422],
        [0.004490, 2.494117, 0.000086],
        [0.008040, 3.493848, -0.000199],
        [0.012380, 4.490550, -0.000010],
        [0.017628, 5.489438, 0.000259],
        [0.023541, 6.489245, 0.000625],
        [0.029842, 7.487500, 0.001075],
        [0.036463, 8.487174, 0.001337],
        [0.043245, 9.487103, 0.001566],
    ];
    for (&id, r) in ids.iter().zip(reference) {
        assert_vec_approx(c.position(id), Vec3A::from_array(r), 2.0e-3);
        assert_eq!(c.velocity(id), Vec3A::ZERO);
    }
    // Asleep it stays exactly where it is.
    let before: Vec<Vec3A> = ids.iter().map(|&id| c.position(id)).collect();
    c.simulate(2.0);
    let after: Vec<Vec3A> = ids.iter().map(|&id| c.position(id)).collect();
    assert_eq!(before, after);
}

#[test]
fn a_body_that_may_not_sleep_stays_awake() {
    let mut c = Ctx::default();
    c.create_floor();
    let body = c.create_box(
        Vec3A::new(0.0, 0.5, 0.0),
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::splat(0.5),
    );
    c.body_mut(body).set_allow_sleeping(false);
    c.simulate(3.0);
    assert!(c.w.is_active(body));
    c.body_mut(body).set_allow_sleeping(true);
    c.simulate(3.0);
    assert!(!c.w.is_active(body));
}

#[test]
fn activating_a_box_wakes_only_the_sleeping_bodies_inside_it() {
    let mut c = Ctx::default();
    let activations = log_activations(&mut c.w);
    let make = |c: &mut Ctx, x: f32| {
        c.create_shape_body(
            Arc::new(BoxShape::new(Vec3A::splat(0.5), 0.05)),
            Vec3A::new(x, 0.0, 0.0),
            Quat::IDENTITY,
            MotionType::Dynamic,
            MotionQuality::Discrete,
            layers::MOVING,
            Activation::DontActivate,
        )
    };
    let near = make(&mut c, 0.0);
    let far = make(&mut c, 10.0);
    c.w.activate_bodies_in_aabox(
        &AABox::new(Vec3A::splat(-1.0), Vec3A::splat(1.0)),
        &NoFilter,
        &NoFilter,
    );
    assert!(c.w.is_active(near));
    assert!(!c.w.is_active(far));
    assert_eq!(activations.count(), 1);
}
