//! What the transform sync of `luna.physics` costs at 10k and 100k bodies: sync-in, one fixed
//! step and sync-out, timed one by one, next to the dense column passes the same data needs.
//! Gates: with 100k bodies asleep and nothing changed, sync-in takes under 0.5 ms; with 100k
//! bodies awake, sync-out takes at most 1.5 times the "3 lookups/body" floor of the same run.
//! Creating 10k bodies one call at a time, then the sync-in that makes them, takes at most 20 ms
//! (median of 5 apps), through `spawn_body` (what C `luna_physics_create_body` does) and through
//! `physics.body.create`, JSON included.
//!
//! Run with `cargo test --release -p luna-physics-module --test sync_cost -- --ignored --nocapture`.

#![allow(clippy::disallowed_methods, reason = "a timing gate reads the clock")]

use std::time::Instant;

use luna_app::App;
use luna_ecs::{Entity, World};
use luna_physics_module::luna_physics::body::BodyId;
use luna_physics_module::luna_physics::math::to_vec3a;
use luna_physics_module::{
    MotionType, Physics, PhysicsBody, PhysicsLayerTable, PhysicsModule, RigidBody, ShapeDesc,
    Velocity, sync_in, sync_out,
};
use luna_scene::Transform;
use serde_json::json;

const FRAMES: usize = 20;

/// `n` dynamic spheres on a grid 2 m apart, high in the air: they fall without touching, so the
/// step does no contact work and every frame costs the same.
fn scene(n: u32) -> App {
    let mut app = App::new();
    let physics = Physics::with_capacity(PhysicsLayerTable::default(), n).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::with_physics(physics))
        .unwrap();
    let shape = ShapeDesc::Sphere { radius: 0.5 }
        .spawn(&mut app.world)
        .unwrap();
    let side = (n as f32).sqrt().ceil() as u32;
    for i in 0..n {
        let at = [2.0 * (i % side) as f32, 1000.0, 2.0 * (i / side) as f32];
        app.world.spawn((
            Transform::from_translation(at),
            RigidBody::new(shape, MotionType::Dynamic),
        ));
    }
    app
}

fn ms(f: impl FnOnce()) -> f64 {
    let start = Instant::now();
    f();
    start.elapsed().as_secs_f64() * 1000.0
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Reads the three columns sync-in compares, row by row.
fn dense_read(world: &mut World) -> usize {
    let mut seen = 0;
    world
        .query::<(&PhysicsBody, &Transform, &Velocity)>()
        .for_each(world, |(pb, t, v)| {
            seen += (pb.id != 0) as usize;
            std::hint::black_box((t, v));
        });
    seen
}

/// Writes every body's pose and velocity into its row, reaching the body through the id in
/// `PhysicsBody` (no entity lookups).
fn dense_write(world: &mut World) {
    let physics = luna_physics_module::physics_of(world).unwrap();
    world
        .query::<(&PhysicsBody, &mut Transform, &mut Velocity)>()
        .for_each(world, |(pb, mut t, mut v)| {
            let body = physics
                .world
                .body(BodyId::new(pb.id as u32, (pb.id >> 32) as u32))
                .unwrap();
            t.translation = to_vec3a(body.position()).to_array();
            t.rotation = body.rotation().to_array();
            v.linear = body.linear_velocity().to_array();
            v.angular = body.angular_velocity().to_array();
        });
}

/// The entity lookups sync-out makes per body (`PhysicsBody`, then `Transform` and `Velocity`
/// for writing), without touching the bodies.
fn entity_lookups(world: &mut World, entities: &[Entity]) {
    for &e in entities {
        std::hint::black_box(world.get::<PhysicsBody>(e));
        std::hint::black_box(world.get_mut::<Transform>(e).map(|t| t.translation));
        std::hint::black_box(world.get_mut::<Velocity>(e).map(|v| v.linear));
    }
}

/// Median milliseconds of sync-in, sync-out and the "3 lookups/body" floor with `n` bodies, all
/// asleep or all awake.
fn measure(n: u32, asleep: bool) -> (f64, f64, f64) {
    let mut app = scene(n);
    let world = &mut app.world;
    let create = ms(|| sync_in(world));
    let mut physics = luna_physics_module::physics_of_mut(world).unwrap();
    assert_eq!(physics.stats().bodies, n);
    if asleep {
        let ids = physics.world.active_bodies().to_vec();
        physics.world.deactivate_bodies(&ids);
    }
    drop(physics);
    let (mut sin, mut step, mut sout) = (Vec::new(), Vec::new(), Vec::new());
    for frame in 0..FRAMES + 3 {
        let t_in = ms(|| sync_in(world));
        let t_step = ms(|| {
            luna_physics_module::physics_of_mut(world)
                .unwrap()
                .run_step(1.0 / 60.0, 1)
        });
        let t_out = ms(|| sync_out(world));
        if frame >= 3 {
            sin.push(t_in);
            step.push(t_step);
            sout.push(t_out);
        }
    }
    let awake = luna_physics_module::physics_of(world)
        .unwrap()
        .stats()
        .active_bodies;
    assert_eq!(awake, if asleep { 0 } else { n });
    // The reference passes write every row, so they run after the frames: their writes would be
    // changes for sync-in to look at.
    let mut entities = Vec::new();
    world
        .query::<(Entity, &PhysicsBody)>()
        .for_each(world, |(e, _)| entities.push(e));
    let (mut read, mut write, mut lookups) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..FRAMES {
        let mut seen = 0;
        read.push(ms(|| seen = dense_read(world)));
        assert_eq!(seen, n as usize);
        write.push(ms(|| dense_write(world)));
        lookups.push(ms(|| entity_lookups(world, &entities)));
    }
    let (sync_in_ms, sync_out_ms, floor_ms) = (median(sin), median(sout), median(lookups));
    println!(
        "{n:>6} {:>6} {:>2} thr | create {create:8.2} | sync-in {sync_in_ms:7.3} | step {:7.3} | sync-out {:7.3} | dense read {:6.3} | dense write {:6.3} | 3 lookups/body {:6.3}",
        if asleep { "asleep" } else { "awake" },
        rayon::current_num_threads(),
        median(step),
        sync_out_ms,
        median(read),
        median(write),
        floor_ms,
    );
    (sync_in_ms, sync_out_ms, floor_ms)
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn sync_cost_at_10k_and_100k_bodies() {
    println!("median ms per frame over {FRAMES} frames (create: the first sync-in, once)");
    for threads in [1, rayon::current_num_threads()] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        pool.install(|| {
            for n in [10_000, 100_000] {
                let (_, sync_out, floor) = measure(n, false);
                let (asleep, ..) = measure(n, true);
                if n == 100_000 {
                    assert!(
                        asleep < 0.5,
                        "sync-in of 100k sleeping bodies took {asleep:.3} ms (gate 0.5 ms)"
                    );
                    assert!(
                        sync_out <= 1.5 * floor,
                        "sync-out of 100k awake bodies took {sync_out:.3} ms (gate 1.5 x {floor:.3} ms)"
                    );
                }
            }
        });
    }
}

/// A running app with room for `n` bodies: sync-in has run once and follows the change logs.
fn empty(n: u32) -> App {
    let mut app = App::new();
    let physics = Physics::with_capacity(PhysicsLayerTable::default(), n).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::with_physics(physics))
        .unwrap();
    sync_in(&mut app.world);
    app
}

/// Median milliseconds of `create(app, i)` for `n` bodies one at a time plus the sync-in that
/// makes them, over 5 fresh apps.
fn creation(n: u32, create: impl Fn(&mut App, [f32; 3])) -> f64 {
    let side = (n as f32).sqrt().ceil() as u32;
    let runs = (0..5)
        .map(|_| {
            let mut app = empty(n);
            let t = ms(|| {
                for i in 0..n {
                    create(
                        &mut app,
                        [2.0 * (i % side) as f32, 1000.0, 2.0 * (i / side) as f32],
                    );
                }
                sync_in(&mut app.world);
            });
            assert_eq!(
                luna_physics_module::physics_of(&app.world)
                    .unwrap()
                    .stats()
                    .bodies,
                n
            );
            t
        })
        .collect();
    median(runs)
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn creating_10k_bodies_one_call_at_a_time_is_linear() {
    let n = 10_000;
    let sphere = ShapeDesc::Sphere { radius: 0.5 };
    let spawned = creation(n, |app, at| {
        let rb = RigidBody::new(None, MotionType::Dynamic);
        let t = Transform::from_translation(at);
        luna_physics_module::spawn_body(&mut app.world, sphere, rb, t, Velocity::default())
            .unwrap();
    });
    let invoked = creation(n, |app, at| {
        let args = json!({"shape": {"kind": "sphere", "radius": 0.5}, "position": at});
        app.invoke("physics.body.create", args).unwrap();
    });
    println!(
        "{n} bodies one call at a time, with the sync-in: spawn_body {spawned:.2} ms, physics.body.create {invoked:.2} ms"
    );
    for (how, t) in [("spawn_body", spawned), ("physics.body.create", invoked)] {
        assert!(
            t <= 20.0,
            "creating {n} bodies one {how} call at a time took {t:.2} ms (gate 20 ms)"
        );
    }
}
