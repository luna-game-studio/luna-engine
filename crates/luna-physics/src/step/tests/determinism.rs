//! The same scene stepped on one thread and on many gives identical bodies after every step.

use super::parallel::pool;
use super::*;
use crate::constraints::SwingTwistConstraintSettings;
use crate::layers::{CollisionGroup, GroupFilterTable};
use crate::math::{RVec3, to_rvec3};
use crate::test_util::TestRandom;

/// Everything compared per body: awake, center of mass, rotation, velocities, world bounds.
fn snapshot(c: &Ctx) -> Vec<(bool, RVec3, Quat, Vec3A, Vec3A, Vec3A, Vec3A)> {
    c.w.bodies()
        .iter()
        .map(|b| {
            let bounds = b.world_space_bounds();
            (
                b.is_active(),
                b.center_of_mass_position(),
                b.rotation(),
                b.linear_velocity(),
                b.angular_velocity(),
                bounds.min,
                bounds.max,
            )
        })
        .collect()
}

fn compare_simulations(create: fn(&mut Ctx), total: f32) {
    let run = |threads| {
        pool(threads).install(|| {
            let mut c = Ctx::default();
            create(&mut c);
            let steps = (total / c.dt) as u32 + 1;
            (0..steps)
                .map(|_| {
                    c.simulate_single_step();
                    snapshot(&c)
                })
                .collect::<Vec<_>>()
        })
    };
    let one = run(1);
    let many = run(16);
    let first_difference = one.iter().zip(&many).position(|(a, b)| a != b);
    assert_eq!(first_difference, None, "steps differ from this one on");
}

fn grid_of_boxes(c: &mut Ctx, quality: MotionQuality, extra_velocity: Vec3A) {
    let mut random = TestRandom::new(5489);
    c.create_floor();
    for x in 0..5 {
        for z in 0..5 {
            let id = c.create_shape_body(
                Arc::new(BoxShape::new(Vec3A::splat(0.1), 0.05)),
                Vec3A::new(x as f32, 5.0, z as f32),
                random.rotation(),
                MotionType::Dynamic,
                quality,
                layers::MOVING,
                Activation::Activate,
            );
            let restitution = random.unit();
            let velocity = random.unit_vector() + extra_velocity;
            c.body_mut(id).set_restitution(restitution);
            c.body_mut(id).set_linear_velocity(velocity);
        }
    }
}

#[test]
fn grid_of_boxes_discrete_is_deterministic() {
    compare_simulations(
        |c| grid_of_boxes(c, MotionQuality::Discrete, Vec3A::ZERO),
        5.0,
    );
}

#[test]
fn grid_of_boxes_linear_cast_is_deterministic() {
    compare_simulations(
        |c| grid_of_boxes(c, MotionQuality::LinearCast, Vec3A::new(0.0, 5.0, 0.0)),
        5.0,
    );
}

#[test]
fn grid_of_constrained_boxes_is_deterministic() {
    compare_simulations(
        |c| {
            let mut random = TestRandom::new(5489);
            c.create_floor();
            const N: u32 = 5;
            // Adjacent links of a chain do not collide.
            let mut table = GroupFilterTable::new(N);
            for i in 0..N - 1 {
                table.disable_collision(i, i + 1);
            }
            let table = Arc::new(table);
            for x in 0..N {
                let mut prev = None;
                for z in 0..N {
                    let p = Vec3A::new(x as f32, 5.0, 0.2 * z as f32);
                    let id = c.create_box(
                        p,
                        random.rotation(),
                        MotionType::Dynamic,
                        layers::MOVING,
                        Vec3A::splat(0.1),
                    );
                    let restitution = random.unit();
                    let velocity = random.unit_vector();
                    let body = c.body_mut(id);
                    body.set_restitution(restitution);
                    body.set_linear_velocity(velocity);
                    body.set_collision_group(CollisionGroup {
                        group_filter: Some(table.clone()),
                        group_id: x,
                        sub_group_id: z,
                    });
                    if let Some(prev) = prev {
                        let joint = to_rvec3(p - Vec3A::new(0.0, 0.0, 0.1));
                        let settings = SwingTwistConstraintSettings {
                            position1: joint,
                            position2: joint,
                            twist_axis1: Vec3A::Z,
                            twist_axis2: Vec3A::Z,
                            plane_axis1: Vec3A::X,
                            plane_axis2: Vec3A::X,
                            normal_half_cone_angle: 45f32.to_radians(),
                            plane_half_cone_angle: 30f32.to_radians(),
                            twist_min_angle: (-15f32).to_radians(),
                            twist_max_angle: 15f32.to_radians(),
                            ..Default::default()
                        };
                        c.w.create_constraint(&settings, prev, id).unwrap();
                    }
                    prev = Some(id);
                }
            }
        },
        5.0,
    );
}
