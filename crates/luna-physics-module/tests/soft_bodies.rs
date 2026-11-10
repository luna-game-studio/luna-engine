//! Soft bodies: `physics.soft.create` (cloth, rope, pressurized sphere, cube and mesh) and soft
//! bodies spawned from their components.

mod common;

use common::{entity, ground};
use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::PhysicsModule;
use luna_physics_module::luna_physics::soft_body::SoftBodySharedSettings;
use luna_physics_module::soft::{
    SOFT_PINS_BLOB, SOFT_SETTINGS_BLOB, SoftBody, SoftBodyState, VERTICES_BLOB,
    pin_soft_body_vertices, soft_body_info,
};
use luna_scene::Transform;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    ground(&mut app);
    app
}

fn invoke(app: &mut App, id: &str, args: Value) -> Value {
    app.invoke(id, args)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn run(app: &mut App, frames: u32) {
    for _ in 0..frames {
        app.update();
    }
}

fn soft(app: &mut App, args: Value) -> u64 {
    invoke(app, "physics.soft.create", args)["entity"]
        .as_u64()
        .unwrap()
}

fn get(app: &mut App, e: u64) -> Value {
    soft_body_info(&app.registry, entity(e), true).unwrap()
}

/// The first entity a ray from `origin` along `direction` hits.
fn ray(app: &mut App, origin: [f32; 3], direction: [f32; 3]) -> Option<u64> {
    luna_physics_module::sync_in(&mut app.registry);
    let p = luna_physics_module::physics_of(&app.registry).unwrap();
    let hit = p.raycast(origin.into(), direction.into(), 1000.0, Default::default());
    hit.map(|h| h.entity.to_bits())
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

#[test]
fn a_cloth_pinned_at_its_corners_sags_and_unpinned_falls_to_the_ground() {
    let mut app = app();
    let cloth = soft(
        &mut app,
        json!({"preset": "cloth", "position": [0.0, 3.0, 0.0], "size_x": 10, "spacing": 0.2}),
    );
    let s = get(&mut app, cloth);
    assert_eq!(s["vertices"], 100);
    assert_eq!(s["faces"], 162);
    assert_eq!(s["pinned"], 4);
    run(&mut app, 120);
    let s = get(&mut app, cloth);
    let corner = &s["positions"][0];
    assert!(
        (f(&corner[1]) - 3.0).abs() < 1.0e-4,
        "a pinned corner moved: {corner}"
    );
    assert!(f(&s["lowest"]) < 2.9, "does not sag: {}", s["lowest"]);
    // A ray from above hits the cloth.
    let hit = ray(&mut app, [0.05, 10.0, 0.05], [0.0, -1.0, 0.0]);
    assert_eq!(hit, Some(cloth));

    let n = pin_soft_body_vertices(&mut app.registry, entity(cloth), &[0, 9, 90, 99], false);
    assert_eq!(n, Ok(0));
    run(&mut app, 180);
    let s = get(&mut app, cloth);
    assert!(
        f(&s["lowest"]) > -0.05 && f(&s["lowest"]) < 0.2,
        "{}",
        s["lowest"]
    );
}

#[test]
fn a_rope_hangs_from_its_pinned_end() {
    let mut app = app();
    let rope = soft(
        &mut app,
        json!({"preset": "rope", "position": [0.0, 4.0, 0.0], "segments": 10, "length": 2.0}),
    );
    // It swings down like a pendulum and never stretches.
    let mut lowest = f64::MAX;
    for _ in 0..120 {
        run(&mut app, 1);
        let s = get(&mut app, rope);
        let p = s["positions"].as_array().unwrap();
        assert_eq!(p.len(), 11);
        assert!(
            (f(&p[0][1]) - 4.0).abs() < 1.0e-4,
            "the end moved: {}",
            p[0]
        );
        let tip = &p[10];
        let reach = (f(&tip[0]).powi(2) + (f(&tip[1]) - 4.0).powi(2)).sqrt();
        assert!(reach < 2.05, "stretched to {reach}");
        lowest = lowest.min(f(&tip[1]));
    }
    assert!(lowest < 2.3, "the tip does not hang: {lowest}");
}

#[test]
fn a_pressurized_sphere_lands_and_keeps_its_volume() {
    let mut app = app();
    let ball = soft(
        &mut app,
        json!({"preset": "sphere", "position": [0.0, 2.0, 0.0], "radius": 0.5}),
    );
    let v0 = f(&get(&mut app, ball)["volume"]);
    run(&mut app, 240);
    let s = get(&mut app, ball);
    assert!(f(&s["lowest"]) > -0.05, "fell through: {}", s["lowest"]);
    assert!(f(&s["center"][1]) < 1.0, "did not land: {}", s["center"]);
    let v = f(&s["volume"]);
    assert!((v / v0 - 1.0).abs() < 0.15, "volume {v0} -> {v}");
}

#[test]
fn a_soft_cube_and_a_mesh_tetrahedron_rest_on_the_ground() {
    let mut app = app();
    let cube = soft(
        &mut app,
        json!({"preset": "cube", "position": [0.0, 1.5, 0.0], "grid": 4, "spacing": 0.2}),
    );
    let tet = soft(
        &mut app,
        json!({"preset": "mesh", "position": [2.0, 1.5, 0.0],
               "vertices": [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [0.0, 0.0, 0.5], [0.0, 0.5, 0.0]],
               "faces": [[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]]}),
    );
    run(&mut app, 180);
    for e in [cube, tet] {
        let s = get(&mut app, e);
        assert!(f(&s["lowest"]) > -0.05 && f(&s["lowest"]) < 0.1, "{s}");
    }
    for (args, what) in [
        (json!({"preset": "jelly"}), "preset"),
        (
            json!({"preset": "mesh", "vertices": [[0, 0, 0], [1, 0, 0]], "faces": [[0, 1, 5]]}),
            "faces",
        ),
        (json!({"preset": "cloth", "pinned": [500]}), "pinned"),
        (
            json!({"preset": "cloth", "settings": {"stiffness": 1}}),
            "settings.stiffness",
        ),
    ] {
        let e = app
            .invoke("physics.soft.create", args)
            .unwrap_err()
            .to_string();
        assert!(e.contains(what), "{e}");
    }
    let bodies = f(&invoke(&mut app, "physics.stats", json!({}))["bodies"]);
    app.registry.despawn(entity(cube));
    luna_physics_module::sync_in(&mut app.registry);
    assert_eq!(
        f(&invoke(&mut app, "physics.stats", json!({}))["bodies"]),
        bodies - 1.0
    );
}

#[test]
fn a_soft_body_mesh_has_its_faces_with_vertex_normals_and_a_rope_becomes_a_tube() {
    use luna_physics_module::soft::soft_body_mesh;
    let mut app = app();
    let cloth = soft(
        &mut app,
        json!({"preset": "cloth", "position": [0.0, 3.0, 0.0], "size_x": 4, "spacing": 0.1}),
    );
    let rope = soft(
        &mut app,
        json!({"preset": "rope", "position": [0.0, 2.0, 0.0], "segments": 4, "length": 1.0}),
    );
    let entity = |bits| luna_ecs::Entity::from_bits(bits).unwrap();
    // The flat cloth: 16 vertices, 18 triangles, every normal straight up or down.
    let m = soft_body_mesh(&app.registry, entity(cloth), 0.02).unwrap();
    assert_eq!((m.vertices.len(), m.indices.len()), (16, 54));
    for v in &m.vertices {
        let [x, y, z] = v.normal;
        assert!(x.abs() < 1e-5 && (y.abs() - 1.0).abs() < 1e-5 && z.abs() < 1e-5);
        assert!((v.position[1] - 3.0).abs() < 1e-5);
    }
    // The rope along +X: a ring of 8 vertices around each of its 5 vertices, 0.02 out along
    // their normals, joined by 4 x 8 quads.
    let m = soft_body_mesh(&app.registry, entity(rope), 0.02).unwrap();
    assert_eq!((m.vertices.len(), m.indices.len()), (40, 4 * 8 * 6));
    assert!(m.indices.iter().all(|&i| i < 40));
    let positions = &get(&mut app, rope)["positions"];
    for (i, v) in m.vertices.iter().enumerate() {
        let axis = &positions[i / 8];
        let out: Vec<f32> = (0..3).map(|k| v.position[k] - f(&axis[k]) as f32).collect();
        assert!(out[0].abs() < 1e-4, "{i}: {out:?}");
        assert!((out[1].hypot(out[2]) - 0.02).abs() < 1e-5, "{i}: {out:?}");
        for (n, o) in v.normal.iter().zip(&out) {
            assert!((n - o / 0.02).abs() < 1e-3, "{i}: {v:?}");
        }
    }
}

/// An entity holding the settings of a soft cube of 3 x 3 x 3 vertices 0.2 m apart.
fn cube_settings(app: &mut App) -> Entity {
    let blob = app.registry.register_blob(SOFT_SETTINGS_BLOB);
    let settings = app.registry.spawn_empty();
    let bytes = SoftBodySharedSettings::create_cube(3, 0.2).save_binary_state();
    app.registry.set_blob(settings, blob, bytes);
    settings
}

fn spawn_cube(app: &mut App, settings: Option<Entity>, at: [f32; 3]) -> Entity {
    app.registry.spawn((
        Transform::from_translation(at),
        SoftBody {
            settings,
            ..SoftBody::default()
        },
    ))
}

fn status(app: &App, e: Entity) -> Option<u32> {
    app.registry.get::<SoftBodyState>(e).map(|s| s.status)
}

/// The vertices blob of `e` as points.
fn local_vertices(app: &App, e: Entity) -> Vec<[f32; 3]> {
    let blob = app.registry.blob_id(VERTICES_BLOB).unwrap();
    let bytes = app.registry.blob(e, blob).expect("a vertices blob");
    bytes
        .chunks(12)
        .map(|v| [0, 4, 8].map(|k| f32::from_le_bytes(v[k..k + 4].try_into().unwrap())))
        .collect()
}

#[test]
fn soft_bodies_spawned_from_components_share_their_settings_and_write_their_vertices() {
    let mut app = app();
    let settings = cube_settings(&mut app);
    let cubes = [0.0, 2.0].map(|x| spawn_cube(&mut app, Some(settings), [x, 1.0, 0.0]));
    run(&mut app, 120);
    for c in cubes {
        assert_eq!(status(&app, c), Some(SoftBodyState::LIVE));
        let s = get(&mut app, c.to_bits());
        assert_eq!(s["vertices"], 27);
        assert!(f(&s["lowest"]) > -0.05 && f(&s["lowest"]) < 0.1, "{s}");
        // The blob holds the vertices relative to the entity's Transform.
        let t = *app.registry.get::<Transform>(c).unwrap();
        let local = local_vertices(&app, c);
        assert_eq!(local.len(), 27);
        for (l, w) in local.iter().zip(s["positions"].as_array().unwrap()) {
            for k in 0..3 {
                assert!(
                    (l[k] + t.translation[k] - f(&w[k]) as f32).abs() < 1.0e-4,
                    "{l:?} at {t:?} is not {w}"
                );
            }
        }
    }
}

#[test]
fn a_sleeping_soft_body_is_not_written_and_a_pins_blob_holds_its_vertices() {
    let mut app = app();
    let settings = cube_settings(&mut app);
    let resting = spawn_cube(&mut app, Some(settings), [0.0, 0.3, 0.0]);
    let hanging = spawn_cube(&mut app, Some(settings), [2.0, 2.0, 0.0]);
    let pins = app.registry.register_blob(SOFT_PINS_BLOB);
    app.registry
        .set_blob(hanging, pins, 0u32.to_le_bytes().to_vec());
    run(&mut app, 1);
    let pinned = get(&mut app, hanging.to_bits())["positions"][0].clone();
    assert_eq!(get(&mut app, hanging.to_bits())["pinned"], 1);
    let mut frames = 0;
    while get(&mut app, resting.to_bits())["active"] == true {
        run(&mut app, 10);
        frames += 10;
        assert!(frames < 600, "the cube does not fall asleep");
    }
    let now = get(&mut app, hanging.to_bits())["positions"][0].clone();
    for k in 0..3 {
        assert!(
            (f(&now[k]) - f(&pinned[k])).abs() < 1.0e-5,
            "{now} moved from {pinned}"
        );
    }
    let transform = app.registry.component_id::<Transform>().unwrap();
    let vertices = app.registry.blob_id(VERTICES_BLOB).unwrap();
    let mut log = app.registry.track_blob_changes(vertices);
    let tick = app.registry.changed_tick(resting, transform);
    run(&mut app, 10);
    assert_eq!(app.registry.changed_tick(resting, transform), tick);
    let written = app.registry.read_changes(&mut log).unwrap().to_vec();
    assert!(!written.contains(&resting), "a sleeping body was written");
    assert!(written.contains(&hanging), "an awake body was not written");
}

#[test]
fn a_soft_body_without_valid_settings_is_invalid_and_removing_it_keeps_the_entity() {
    let mut app = app();
    let bodies = |app: &mut App| f(&invoke(app, "physics.stats", json!({}))["bodies"]);
    let before = bodies(&mut app);
    let c = spawn_cube(&mut app, None, [0.0, 1.0, 0.0]);
    run(&mut app, 1);
    assert_eq!(status(&app, c), Some(SoftBodyState::INVALID));
    assert_eq!(bodies(&mut app), before);
    let settings = cube_settings(&mut app);
    app.registry.get_mut::<SoftBody>(c).unwrap().settings = Some(settings);
    run(&mut app, 1);
    assert_eq!(status(&app, c), Some(SoftBodyState::LIVE));
    assert_eq!(bodies(&mut app), before + 1.0);
    app.registry.remove::<SoftBody>(c);
    run(&mut app, 1);
    assert_eq!(bodies(&mut app), before);
    assert!(app.registry.contains(c), "the entity stays");
    assert_eq!(status(&app, c), None);
    assert!(soft_body_info(&app.registry, c, false).is_err());
}
