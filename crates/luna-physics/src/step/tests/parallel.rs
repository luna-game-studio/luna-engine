//! The step on many threads: same results as on one, and how it scales.

use std::hash::{Hash, Hasher};
use std::time::Instant;

use super::*;

const CHAIN_LINKS: usize = 150;

/// Floor, a few box pyramids, a rain of boxes and spheres (some linear cast), a sensor, a long
/// jointed chain over every pyramid and a car: large islands that get split (with constraints
/// and contacts), many small ones, sleeping and waking. `size` scales the scene. When
/// `swinging` the chain starts horizontal and the car drives over a plank, otherwise the chain
/// hangs straight down and the car rests.
pub(crate) fn busy_scene(size: u32, swinging: bool) -> (Ctx, Vec<BodyId>) {
    let side = 1 + size;
    let (bp, obj_vs_bp, pairs) = test_layer_setup();
    let max_bodies = 2 + side * side * (72 + CHAIN_LINKS as u32);
    let mut w = PhysicsWorld::new(max_bodies, bp, obj_vs_bp, pairs);
    w.set_contact_limits(8 * max_bodies, 8 * max_bodies);
    let mut c = Ctx {
        w,
        dt: 1.0 / 60.0,
        steps: 1,
    };
    let mut ids = vec![c.create_floor()];
    let mut sensor = BodyCreationSettings::new(
        Arc::new(BoxShape::new(Vec3A::new(4.0, 1.0, 4.0), 0.05)),
        RVec3::new(0.0, 1.0, 0.0),
        Quat::IDENTITY,
        MotionType::Static,
        layers::SENSOR,
    );
    sensor.is_sensor = true;
    ids.push(c.create_body(&sensor, Activation::DontActivate));
    for px in 0..side {
        for pz in 0..side {
            let center = Vec3A::new(12.0 * px as f32, 0.0, 12.0 * pz as f32);
            for layer in 0..5u32 {
                let n = 5 - layer;
                let offset = -0.5 * (n as f32 - 1.0);
                for x in 0..n {
                    for z in 0..n {
                        let p = center
                            + Vec3A::new(offset + x as f32, 0.5 + layer as f32, offset + z as f32);
                        ids.push(c.create_box(
                            p,
                            Quat::IDENTITY,
                            MotionType::Dynamic,
                            layers::MOVING,
                            Vec3A::splat(0.5),
                        ));
                    }
                }
            }
            // Debris falling on and around the pyramid.
            for i in 0..12u32 {
                let a = i as f32 * 0.7;
                let p = center + Vec3A::new(3.0 * a.cos(), 8.0 + 1.5 * i as f32, 3.0 * a.sin());
                let shape: ShapeRef = if i % 2 == 0 {
                    Arc::new(SphereShape::new(0.3))
                } else {
                    Arc::new(BoxShape::new(Vec3A::splat(0.25), 0.05))
                };
                let fast = i % 3 == 0;
                let id = c.create_shape_body(
                    shape,
                    p,
                    Quat::from_axis_angle(glam::Vec3::new(1.0, 1.0, 0.0).normalize(), a),
                    MotionType::Dynamic,
                    if fast {
                        MotionQuality::LinearCast
                    } else {
                        MotionQuality::Discrete
                    },
                    layers::MOVING,
                    Activation::Activate,
                );
                if fast {
                    c.body_mut(id)
                        .set_linear_velocity(Vec3A::new(0.0, -60.0, 0.0));
                }
                ids.push(id);
            }
            let (start, direction) = if swinging {
                (Vec3A::new(-6.0, 12.0, 0.0), Vec3A::X)
            } else {
                (Vec3A::new(-6.0, 30.0, -6.0), -Vec3A::Y)
            };
            ids.extend(hanging_chain(
                &mut c,
                center + start,
                direction,
                CHAIN_LINKS,
            ));
            let car = crate::vehicle::tests::CarSettings {
                position: to_rvec3(center + Vec3A::new(6.0, 2.0, -7.0)),
                ..Default::default()
            };
            let (vehicle, car) = crate::vehicle::tests::add_car(&mut c, &car);
            ids.push(car);
            if swinging {
                // Drives over a loose plank.
                crate::vehicle::tests::controller(&mut c, vehicle)
                    .set_driver_input(1.0, 0.0, 0.0, 0.0);
                ids.push(c.create_box(
                    center + Vec3A::new(6.0, 0.1, -4.5),
                    Quat::IDENTITY,
                    MotionType::Dynamic,
                    layers::MOVING,
                    Vec3A::new(1.5, 0.1, 0.5),
                ));
            }
        }
    }
    (c, ids)
}

/// A chain of `n` small spheres from the world at `start` along `direction`, joined by every kind
/// of two-body joint in turn, with mixed priorities.
fn hanging_chain(c: &mut Ctx, start: Vec3A, direction: Vec3A, n: usize) -> Vec<BodyId> {
    use crate::constraints::{
        DistanceConstraintSettings, FixedConstraintSettings, HingeConstraintSettings,
        PointConstraintSettings, SwingTwistConstraintSettings, TwoBodyConstraintSettings,
    };
    let spacing = 0.15;
    let mut prev = BodyId::INVALID;
    let mut links = Vec::with_capacity(n);
    for i in 0..n {
        let p = start + spacing * (i as f32 + 0.5) * direction;
        let link = c.create_sphere(p, 0.05, MotionType::Dynamic, layers::MOVING);
        let joint = to_rvec3(p - 0.5 * spacing * direction);
        let settings: Box<dyn TwoBodyConstraintSettings> = match i % 5 {
            0 => Box::new(PointConstraintSettings {
                point1: joint,
                point2: joint,
                ..Default::default()
            }),
            1 => Box::new(HingeConstraintSettings {
                point1: joint,
                point2: joint,
                ..Default::default()
            }),
            2 => Box::new(SwingTwistConstraintSettings {
                position1: joint,
                position2: joint,
                normal_half_cone_angle: 0.3,
                plane_half_cone_angle: 0.6,
                twist_min_angle: -0.2,
                twist_max_angle: 0.2,
                ..Default::default()
            }),
            3 => Box::new(DistanceConstraintSettings {
                point1: joint - to_rvec3(0.02 * direction),
                point2: joint + to_rvec3(0.02 * direction),
                ..Default::default()
            }),
            _ => Box::new(FixedConstraintSettings {
                auto_detect_point: true,
                ..Default::default()
            }),
        };
        let id =
            c.w.create_constraint(settings.as_ref(), prev, link)
                .unwrap();
        c.w.constraint_mut(id)
            .unwrap()
            .set_constraint_priority((i % 3) as u32);
        links.push(link);
        prev = link;
    }
    links
}

/// Bit exact hash of the state of every body.
pub(crate) fn hash_bodies(c: &Ctx, ids: &[BodyId]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for &id in ids {
        let b = c.body(id);
        let p = b.position();
        let q = b.rotation();
        p.to_array().map(|v| v.to_bits()).hash(&mut h);
        q.to_array().map(f32::to_bits).hash(&mut h);
        if !b.is_static() {
            b.linear_velocity()
                .to_array()
                .map(f32::to_bits)
                .hash(&mut h);
            b.angular_velocity()
                .to_array()
                .map(f32::to_bits)
                .hash(&mut h);
            b.is_active().hash(&mut h);
        }
    }
    h.finish()
}

pub(crate) fn pool(threads: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
}

fn frame_hashes(threads: usize, frames: u32) -> Vec<u64> {
    pool(threads).install(|| {
        let (mut c, ids) = busy_scene(1, true);
        let (mut saw_large_island, mut saw_large_jointed_island) = (false, false);
        let hashes = (0..frames)
            .map(|_| {
                assert!(c.simulate_single_step().is_empty());
                for i in &c.w.buffers.islands.islands {
                    let large = i.constraints.len() + i.contacts.len()
                        >= crate::island::LARGE_ISLAND_THRESHOLD;
                    saw_large_island |= large && !i.contacts.is_empty();
                    saw_large_jointed_island |= large && !i.constraints.is_empty();
                }
                hash_bodies(&c, &ids)
            })
            .collect();
        // The scene covers split islands and sleeping.
        assert!(saw_large_island && saw_large_jointed_island);
        assert!(
            ids.iter()
                .any(|&id| !c.body(id).is_static() && !c.w.is_active(id))
        );
        hashes
    })
}

#[test]
fn the_step_gives_bit_identical_results_on_one_and_on_eight_threads() {
    let frames = 240;
    let one = frame_hashes(1, frames);
    let eight = frame_hashes(8, frames);
    let first_difference = one.iter().zip(&eight).position(|(a, b)| a != b);
    assert_eq!(first_difference, None, "frames differ from this one on");
}

#[test]
fn a_settled_scene_on_eight_threads_steps_without_growing_any_buffer() {
    pool(8).install(|| {
        let (mut c, _) = busy_scene(0, false);
        let mut settings = *c.w.settings();
        // Awake, so the later steps do the same work as the warm-up ones.
        settings.allow_sleeping = false;
        c.w.set_settings(settings);
        c.simulate(3.0);
        let capacities = |c: &Ctx| (c.w.buffers.capacities(), c.w.contacts.capacities());
        let before = capacities(&c);
        c.simulate(1.0);
        assert_eq!(capacities(&c), before);
    });
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn step_time_by_thread_count() {
    let frames = 300;
    for threads in [1, 2, 4, 8, 16] {
        pool(threads).install(|| {
            let (mut c, _) = busy_scene(5, true);
            let mut settings = *c.w.settings();
            // Everything stays awake, so every frame does the same work.
            settings.allow_sleeping = false;
            c.w.set_settings(settings);
            // Warm up past the first impacts.
            for _ in 0..30 {
                c.simulate_single_step();
            }
            let start = Instant::now();
            for _ in 0..frames {
                c.simulate_single_step();
            }
            let ms = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
            println!(
                "{threads:2} threads: {ms:7.3} ms/step ({} active bodies)",
                c.w.bodies().active_bodies().len()
            );
        });
    }
}
