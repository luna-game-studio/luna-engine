//! `physics.soft.*`: cloth, rope, pressurized sphere, cube and mesh soft bodies.

use luna_app::App;
use luna_physics_module::PhysicsModule;
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule).unwrap();
    invoke(
        &mut app,
        "physics.create_body",
        json!({"shape": {"kind": "box", "half_extents": [20.0, 0.5, 20.0]}, "motion_type": "static", "position": [0.0, -0.5, 0.0]}),
    );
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
    invoke(
        app,
        "physics.soft.get",
        json!({"entity": e, "vertices": true}),
    )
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
    let hit = invoke(
        &mut app,
        "physics.raycast",
        json!({"origin": [0.05, 10.0, 0.05], "direction": [0.0, -1.0, 0.0]}),
    );
    assert_eq!(hit["entity"], cloth, "{hit}");

    let n = invoke(
        &mut app,
        "physics.soft.pin",
        json!({"entity": cloth, "vertices": [0, 9, 90, 99], "pinned": false}),
    );
    assert_eq!(n["pinned"], 0);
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
    invoke(&mut app, "physics.soft.remove", json!({"entity": cube}));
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
    let m = soft_body_mesh(&app.world, entity(cloth), 0.02).unwrap();
    assert_eq!((m.vertices.len(), m.indices.len()), (16, 54));
    for v in &m.vertices {
        let [x, y, z] = v.normal;
        assert!(x.abs() < 1e-5 && (y.abs() - 1.0).abs() < 1e-5 && z.abs() < 1e-5);
        assert!((v.position[1] - 3.0).abs() < 1e-5);
    }
    // The rope along +X: a ring of 8 vertices around each of its 5 vertices, 0.02 out along
    // their normals, joined by 4 x 8 quads.
    let m = soft_body_mesh(&app.world, entity(rope), 0.02).unwrap();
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
