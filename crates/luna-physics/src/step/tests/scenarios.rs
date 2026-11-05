//! Whole-scene behavior: stacks rest, pyramids stand, bounces reach the right height and
//! identical runs give identical results.

use super::*;

fn create_unit_box(c: &mut Ctx, p: Vec3A) -> BodyId {
    c.create_box(
        p,
        Quat::IDENTITY,
        MotionType::Dynamic,
        layers::MOVING,
        Vec3A::splat(0.5),
    )
}

/// Largest distance any body moved from where it started.
fn max_drift(c: &Ctx, start: &[(BodyId, Vec3A)]) -> f32 {
    start
        .iter()
        .map(|&(id, p)| (c.position(id) - p).length())
        .fold(0.0, f32::max)
}

fn horizontal(v: Vec3A) -> f32 {
    (v * Vec3A::new(1.0, 0.0, 1.0)).length()
}

// With sleeping disabled a tall stack never fully stops: like the reference engine's, its upper boxes
// keep swaying by centimeters. Resting here means the stack stays put on the floor, no box slips
// off or tips, and the boxes sink no further than the penetration slop allows.
#[test]
fn a_stack_of_ten_boxes_comes_to_rest_without_drifting() {
    let mut c = Ctx::default();
    let mut settings = *c.w.settings();
    settings.allow_sleeping = false;
    c.w.set_settings(settings);
    c.create_floor();
    let slop = c.w.settings().penetration_slop;
    let start: Vec<(BodyId, Vec3A)> = (0..10)
        .map(|i| {
            let p = Vec3A::new(0.0, 0.5 + i as f32, 0.0);
            (create_unit_box(&mut c, p), p)
        })
        .collect();

    let mut top_sway_first_10s = 0.0f32;
    for step in 0..(40.0 / c.dt) as u32 {
        c.simulate_single_step();
        let bottom = c.position(start[0].0);
        assert!(horizontal(bottom) < 0.01, "the stack walks: {bottom}");
        for pair in start.windows(2) {
            let (below, above) = (c.position(pair[0].0), c.position(pair[1].0));
            assert!(
                horizontal(above - below) < 0.1,
                "a box slips off the one below"
            );
        }
        if step < 600 {
            top_sway_first_10s = top_sway_first_10s.max(horizontal(c.position(start[9].0)));
        }
    }
    for (i, &(id, p)) in start.iter().enumerate() {
        let sink = p.y - c.position(id).y;
        assert!(
            (0.0..(i + 1) as f32 * slop).contains(&sink),
            "box {i} sank {sink} m"
        );
        assert_quat_approx(c.body(id).rotation(), Quat::IDENTITY, 0.05);
    }
    // With sleeping disabled the reference engine's top box sways at most 0.0910 m in the first
    // ten seconds.
    assert!(
        (top_sway_first_10s - 0.0910).abs() < 1.0e-3,
        "sway {top_sway_first_10s}"
    );
}

#[test]
fn a_two_box_stack_follows_the_reference_engine_step_by_step() {
    let mut c = Ctx::default();
    c.create_floor();
    create_unit_box(&mut c, Vec3A::new(0.0, 0.5, 0.0));
    let top = create_unit_box(&mut c, Vec3A::new(0.0, 1.5, 0.0));
    // The first and sixth step of the same scene in the reference engine.
    let expected = [
        (
            0,
            Vec3A::new(0.00139187, -3.27877e-8, 0.000508751),
            Vec3A::new(-0.00163708, -0.000428848, 0.00334226),
        ),
        (
            5,
            Vec3A::new(-0.000194021, -5.07971e-10, -0.000104232),
            Vec3A::new(0.000234651, -1.5018e-5, -0.000439013),
        ),
    ];
    for step in 0..6 {
        c.simulate_single_step();
        for &(at, w, v) in &expected {
            if at == step {
                crate::test_util::assert_vec_approx(c.body(top).angular_velocity(), w, 5.0e-6);
                crate::test_util::assert_vec_approx(c.velocity(top), v, 5.0e-6);
            }
        }
    }
}

/// A pyramid of unit boxes, `layers` high, built as a square of boxes on every layer.
fn build_pyramid(c: &mut Ctx, layers_high: u32) -> Vec<(BodyId, Vec3A)> {
    let mut bodies = Vec::new();
    for layer in 0..layers_high {
        let n = layers_high - layer;
        let offset = -0.5 * (n as f32 - 1.0);
        for x in 0..n {
            for z in 0..n {
                let p = Vec3A::new(offset + x as f32, 0.5 + layer as f32, offset + z as f32);
                bodies.push((create_unit_box(c, p), p));
            }
        }
    }
    bodies
}

#[test]
fn a_pyramid_of_boxes_stays_standing_for_ten_seconds() {
    let mut c = Ctx::default();
    c.create_floor();
    let start = build_pyramid(&mut c, 6);
    assert!(c.simulate(10.0).is_empty());
    let drift = max_drift(&c, &start);
    assert!(drift < 0.05, "a box moved {drift} m");
    for &(id, _) in &start {
        assert_quat_approx(c.body(id).rotation(), Quat::IDENTITY, 1.0e-2);
    }
}

#[test]
fn a_bouncing_sphere_reaches_the_height_its_restitution_predicts() {
    let mut c = Ctx::new(1.0 / 240.0, 1);
    c.create_floor();
    let (radius, drop_height, restitution) = (0.5f32, 5.0f32, 0.5f32);
    let body = c.create_sphere(
        Vec3A::new(0.0, radius + drop_height, 0.0),
        radius,
        MotionType::Dynamic,
        layers::MOVING,
    );
    c.body_mut(body).set_restitution(restitution);

    // Fall, bounce, then track the top of the first rebound.
    let mut bounced = false;
    let mut apex = 0.0f32;
    for _ in 0..(3.0 / c.dt) as u32 {
        c.simulate_single_step();
        let (y, vy) = (c.position(body).y - radius, c.velocity(body).y);
        if !bounced {
            bounced = vy > 0.0;
        } else if vy > 0.0 || apex == 0.0 {
            apex = apex.max(y);
        } else {
            break;
        }
    }
    let expected = restitution * restitution * drop_height;
    assert!(bounced);
    assert!(
        (apex - expected).abs() < 0.02 * expected,
        "apex {apex}, expected {expected}"
    );
}

/// Positions and rotations of every body as raw bits.
fn snapshot(c: &Ctx, ids: &[BodyId]) -> Vec<[u32; 7]> {
    ids.iter()
        .map(|&id| {
            let (p, q) = (c.position(id), c.body(id).rotation());
            [p.x, p.y, p.z, q.x, q.y, q.z, q.w].map(f32::to_bits)
        })
        .collect()
}

#[test]
fn identical_scenes_simulate_to_identical_states() {
    let run = || {
        let mut c = Ctx::default();
        c.create_floor();
        let mut ids: Vec<BodyId> = build_pyramid(&mut c, 4)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        // Something to knock it over, so contacts come and go.
        let ball = c.create_sphere(
            Vec3A::new(-8.0, 1.5, 0.3),
            1.0,
            MotionType::Dynamic,
            layers::MOVING,
        );
        c.body_mut(ball)
            .set_linear_velocity(Vec3A::new(15.0, 0.0, 0.0));
        ids.push(ball);
        c.simulate(2.0);
        snapshot(&c, &ids)
    };
    assert_eq!(run(), run());
}
