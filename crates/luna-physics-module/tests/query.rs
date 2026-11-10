//! `luna.physics.query.v1`: casts, overlaps, contacts and body state from any chunk, and
//! forces, torques and impulses from exclusive code.

use luna_app::reflect::describe;
use luna_app::{Api, App};
use luna_ecs::{Component, Entity};
use luna_physics_module::query::{
    BodyPush, BodyRef, Contacts, IGNORE_SENSORS, Overlaps, PointQuery, QUERY, QueryHit, RayQuery,
    ShapeQuery, query_api,
};
use luna_physics_module::{
    BodyInfo, MotionType, PhysicsModule, RigidBody, ShapeDesc, Velocity, spawn_body, sync_in,
};
use luna_scene::Transform;
use serde_json::Value;

const NOT_FOUND: i32 = luna_abi::status::NOT_FOUND;
const INVALID: i32 = luna_abi::status::INVALID;
const WRONG_PHASE: i32 = luna_abi::status::WRONG_PHASE;

fn app() -> (App, Api) {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    let api = app.api(QUERY).unwrap();
    (app, api)
}

fn body(app: &mut App, shape: ShapeDesc, motion: MotionType, at: [f32; 3]) -> Entity {
    body_with(app, shape, RigidBody::new(None, motion), at)
}

fn body_with(app: &mut App, shape: ShapeDesc, rb: RigidBody, at: [f32; 3]) -> Entity {
    let t = Transform::from_translation(at);
    let e = spawn_body(&mut app.registry, shape, rb, t, Velocity::default()).unwrap();
    sync_in(&mut app.registry);
    e
}

/// A static ground box with its top at y = 0.
fn ground(app: &mut App) -> Entity {
    let shape = ShapeDesc::Box {
        half_extents: [20.0, 0.5, 20.0],
    };
    body(app, shape, MotionType::Static, [0.0, -0.5, 0.0])
}

fn sphere(r: f32) -> ShapeDesc {
    ShapeDesc::Sphere { radius: r }
}

fn down(from: [f32; 3]) -> RayQuery {
    RayQuery {
        origin: from,
        direction: [0.0, -1.0, 0.0],
        max_distance: 100.0,
        ..Default::default()
    }
}

/// `T`'s layout as a table describes it: hints say what values mean, not where bytes are.
fn layout<T: Component>() -> Value {
    let mut v = describe(&T::descriptor());
    let o = v.as_object_mut().unwrap();
    o.remove("default");
    o.remove("flags");
    for f in o["fields"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("hint");
    }
    v
}

#[test]
fn the_table_describes_the_entries_rust_calls() {
    let desc = luna_app::ApiDesc::parse(include_str!("../api/luna.physics.query.v1.luna"));
    let table: Value = desc.unwrap().description().clone();
    let f = &table["functions"];
    let shape = layout::<ShapeQuery>();
    let push = layout::<BodyPush>();
    let expected = [
        (
            "raycast",
            "chunk",
            layout::<RayQuery>(),
            layout::<QueryHit>(),
        ),
        ("shape_cast", "chunk", shape.clone(), layout::<QueryHit>()),
        (
            "overlap_point",
            "chunk",
            layout::<PointQuery>(),
            layout::<Overlaps>(),
        ),
        ("overlap_shape", "chunk", shape, layout::<Overlaps>()),
        (
            "contacts_of",
            "chunk",
            layout::<BodyRef>(),
            layout::<Contacts>(),
        ),
        (
            "get_body",
            "chunk",
            layout::<BodyRef>(),
            layout::<BodyInfo>(),
        ),
        ("add_force", "exclusive", push.clone(), layout::<Velocity>()),
        (
            "add_torque",
            "exclusive",
            push.clone(),
            layout::<Velocity>(),
        ),
        ("apply_impulse", "exclusive", push, layout::<Velocity>()),
    ];
    assert_eq!(f.as_array().unwrap().len(), expected.len());
    for (i, (name, thread, input, output)) in expected.into_iter().enumerate() {
        assert_eq!(f[i]["name"], name);
        assert_eq!(f[i]["thread"], thread, "{name}");
        assert_eq!(f[i]["input"], input, "{name} input");
        assert_eq!(f[i]["output"], output, "{name} output");
    }
}

#[test]
fn raycast_reports_the_first_hit_and_honours_layers_and_sensors() {
    let (mut app, api) = app();
    let g = ground(&mut app);
    let mut sensor = RigidBody::new(None, MotionType::Static);
    sensor.sensor = true;
    let s = body_with(&mut app, sphere(1.0), sensor, [0.0, 5.0, 0.0]);
    let w = &app.registry;

    let hit = query_api::raycast(&api, w, &down([0.0, 10.0, 0.0])).unwrap();
    assert_eq!(hit.entity, Some(s), "sensors are hit by default");
    assert!((hit.distance - 4.0).abs() < 1e-3);
    assert!((hit.fraction - 0.04).abs() < 1e-5);

    let past_sensors = RayQuery {
        flags: IGNORE_SENSORS,
        ..down([0.0, 10.0, 0.0])
    };
    let hit = query_api::raycast(&api, w, &past_sensors).unwrap();
    assert_eq!(hit.entity, Some(g));
    assert!((hit.distance - 10.0).abs() < 1e-3);
    assert!((hit.point[1]).abs() < 1e-3);
    assert!((hit.normal[1] - 1.0).abs() < 1e-3);

    // The ground is on layer 0 and the sensor sphere, being static, too: only layer 1 misses both.
    let moving_only = RayQuery {
        layers: 1 << 1,
        ..down([0.0, 10.0, 0.0])
    };
    let miss = query_api::raycast(&api, w, &moving_only).unwrap();
    assert_eq!(miss, QueryHit::default());
    let up = RayQuery {
        direction: [0.0, 1.0, 0.0],
        ..down([3.0, 10.0, 0.0])
    };
    assert_eq!(query_api::raycast(&api, w, &up).unwrap().entity, None);
    let zero = RayQuery {
        direction: [0.0; 3],
        ..down([0.0, 10.0, 0.0])
    };
    assert_eq!(query_api::raycast(&api, w, &zero), Err(INVALID));
}

#[test]
fn shape_cast_sweeps_a_shape_entity_or_a_primitive() {
    let (mut app, api) = app();
    let g = ground(&mut app);
    let ball = sphere(0.25).spawn(&mut app.registry).unwrap();
    let cast = ShapeQuery {
        shape: Some(ball),
        position: [0.0, 10.0, 0.0],
        direction: [0.0, -20.0, 0.0],
        ..Default::default()
    };
    let hit = query_api::shape_cast(&api, &app.registry, &cast).unwrap();
    assert_eq!(hit.entity, Some(g));
    // The ball's bottom touches the ground top after 9.75 m of 20.
    assert!((hit.fraction - 9.75 / 20.0).abs() < 1e-3, "{hit:?}");
    let primitive = ShapeQuery {
        shape: None,
        kind: 1,
        size: [0.25, 0.0, 0.0],
        ..cast
    };
    let same = query_api::shape_cast(&api, &app.registry, &primitive).unwrap();
    assert!((same.fraction - hit.fraction).abs() < 1e-5);
    let not_a_shape = ShapeQuery {
        shape: Some(g),
        ..cast
    };
    assert_eq!(
        query_api::shape_cast(&api, &app.registry, &not_a_shape),
        Err(NOT_FOUND)
    );
}

#[test]
fn overlaps_list_entities_in_id_order_and_honour_the_filter() {
    let (mut app, api) = app();
    let g = ground(&mut app);
    let b = body(&mut app, sphere(0.5), MotionType::Dynamic, [3.0, 2.0, 0.0]);
    let w = &app.registry;
    let at = PointQuery {
        point: [3.0, 2.2, 0.0],
        ..Default::default()
    };
    let o = query_api::overlap_point(&api, w, &at).unwrap();
    assert_eq!((o.total, o.count, o.entities[0]), (1, 1, Some(b)));
    let in_box = ShapeQuery {
        kind: 0,
        size: [4.0, 3.0, 1.0],
        position: [0.0, 1.0, 0.0],
        ..Default::default()
    };
    let o = query_api::overlap_shape(&api, w, &in_box).unwrap();
    let mut both = [g, b];
    both.sort_by_key(|e| e.to_bits());
    assert_eq!((o.total, o.count), (2, 2));
    assert_eq!(o.entities[..2], [Some(both[0]), Some(both[1])]);
    let statics_only = ShapeQuery {
        layers: 1 << 0,
        ..in_box
    };
    let o = query_api::overlap_shape(&api, w, &statics_only).unwrap();
    assert_eq!((o.total, o.entities[0]), (1, Some(g)));
}

#[test]
fn overlaps_report_the_total_beyond_what_they_hold() {
    let (mut app, api) = app();
    for i in 0..20 {
        body(
            &mut app,
            sphere(0.4),
            MotionType::Static,
            [i as f32, 0.0, 0.0],
        );
    }
    let all = ShapeQuery {
        kind: 0,
        size: [30.0, 1.0, 1.0],
        ..Default::default()
    };
    let o = query_api::overlap_shape(&api, &app.registry, &all).unwrap();
    assert_eq!((o.total, o.count), (20, 16));
    let ids: Vec<u64> = o.entities.iter().map(|e| e.unwrap().to_bits()).collect();
    assert!(ids.is_sorted());
}

#[test]
fn contacts_of_a_resting_ball_name_the_ground_with_its_weight() {
    let (mut app, api) = app();
    let g = ground(&mut app);
    let mut rb = RigidBody::new(None, MotionType::Dynamic);
    rb.mass = 10.0;
    rb.allow_sleeping = false;
    let b = body_with(&mut app, sphere(0.5), rb, [0.0, 0.5, 0.0]);
    for _ in 0..30 {
        app.update();
    }
    let c = query_api::contacts_of(&api, &app.registry, &BodyRef { entity: Some(b) }).unwrap();
    assert_eq!((c.total, c.count, c.other[0]), (1, 1, Some(g)));
    assert!((c.normal[0][1] - 1.0).abs() < 1e-3, "{c:?}");
    assert!(c.point[0][1].abs() < 0.05, "{c:?}");
    // The ground holds 10 kg up against gravity for one 1/60 s step.
    assert!((c.impulse[0] - 10.0 * 9.81 / 60.0).abs() < 0.2, "{c:?}");
    let on_ground = query_api::contacts_of(&api, &app.registry, &BodyRef { entity: Some(g) });
    assert_eq!(on_ground.unwrap().total, 0, "a static body is never awake");
    assert_eq!(
        query_api::contacts_of(&api, &app.registry, &BodyRef { entity: None }),
        Err(NOT_FOUND)
    );
}

#[test]
fn get_body_reports_the_live_body() {
    let (mut app, api) = app();
    let b = body(&mut app, sphere(0.5), MotionType::Dynamic, [1.0, 2.0, 3.0]);
    let info = query_api::get_body(&api, &app.registry, &BodyRef { entity: Some(b) }).unwrap();
    assert_eq!(info.motion_type, MotionType::Dynamic as u32);
    assert_eq!(info.position, [1.0, 2.0, 3.0]);
    assert_eq!(info.active, 1);
    assert!((info.mass - 523.6).abs() < 0.1);
    let shape = app.registry.get::<RigidBody>(b).unwrap().shape;
    assert_eq!(info.shape, shape);
    assert_eq!(
        query_api::get_body(&api, &app.registry, &BodyRef { entity: shape }),
        Err(NOT_FOUND)
    );
}

#[test]
fn forces_torques_and_impulses_push_dynamic_bodies() {
    let (mut app, api) = app();
    luna_physics_module::physics_of_mut(&app.registry)
        .unwrap()
        .registry
        .set_gravity(Default::default());
    let mut rb = RigidBody::new(None, MotionType::Dynamic);
    rb.mass = 1.0;
    (rb.linear_damping, rb.angular_damping) = (0.0, 0.0);
    let a = body_with(&mut app, sphere(0.5), rb, [0.0, 0.0, 0.0]);
    let push = |vector| BodyPush {
        entity: Some(a),
        vector,
        ..Default::default()
    };
    let v = query_api::apply_impulse(&api, &mut app.registry, &push([2.0, 0.0, 0.0])).unwrap();
    assert!((v.linear[0] - 2.0).abs() < 1e-4);
    assert_eq!(app.registry.get::<Velocity>(a).unwrap().linear, v.linear);
    // 60 N on 1 kg for one 1/60 s step adds 1 m/s.
    query_api::add_force(&api, &mut app.registry, &push([0.0, 60.0, 0.0])).unwrap();
    query_api::add_torque(&api, &mut app.registry, &push([0.0, 0.0, 6.0])).unwrap();
    luna_physics_module::physics_of_mut(&app.registry)
        .unwrap()
        .run_step(1.0 / 60.0, 1);
    let info = query_api::get_body(&api, &app.registry, &BodyRef { entity: Some(a) }).unwrap();
    assert!((info.linear_velocity[1] - 1.0).abs() < 1e-3, "{info:?}");
    assert!(info.angular_velocity[2] > 0.1, "{info:?}");

    let wall = ground(&mut app);
    let p = BodyPush {
        entity: Some(wall),
        ..push([1.0, 0.0, 0.0])
    };
    assert_eq!(
        query_api::apply_impulse(&api, &mut app.registry, &p),
        Err(INVALID)
    );
    assert_eq!(
        query_api::add_force(&api, &app.registry, &push([1.0, 0.0, 0.0])),
        Err(WRONG_PHASE),
        "pushes need exclusive code"
    );
}

#[test]
fn chunk_entries_answer_from_many_threads_at_once() {
    use rayon::prelude::*;
    let (mut app, api) = app();
    let g = ground(&mut app);
    let w = &app.registry;
    let hits: Vec<Option<Entity>> = (0..256)
        .into_par_iter()
        .map(|i| {
            let from = [(i % 16) as f32, 5.0, (i / 16) as f32];
            query_api::raycast(&api, w, &down(from)).unwrap().entity
        })
        .collect();
    assert!(hits.iter().all(|&h| h == Some(g)));
}
