//! The `luna.physics` module through the App: bodies as components, the fixed step and the
//! transform sync.

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::luna_physics::body::{AllowedDofs, Body, MotionQuality};
use luna_physics_module::luna_physics::shape::SphereShape;
use luna_physics_module::{
    MotionType, PHYSICS, Physics, PhysicsBody, PhysicsLayerTable, PhysicsModule, PhysicsSettings,
    RigidBody, ShapeDesc, Velocity,
};
use luna_scene::Transform;

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

fn shape(app: &mut App, desc: ShapeDesc) -> Entity {
    desc.spawn(&mut app.registry).unwrap()
}

/// A static 20 x 1 x 20 box whose top is at y = 0.
fn ground(app: &mut App) -> Entity {
    let s = shape(
        app,
        ShapeDesc::Box {
            half_extents: [10.0, 0.5, 10.0],
        },
    );
    app.registry.spawn((
        Transform::from_translation([0.0, -0.5, 0.0]),
        RigidBody::new(s, MotionType::Static),
    ))
}

fn ball(app: &mut App, at: [f32; 3]) -> Entity {
    let s = shape(app, ShapeDesc::Sphere { radius: 0.5 });
    app.registry.spawn((
        Transform::from_translation(at),
        RigidBody::new(s, MotionType::Dynamic),
    ))
}

fn y(app: &App, e: Entity) -> f32 {
    app.registry.get::<Transform>(e).unwrap().translation[1]
}

fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

#[test]
fn a_dynamic_body_falls_onto_a_static_ground_and_comes_to_rest() {
    let mut app = app();
    ground(&mut app);
    let ball = ball(&mut app, [0.0, 3.0, 0.0]);
    run(&mut app, 10);
    assert!(y(&app, ball) < 2.9, "falling: y = {}", y(&app, ball));
    assert!(app.registry.get::<Velocity>(ball).unwrap().linear[1] < -1.0);
    run(&mut app, 170);
    assert!(
        (y(&app, ball) - 0.5).abs() < 0.03,
        "resting: y = {}",
        y(&app, ball)
    );
    assert!(app.registry.get::<PhysicsBody>(ball).unwrap().id != 0);
}

#[test]
fn a_falling_body_global_transform_follows_its_transform_in_the_same_frame() {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    let ball = ball(&mut app, [0.0, 3.0, 0.0]);
    run(&mut app, 5);
    let global = app
        .registry
        .get::<luna_scene::GlobalTransform>(ball)
        .unwrap();
    assert!(y(&app, ball) < 3.0);
    assert_eq!(
        global.translation,
        app.registry.get::<Transform>(ball).unwrap().translation
    );
}

fn stat(app: &mut App, key: &str) -> u64 {
    app.invoke("physics.stats", serde_json::json!({})).unwrap()[key]
        .as_u64()
        .unwrap()
}

#[test]
fn despawning_an_entity_or_removing_its_rigid_body_removes_the_body() {
    let mut app = app();
    ground(&mut app);
    let a = ball(&mut app, [0.0, 3.0, 0.0]);
    let b = ball(&mut app, [3.0, 3.0, 0.0]);
    app.update();
    assert_eq!(stat(&mut app, "bodies"), 3);
    app.registry.despawn(a);
    app.registry.remove::<RigidBody>(b);
    app.update();
    assert_eq!(stat(&mut app, "bodies"), 1);
    assert!(app.registry.get::<PhysicsBody>(b).is_none());
}

#[test]
fn removing_physics_body_rebuilds_the_body_from_the_changed_rigid_body() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    app.update();
    let first = app.registry.get::<PhysicsBody>(b).unwrap().id;
    app.registry.get_mut::<RigidBody>(b).unwrap().gravity_factor = 0.0;
    app.registry.get_mut::<Velocity>(b).unwrap().linear = [0.0; 3];
    app.registry.remove::<PhysicsBody>(b);
    app.update();
    let y0 = y(&app, b);
    run(&mut app, 10);
    assert_ne!(app.registry.get::<PhysicsBody>(b).unwrap().id, first);
    assert_eq!(stat(&mut app, "bodies"), 1);
    assert_eq!(y(&app, b), y0, "no gravity on the rebuilt body");
}

#[test]
fn a_velocity_set_on_the_entity_is_applied_to_the_body() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 0.0, 0.0]);
    app.registry.get_mut::<RigidBody>(b).unwrap().gravity_factor = 0.0;
    app.registry.insert(
        b,
        (Velocity {
            linear: [2.0, 0.0, 0.0],
            angular: [0.0; 3],
        },),
    );
    run(&mut app, 30);
    let x = app.registry.get::<Transform>(b).unwrap().translation[0];
    assert!((x - 1.0).abs() < 0.02, "half a second at 2 m/s: x = {x}");
    app.registry.get_mut::<Velocity>(b).unwrap().linear = [0.0, 0.0, -4.0];
    run(&mut app, 15);
    let z = app.registry.get::<Transform>(b).unwrap().translation[2];
    assert!((z + 1.0).abs() < 0.02, "a quarter second at 4 m/s: z = {z}");
}

#[test]
fn moving_a_transform_places_a_dynamic_body_there() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 0.5, 0.0]);
    app.update();
    app.registry.get_mut::<Transform>(b).unwrap().translation = [4.0, 5.0, 0.0];
    app.update();
    let t = app.registry.get::<Transform>(b).unwrap().translation;
    assert!(
        (t[0] - 4.0).abs() < 1e-4 && t[1] < 5.0 && t[1] > 4.9,
        "{t:?}"
    );
}

#[test]
fn a_moved_kinematic_body_reaches_the_new_pose_in_one_step_and_stops() {
    let mut app = app();
    let s = shape(
        &mut app,
        ShapeDesc::Box {
            half_extents: [1.0, 0.1, 1.0],
        },
    );
    let k = app.registry.spawn((
        Transform::from_translation([0.0, 1.0, 0.0]),
        RigidBody::new(s, MotionType::Kinematic),
    ));
    app.update();
    app.registry.get_mut::<Transform>(k).unwrap().translation = [0.6, 1.0, 0.0];
    app.update();
    let v = app.registry.get::<Velocity>(k).unwrap().linear;
    let x = app.registry.get::<Transform>(k).unwrap().translation[0];
    assert!((x - 0.6).abs() < 1e-4, "x = {x}");
    assert_eq!(v, [0.0; 3], "stopped after reaching the pose");
    run(&mut app, 5);
    assert!((app.registry.get::<Transform>(k).unwrap().translation[0] - 0.6).abs() < 1e-4);
}

#[test]
fn a_falling_body_whose_entity_lost_its_velocity_still_moves_its_transform() {
    let mut app = app();
    let balls: Vec<Entity> = (0..4)
        .map(|i| ball(&mut app, [3.0 * i as f32, 10.0, 0.0]))
        .collect();
    run(&mut app, 1);
    app.registry.remove::<Velocity>(balls[1]);
    run(&mut app, 10);
    for &b in &balls {
        assert!(y(&app, b) < 9.9, "falling: y = {}", y(&app, b));
    }
    assert!(app.registry.get::<Velocity>(balls[1]).is_none());
}

#[test]
fn sleeping_bodies_are_not_written_again() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 0.6, 0.0]);
    run(&mut app, 120);
    assert_eq!(stat(&mut app, "active_bodies"), 0, "the ball fell asleep");
    let id = app.registry.component_id::<Transform>().unwrap();
    let tick = app.registry.changed_tick(b, id).unwrap();
    assert_eq!(app.registry.get::<Velocity>(b).unwrap().linear, [0.0; 3]);
    run(&mut app, 5);
    assert_eq!(app.registry.changed_tick(b, id).unwrap(), tick);
}

#[test]
fn a_body_woken_among_many_sleeping_ones_is_written_and_the_others_are_not() {
    let mut app = app();
    ground(&mut app);
    let balls: Vec<Entity> = (0..8)
        .map(|i| ball(&mut app, [2.0 * i as f32 - 7.0, 0.6, 0.0]))
        .collect();
    run(&mut app, 120);
    assert_eq!(stat(&mut app, "active_bodies"), 0, "the balls fell asleep");
    let id = app.registry.component_id::<Transform>().unwrap();
    let tick = app.registry.changed_tick(balls[1], id).unwrap();
    app.registry.get_mut::<Velocity>(balls[0]).unwrap().linear = [0.0, 3.0, 0.0];
    run(&mut app, 5);
    assert!(
        y(&app, balls[0]) > 0.6,
        "thrown up: y = {}",
        y(&app, balls[0])
    );
    assert_eq!(app.registry.changed_tick(balls[1], id).unwrap(), tick);
}

#[test]
fn a_static_body_taking_the_slot_of_a_despawned_awake_body_is_not_written() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 10.0, 0.0]);
    run(&mut app, 2);
    let old = body_id(&app, b);
    app.registry.despawn(b);
    let g = ground(&mut app);
    let id = app.registry.component_id::<Transform>().unwrap();
    let tick = app.registry.changed_tick(g, id).unwrap();
    run(&mut app, 1);
    assert_eq!(body_id(&app, g) as u32, old as u32, "the slot was reused");
    assert_eq!(app.registry.changed_tick(g, id).unwrap(), tick);
}

#[test]
fn disabling_and_enabling_the_module_continues_the_simulation_exactly() {
    let scene = |app: &mut App| {
        ground(app);
        let mut bodies: Vec<Entity> = (0..5)
            .map(|i| ball(app, [0.3 * i as f32, 1.0 + 1.1 * i as f32, 0.0]))
            .collect();
        // Shapes whose inertia is not uniform, tumbling in.
        for (i, desc) in [
            ShapeDesc::Box {
                half_extents: [0.7, 0.2, 0.3],
            },
            ShapeDesc::Capsule {
                half_height: 0.4,
                radius: 0.2,
            },
        ]
        .into_iter()
        .enumerate()
        {
            let s = shape(app, desc);
            let mut t = Transform::from_translation([2.0 + i as f32, 2.0, 0.5]);
            t.rotation = [0.3, 0.1, 0.2, 0.927];
            bodies.push(app.registry.spawn((
                t,
                RigidBody::new(s, MotionType::Dynamic),
                Velocity {
                    linear: [0.0; 3],
                    angular: [1.0, 2.0, 3.0],
                },
            )));
        }
        bodies
    };
    let mut straight = app();
    let balls = scene(&mut straight);
    run(&mut straight, 60);

    let mut paused = app();
    let same = scene(&mut paused);
    run(&mut paused, 30);
    paused.disable_module("luna.physics").unwrap();
    assert!(
        luna_physics_module::physics_of(&paused.registry).is_none(),
        "the cache goes"
    );
    let single = paused.registry.find_singleton("luna.physics").unwrap();
    let blob = paused
        .registry
        .blob_id(luna_physics_module::STATE_BLOB)
        .unwrap();
    assert!(paused.registry.blob(single, blob).is_some());
    run(&mut paused, 10);
    paused.enable_module("luna.physics").unwrap();
    assert!(
        paused.registry.blob(single, blob).is_none(),
        "read back on enabling"
    );
    run(&mut paused, 30);
    for (a, b) in balls.iter().zip(&same) {
        assert_eq!(
            straight.registry.get::<Transform>(*a),
            paused.registry.get::<Transform>(*b)
        );
    }
}

#[test]
fn frame_time_runs_fixed_steps_and_a_long_frame_runs_at_most_four() {
    let mut app = app();
    let core = app.registry.singleton(luna_ecs::CORE);
    let time = |delta| luna_ecs::Time {
        delta,
        ..Default::default()
    };
    app.registry.insert(core, (time(0.05),));
    app.update();
    assert_eq!(stat(&mut app, "steps"), 3);
    app.registry.insert(core, (time(1.0),));
    app.update();
    assert_eq!(stat(&mut app, "steps"), 7);
}

#[test]
fn a_rigid_body_without_a_shape_gets_no_body() {
    let mut app = app();
    let e = app.registry.spawn((
        Transform::IDENTITY,
        RigidBody::new(None, MotionType::Dynamic),
    ));
    app.update();
    assert_eq!(app.registry.get::<PhysicsBody>(e).unwrap().id, 0);
    assert_eq!(stat(&mut app, "bodies"), 0);
}

fn body_id(app: &App, e: Entity) -> u64 {
    app.registry.get::<PhysicsBody>(e).unwrap().id
}

/// The simulated body of `e`.
fn with_body<R>(app: &App, e: Entity, f: impl FnOnce(&Body) -> R) -> R {
    let bits = body_id(app, e);
    let id = luna_physics_module::luna_physics::body::BodyId::new(bits as u32, (bits >> 32) as u32);
    f(luna_physics_module::physics_of(&app.registry)
        .unwrap()
        .world
        .body(id)
        .unwrap())
}

#[test]
fn editing_the_rigid_body_of_a_live_body_changes_that_body() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    let filter = luna_physics_module::layers::add_group_filter(&mut app.registry, 4, &[]).unwrap();
    app.update();
    let id = body_id(&app, b);
    {
        let rb = &mut *app.registry.get_mut::<RigidBody>(b).unwrap();
        rb.motion_quality = 1;
        rb.mass = 7.0;
        rb.friction = 0.9;
        rb.restitution = 0.4;
        rb.linear_damping = 0.3;
        rb.angular_damping = 0.6;
        rb.gravity_factor = 0.5;
        rb.sensor = true;
        rb.allow_sleeping = false;
        rb.allowed_dofs = (AllowedDofs::TRANSLATION_X | AllowedDofs::TRANSLATION_Y).0 as u32;
        rb.group_filter = filter;
        rb.group_id = 3;
        rb.sub_group_id = 2;
        rb.num_velocity_steps_override = 12;
        rb.num_position_steps_override = 4;
    }
    app.update();
    assert_eq!(body_id(&app, b), id, "the same body, changed in place");
    with_body(&app, b, |body| {
        let mp = body.motion_properties().unwrap();
        assert_eq!(mp.motion_quality(), MotionQuality::LinearCast);
        assert_eq!(mp.inverse_mass(), 1.0 / 7.0);
        assert_eq!((body.friction(), body.restitution()), (0.9, 0.4));
        assert_eq!((mp.linear_damping(), mp.angular_damping()), (0.3, 0.6));
        assert_eq!(mp.gravity_factor(), 0.5);
        assert!(body.is_sensor() && !body.allow_sleeping());
        assert_eq!(
            mp.allowed_dofs(),
            AllowedDofs::TRANSLATION_X | AllowedDofs::TRANSLATION_Y
        );
        let group = body.collision_group();
        assert!(group.group_filter.is_some());
        assert_eq!((group.group_id, group.sub_group_id), (3, 2));
        assert_eq!(
            (
                mp.num_velocity_steps_override(),
                mp.num_position_steps_override()
            ),
            (12, 4)
        );
    });
}

#[test]
fn a_new_shape_entity_swaps_the_shape_of_the_live_body() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 0.5, 0.0]);
    run(&mut app, 30);
    let id = body_id(&app, b);
    let big = shape(&mut app, ShapeDesc::Sphere { radius: 1.0 });
    app.registry.get_mut::<RigidBody>(b).unwrap().shape = Some(big);
    run(&mut app, 120);
    assert_eq!(body_id(&app, b), id);
    with_body(&app, b, |body| {
        let sphere = body.shape().downcast_ref::<SphereShape>().unwrap();
        assert_eq!(sphere.radius(), 1.0);
        // A sphere of radius 1 at 1000 kg/m³.
        let mass = 1.0 / body.motion_properties().unwrap().inverse_mass();
        assert!((mass - 4188.79).abs() < 1.0, "mass {mass}");
    });
    assert!(
        (y(&app, b) - 1.0).abs() < 0.03,
        "rests on its new radius: {}",
        y(&app, b)
    );
}

#[test]
fn changing_the_motion_type_lets_a_static_body_fall_and_freezes_a_dynamic_one() {
    let mut app = app();
    let s = shape(&mut app, ShapeDesc::Sphere { radius: 0.5 });
    let frozen = app.registry.spawn((
        Transform::from_translation([0.0, 10.0, 0.0]),
        RigidBody::new(s, MotionType::Static),
    ));
    let falling = ball(&mut app, [5.0, 10.0, 0.0]);
    run(&mut app, 10);
    for (e, motion) in [(frozen, MotionType::Dynamic), (falling, MotionType::Static)] {
        let rb = &mut *app.registry.get_mut::<RigidBody>(e).unwrap();
        rb.motion_type = motion as u32;
        rb.layer = RigidBody::new(None, motion).layer;
    }
    run(&mut app, 30);
    assert!(y(&app, frozen) < 9.0, "now falls: {}", y(&app, frozen));
    let y_static = y(&app, falling);
    run(&mut app, 30);
    assert_eq!(y(&app, falling), y_static, "now static");
    with_body(&app, frozen, |b| assert!(b.is_dynamic()));
    with_body(&app, falling, |b| assert!(b.is_static()));
}

#[test]
fn an_edit_the_body_cannot_take_leaves_it_as_it_was() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    app.update();
    // A moving body in the static-only layer, then no shape.
    app.registry.get_mut::<RigidBody>(b).unwrap().layer = luna_physics_module::LAYER_NON_MOVING;
    app.update();
    app.registry.get_mut::<RigidBody>(b).unwrap().shape = None;
    app.update();
    with_body(&app, b, |body| {
        assert_eq!(
            body.object_layer() as u32,
            luna_physics_module::LAYER_MOVING
        );
        assert!(body.is_dynamic());
    });
    assert!(y(&app, b) < 3.0, "still falling");
}

#[test]
fn object_layers_from_the_layer_table_on_the_singleton_decide_what_collides() {
    // 0 ground (static only), 1 moving, 2 ghosts: moving bodies that pass through the ground.
    let mut app = App::new();
    let mut table = PhysicsLayerTable {
        count: 3,
        static_only: 0b001,
        collides: [0; 32],
        broad_phase: [0; 32],
    };
    table.broad_phase[1] = 1;
    table.broad_phase[2] = 1;
    for [a, b] in [[1, 0], [1, 1], [1, 2], [2, 2]] {
        table.set_collides(a, b, true);
    }
    let single = app.registry.singleton(PHYSICS);
    app.registry.insert(single, (table,));
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    ground(&mut app);
    let solid = ball(&mut app, [0.0, 2.0, 0.0]);
    let ghost = ball(&mut app, [3.0, 2.0, 0.0]);
    app.registry.get_mut::<RigidBody>(ghost).unwrap().layer = 2;
    run(&mut app, 120);
    assert!(
        (y(&app, solid) - 0.5).abs() < 0.03,
        "rests: {}",
        y(&app, solid)
    );
    assert!(y(&app, ghost) < -5.0, "fell through: {}", y(&app, ghost));
    with_body(&app, ghost, |b| assert_eq!(b.object_layer() as u32, 2));
}

#[test]
fn a_bad_layer_table_is_replaced_by_the_default_layers() {
    let mut app = App::new();
    let single = app.registry.singleton(PHYSICS);
    let bad = PhysicsLayerTable {
        count: 0,
        ..Default::default()
    };
    app.registry.insert(single, (bad,));
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 2.0, 0.0]);
    run(&mut app, 120);
    assert!((y(&app, b) - 0.5).abs() < 0.03);
    assert_eq!(
        app.registry.get::<PhysicsLayerTable>(single),
        Some(&PhysicsLayerTable::default())
    );
}

fn translations(app: &App, entities: &[Entity]) -> Vec<[f32; 3]> {
    entities
        .iter()
        .map(|&e| app.registry.get::<Transform>(e).unwrap().translation)
        .collect()
}

#[test]
fn restoring_a_saved_state_rolls_bodies_and_entities_back_and_replays_exactly() {
    let mut app = app();
    ground(&mut app);
    let balls: Vec<Entity> = (0..4)
        .map(|i| ball(&mut app, [0.3 * i as f32, 1.0 + 1.1 * i as f32, 0.0]))
        .collect();
    run(&mut app, 20);
    let at_save = translations(&app, &balls);
    let saved = luna_physics_module::save_state(&app.registry).unwrap();
    let replay = |app: &mut App| {
        (0..40)
            .map(|_| {
                app.update();
                translations(app, &balls)
            })
            .collect::<Vec<_>>()
    };
    let first = replay(&mut app);
    assert_ne!(translations(&app, &balls), at_save);

    luna_physics_module::restore_state(&mut app.registry, &saved).unwrap();
    assert_eq!(translations(&app, &balls), at_save);
    assert_eq!(replay(&mut app), first);
}

#[test]
fn restoring_a_state_fails_when_its_bodies_are_gone() {
    let mut app = app();
    ground(&mut app);
    let b = ball(&mut app, [0.0, 2.0, 0.0]);
    run(&mut app, 2);
    let saved = luna_physics_module::save_state(&app.registry).unwrap();
    app.registry.despawn(b);
    app.update();
    assert!(luna_physics_module::restore_state(&mut app.registry, &saved).is_err());
    assert!(luna_physics_module::restore_state(&mut app.registry, &saved[..3]).is_err());
}

#[test]
fn a_body_despawned_while_disabled_is_gone_after_enabling_and_settings_survive() {
    let mut app = app();
    ground(&mut app);
    let a = ball(&mut app, [0.0, 2.0, 0.0]);
    let b = ball(&mut app, [3.0, 2.0, 0.0]);
    run(&mut app, 5);
    let single = app.registry.singleton("luna.physics");
    let s = app.registry.get_mut::<PhysicsSettings>(single).unwrap();
    (s.num_velocity_steps, s.gravity) = (17, [0.0, -3.0, 0.0]);
    app.disable_module("luna.physics").unwrap();
    app.registry.despawn(a);
    app.enable_module("luna.physics").unwrap();
    app.update();
    assert_eq!(stat(&mut app, "bodies"), 2);
    let p = luna_physics_module::physics_of(&app.registry).unwrap();
    assert_eq!(p.world.settings().num_velocity_steps, 17);
    assert_eq!(p.world.gravity().to_array(), [0.0, -3.0, 0.0]);
    drop(p);
    let y0 = y(&app, b);
    run(&mut app, 5);
    assert!(y(&app, b) < y0, "still falling");
}

#[test]
fn live_edits_keep_working_after_the_module_is_disabled_and_enabled() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    let filter = luna_physics_module::layers::add_group_filter(&mut app.registry, 4, &[]).unwrap();
    {
        let rb = &mut *app.registry.get_mut::<RigidBody>(b).unwrap();
        rb.group_filter = filter;
        rb.sub_group_id = 2;
        rb.allowed_dofs = (AllowedDofs::TRANSLATION_X | AllowedDofs::TRANSLATION_Y).0 as u32;
    }
    run(&mut app, 3);
    let id = body_id(&app, b);
    app.disable_module("luna.physics").unwrap();
    app.enable_module("luna.physics").unwrap();
    run(&mut app, 2);
    assert_eq!(body_id(&app, b), id, "restored, not rebuilt");
    with_body(&app, b, |body| {
        assert_eq!(body.collision_group().sub_group_id, 2);
        assert!(body.collision_group().group_filter.is_some());
        assert_eq!(
            body.motion_properties().unwrap().allowed_dofs(),
            AllowedDofs::TRANSLATION_X | AllowedDofs::TRANSLATION_Y
        );
    });
    app.registry.get_mut::<RigidBody>(b).unwrap().gravity_factor = 0.0;
    app.registry.get_mut::<RigidBody>(b).unwrap().friction = 0.7;
    app.update();
    assert_eq!(body_id(&app, b), id);
    with_body(&app, b, |body| {
        assert_eq!(body.motion_properties().unwrap().gravity_factor(), 0.0);
        assert_eq!(body.friction(), 0.7);
    });
}

#[test]
fn a_world_built_with_room_for_two_bodies_gives_the_third_none() {
    let mut app = App::new();
    let physics = Physics::with_capacity(PhysicsLayerTable::default(), 2).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::with_physics(physics))
        .unwrap();
    let balls: Vec<Entity> = (0..3)
        .map(|i| ball(&mut app, [3.0 * i as f32, 3.0, 0.0]))
        .collect();
    app.update();
    let ids: Vec<u64> = balls
        .iter()
        .map(|&b| app.registry.get::<PhysicsBody>(b).unwrap().id)
        .collect();
    assert!(ids[0] != 0 && ids[1] != 0, "{ids:?}");
    assert_eq!(ids[2], 0);
    app.disable_module("luna.physics").unwrap();
    app.enable_module("luna.physics").unwrap();
    let physics = luna_physics_module::physics_of(&app.registry).unwrap();
    assert_eq!(physics.world.max_bodies(), 2);
}

/// A write a game system makes during `Update`, once.
type Write = Box<dyn FnOnce(&mut luna_ecs::Registry) + Send + Sync>;

thread_local! {
    // Each test runs on its own thread, with its own App.
    static GAME_WRITE: std::cell::Cell<Option<Write>> = const { std::cell::Cell::new(None) };
}

struct WritingGame;

fn game_write(app: &mut App, f: impl FnOnce(&mut luna_ecs::Registry) + Send + Sync + 'static) {
    let _ = app;
    GAME_WRITE.set(Some(Box::new(f)));
}

impl luna_app::Module for WritingGame {
    fn manifest(&self) -> luna_app::ModuleManifest {
        luna_app::ModuleManifest::new("game.write", "0.1.0")
    }

    fn load(&mut self, ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
        ctx.add_system(luna_ecs::Stage::Update, "write", |w| {
            if let Some(f) = GAME_WRITE.take() {
                f(w);
            }
        });
        Ok(())
    }
}

#[test]
fn game_write_to_awake_body_transform_teleports() {
    let mut app = app();
    app.add_module(WritingGame).unwrap();
    let b = ball(&mut app, [0.0, 10.0, 0.0]);
    run(&mut app, 3);
    assert_eq!(stat(&mut app, "active_bodies"), 1, "falling, awake");
    game_write(&mut app, move |w| {
        w.get_mut::<Transform>(b).unwrap().translation = [5.0, 20.0, 0.0];
    });
    app.update();
    assert_eq!(
        app.registry.get::<Transform>(b).unwrap().translation,
        [5.0, 20.0, 0.0],
        "sync-out keeps the game's write"
    );
    app.update();
    let t = app.registry.get::<Transform>(b).unwrap().translation;
    assert!(
        (t[0] - 5.0).abs() < 1e-4 && t[1] < 20.0 && t[1] > 19.9,
        "placed there at sync-in, then one step: {t:?}"
    );
}

#[test]
fn game_write_to_awake_body_velocity_is_kept_and_applied() {
    let mut app = app();
    app.add_module(WritingGame).unwrap();
    let b = ball(&mut app, [0.0, 10.0, 0.0]);
    run(&mut app, 3);
    assert_eq!(stat(&mut app, "active_bodies"), 1, "falling, awake");
    let push = Velocity {
        linear: [3.0, 0.0, 0.0],
        angular: [0.0, 0.0, 1.0],
    };
    game_write(&mut app, move |w| *w.get_mut::<Velocity>(b).unwrap() = push);
    app.update();
    assert_eq!(
        *app.registry.get::<Velocity>(b).unwrap(),
        push,
        "sync-out keeps the game's write"
    );
    let x = app.registry.get::<Transform>(b).unwrap().translation[0];
    app.update();
    let v = *app.registry.get::<Velocity>(b).unwrap();
    assert!(
        (v.linear[0] - 3.0).abs() < 0.01 && v.linear[1] < 0.0 && (v.angular[2] - 1.0).abs() < 0.01,
        "set at sync-in, then one step of gravity and damping: {v:?}"
    );
    let dx = app.registry.get::<Transform>(b).unwrap().translation[0] - x;
    assert!(
        (dx - 3.0 / 60.0).abs() < 1e-4,
        "one step at 3 m/s: dx = {dx}"
    );
}

#[test]
fn a_move_the_change_log_dropped_is_still_applied() {
    let mut app = app();
    let b = ball(&mut app, [0.0, 3.0, 0.0]);
    let other = app.registry.spawn((Transform::IDENTITY,));
    app.update();
    app.registry.get_mut::<Transform>(b).unwrap().translation = [4.0, 5.0, 0.0];
    for _ in 0..10_000 {
        app.registry
            .get_mut::<Transform>(other)
            .unwrap()
            .translation[0] += 1.0;
    }
    app.update();
    let t = app.registry.get::<Transform>(b).unwrap().translation;
    assert!(
        (t[0] - 4.0).abs() < 1e-4 && t[1] < 5.0 && t[1] > 4.9,
        "{t:?}"
    );
}

#[test]
fn prefab_and_disabled_entities_have_no_body_until_the_tag_goes() {
    let mut app = app();
    run(&mut app, 1);
    let off = ball(&mut app, [0.0, 3.0, 0.0]);
    app.registry.insert(off, (luna_ecs::Disabled {},));
    let prefab = ball(&mut app, [2.0, 3.0, 0.0]);
    app.registry.insert(prefab, (luna_ecs::Prefab {},));
    run(&mut app, 10);
    assert!(app.registry.get::<PhysicsBody>(off).is_none());
    assert!(app.registry.get::<PhysicsBody>(prefab).is_none());
    assert_eq!((y(&app, off), y(&app, prefab)), (3.0, 3.0));

    app.registry.remove::<luna_ecs::Disabled>(off);
    run(&mut app, 10);
    assert!(
        y(&app, off) < 2.9,
        "falls once enabled: y = {}",
        y(&app, off)
    );

    app.registry.insert(off, (luna_ecs::Disabled {},));
    run(&mut app, 1);
    assert!(app.registry.get::<PhysicsBody>(off).is_none());
    let held = y(&app, off);
    run(&mut app, 10);
    assert_eq!(y(&app, off), held, "a disabled entity's body is gone");
}
