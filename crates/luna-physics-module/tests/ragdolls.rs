//! Ragdolls: `physics.ragdoll.*` (the human falling, posed, driven by kinematics and by motors)
//! and ragdolls spawned from their components.

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::PhysicsModule;
use luna_physics_module::ragdoll::{Ragdoll, RagdollInput, RagdollPart, RagdollState};
use luna_physics_module::{PhysicsBody, Velocity};
use luna_scene::{GlobalTransform, Transform};
use serde_json::{Value, json};

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    invoke(
        &mut app,
        "physics.body.create",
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

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn get(app: &mut App, e: u64) -> Value {
    invoke(app, "physics.ragdoll.get", json!({"entity": e}))
}

/// Position of the part with joint `name`.
fn part(info: &Value, name: &str) -> [f64; 3] {
    let p = info["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["joint"] == name)
        .unwrap();
    [0, 1, 2].map(|k| f(&p["position"][k]))
}

#[test]
fn a_human_ragdoll_falls_and_comes_to_rest_on_the_ground_in_one_piece() {
    let mut app = app();
    let r = invoke(
        &mut app,
        "physics.ragdoll.create",
        json!({"position": [0.0, 0.5, 0.0], "rotation": [0.149_438_13, 0.0, 0.0, 0.988_771_1]}),
    );
    let e = r["entity"].as_u64().unwrap();
    assert_eq!(r["parts"].as_array().unwrap().len(), 12);
    let info = get(&mut app, e);
    // Tipped forward by 0.3 rad around the origin, 0.5 m up.
    let head = part(&info, "Head");
    assert!(
        (head[1] - (0.5 + 1.825 * 0.3f64.cos())).abs() < 1.0e-3,
        "placed at {head:?}"
    );
    run(&mut app, 300);
    let info = get(&mut app, e);
    assert!(f(&info["bounds_min"][1]) > -0.05, "{info}");
    assert!(f(&info["bounds_max"][1]) < 1.0, "still standing: {info}");
    let (a, b) = (part(&info, "UpperArmL"), part(&info, "LowerArmL"));
    let gap = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    assert!((gap - 0.375).abs() < 0.08, "the arm came apart: {gap}");
    // A part is an ordinary body entity.
    let p = info["parts"][0]["entity"].as_u64().unwrap();
    assert_eq!(
        invoke(&mut app, "physics.body.get", json!({"entity": p}))["motion_type"],
        "dynamic"
    );
}

#[test]
fn a_kinematic_drive_holds_the_human_standing_and_off_lets_it_fall() {
    let mut app = app();
    let tipped = json!([0.149_438_13, 0.0, 0.0, 0.988_771_1]);
    let e = invoke(
        &mut app,
        "physics.ragdoll.create",
        json!({"rotation": tipped, "motors": false}),
    )["entity"]
        .as_u64()
        .unwrap();
    invoke(
        &mut app,
        "physics.ragdoll_pose.set",
        json!({"entity": e, "mode": "kinematic"}),
    );
    run(&mut app, 120);
    let info = get(&mut app, e);
    assert_eq!(info["drive"], "kinematic");
    assert!(
        (part(&info, "Head")[1] - 1.825 * 0.3f64.cos()).abs() < 0.01,
        "{info}"
    );
    invoke(
        &mut app,
        "physics.ragdoll_pose.set",
        json!({"entity": e, "mode": "off"}),
    );
    run(&mut app, 180);
    assert!(part(&get(&mut app, e), "Head")[1] < 1.0);
}

#[test]
fn motors_drive_the_arms_down_and_teleport_poses_at_once() {
    let mut app = app();
    invoke(
        &mut app,
        "physics.gravity.set",
        json!({"gravity": [0.0, 0.0, 0.0]}),
    );
    let e = invoke(
        &mut app,
        "physics.ragdoll.create",
        json!({"position": [0.0, 1.0, 0.0]}),
    )["entity"]
        .as_u64()
        .unwrap();
    let down = json!([
        {"joint": "UpperArmL", "axis": [0.0, 0.0, 1.0], "angle": 1.2},
        {"joint": "UpperArmR", "axis": [0.0, 0.0, 1.0], "angle": -1.2}
    ]);
    invoke(
        &mut app,
        "physics.ragdoll_pose.set",
        json!({"entity": e, "mode": "motors", "turns": down}),
    );
    run(&mut app, 90);
    let info = get(&mut app, e);
    assert_eq!(info["drive"], "motors");
    // The left hand hangs below its shoulder (2.55 m) now.
    let hand = part(&info, "LowerArmL");
    assert!(hand[1] < 2.3, "arm still raised: {hand:?}");

    let e2 = invoke(
        &mut app,
        "physics.ragdoll.create",
        json!({"position": [4.0, 1.0, 0.0], "motors": false}),
    )["entity"]
        .as_u64()
        .unwrap();
    invoke(
        &mut app,
        "physics.ragdoll_pose.set",
        json!({"entity": e2, "turns": down}),
    );
    let hand = part(&get(&mut app, e2), "LowerArmL");
    // Turned 1.2 rad around the shoulder at (3.775, 2.55): about 0.56 m lower.
    assert!(
        (hand[1] - (2.55 - 0.575 * 1.2f64.sin())).abs() < 0.01,
        "{hand:?}"
    );
    let err = app
        .invoke(
            "physics.ragdoll_pose.set",
            json!({"entity": e2, "turns": [{"joint": "Tail", "angle": 1.0}]}),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("Tail"), "{err}");
}

#[test]
fn a_custom_ragdoll_hangs_together_and_removing_it_frees_its_bodies() {
    let mut app = app();
    let bodies = f(&invoke(&mut app, "physics.stats", json!({}))["bodies"]);
    let r = invoke(
        &mut app,
        "physics.ragdoll.create",
        json!({"preset": "custom", "position": [0.0, 2.0, 0.0], "parts": [
            {"name": "a", "shape": {"kind": "box", "half_extents": [0.3, 0.1, 0.1]}},
            {"name": "b", "parent": "a", "shape": {"kind": "box", "half_extents": [0.3, 0.1, 0.1]}, "position": [0.7, 0.0, 0.0],
             "constraint": {"type": "hinge", "settings": {"point1": [0.35, 0.0, 0.0], "hinge_axis1": [0.0, 0.0, 1.0], "normal_axis1": [1.0, 0.0, 0.0]}}},
            {"name": "c", "parent": "b", "shape": {"kind": "sphere", "radius": 0.15}, "position": [1.2, 0.0, 0.0],
             "constraint": {"type": "point", "settings": {"point1": [1.0, 0.0, 0.0]}}}]}),
    );
    let e = r["entity"].as_u64().unwrap();
    assert_eq!(
        f(&invoke(&mut app, "physics.stats", json!({}))["bodies"]),
        bodies + 3.0
    );
    run(&mut app, 120);
    let info = get(&mut app, e);
    let (a, b) = (part(&info, "a"), part(&info, "b"));
    let gap = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    assert!((gap - 0.7).abs() < 0.05, "{gap}");
    invoke(&mut app, "physics.ragdoll.remove", json!({"entity": e}));
    run(&mut app, 1);
    assert_eq!(
        f(&invoke(&mut app, "physics.stats", json!({}))["bodies"]),
        bodies
    );
    assert!(
        app.invoke("physics.ragdoll.get", json!({"entity": e}))
            .is_err()
    );
    for (args, what) in [
        (json!({"preset": "custom", "parts": []}), "parts"),
        (
            json!({"preset": "custom", "parts": [{"shape": {"kind": "sphere", "radius": 0.1}}, {"parent": "x", "shape": {"kind": "sphere", "radius": 0.1}}]}),
            "earlier part",
        ),
        (json!({"preset": "robot"}), "preset"),
    ] {
        let err = app
            .invoke("physics.ragdoll.create", args)
            .unwrap_err()
            .to_string();
        assert!(err.contains(what), "{err}");
    }
}

fn entity(bits: u64) -> Entity {
    Entity::from_bits(bits).unwrap()
}

fn bodies(app: &mut App) -> f64 {
    f(&invoke(app, "physics.stats", json!({}))["bodies"])
}

fn status(app: &App, e: Entity) -> Option<u32> {
    app.world.get::<RagdollState>(e).map(|s| s.status)
}

/// Spawns a ragdoll from components alone: a root holding `Ragdoll` and a part child holding
/// `RagdollPart` per joint.
fn spawn_ragdoll(app: &mut App, ragdoll: Ragdoll, at: Transform, joints: u32) -> Entity {
    let root = app.world.spawn((at, ragdoll));
    for joint in 0..joints {
        let part = app
            .world
            .spawn((Transform::IDENTITY, RagdollPart { joint }));
        app.world.attach(part, root, None).unwrap();
    }
    root
}

#[test]
fn a_ragdoll_spawned_from_components_shares_settings_and_poses_its_part_entities() {
    let mut app = app();
    let made = invoke(
        &mut app,
        "physics.ragdoll.create",
        json!({"position": [0.0, 0.0, -4.0]}),
    )["entity"]
        .as_u64()
        .unwrap();
    let settings = app.world.get::<Ragdoll>(entity(made)).unwrap().settings;
    let tipped = Transform {
        translation: [0.0, 0.5, 0.0],
        rotation: [0.149_438_13, 0.0, 0.0, 0.988_771_1],
        scale: [1.0; 3],
    };
    let root = spawn_ragdoll(
        &mut app,
        Ragdoll {
            settings,
            ..Ragdoll::default()
        },
        tipped,
        12,
    );
    run(&mut app, 1);
    assert_eq!(status(&app, root), Some(RagdollState::LIVE));
    let info = get(&mut app, root.to_bits());
    let head = part(&info, "Head");
    assert!(
        (head[1] - (0.5 + 1.825 * 0.3f64.cos())).abs() < 2.0e-2,
        "placed at {head:?}"
    );
    run(&mut app, 300);
    let info = get(&mut app, root.to_bits());
    assert!(f(&info["bounds_min"][1]) > -0.05, "{info}");
    assert!(f(&info["bounds_max"][1]) < 1.0, "still standing: {info}");
    // Every part entity is where its body is, through the hierarchy.
    let parts: Vec<Entity> = app.world.children(root).collect();
    for (j, p) in info["parts"].as_array().unwrap().iter().enumerate() {
        assert_eq!(p["entity"], parts[j].to_bits());
        let g = app.world.get::<GlobalTransform>(parts[j]).unwrap();
        for k in 0..3 {
            assert!(
                (g.translation[k] - f(&p["position"][k]) as f32).abs() < 1.0e-3,
                "part {j} drawn at {:?}, its body is at {}",
                g.translation,
                p["position"]
            );
        }
        let body = invoke(&mut app, "physics.body.get", json!({"entity": p["entity"]}));
        assert_eq!(
            app.world.get::<PhysicsBody>(parts[j]).unwrap().id,
            body["body"].as_u64().unwrap()
        );
    }
}

#[test]
fn a_resting_ragdoll_is_not_written_and_losing_parts_or_its_component_keeps_entities() {
    let mut app = app();
    let r = invoke(&mut app, "physics.ragdoll.create", json!({"motors": false}));
    let root = entity(r["entity"].as_u64().unwrap());
    let parts: Vec<Entity> = r["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| entity(p.as_u64().unwrap()))
        .collect();
    let mut frames = 0;
    while get(&mut app, root.to_bits())["active"] == true {
        run(&mut app, 10);
        frames += 10;
        assert!(frames < 900, "the ragdoll does not fall asleep");
    }
    let transform = app.world.component_id::<Transform>().unwrap();
    let ticks = |app: &App| {
        parts
            .iter()
            .chain([&root])
            .map(|&p| app.world.changed_tick(p, transform))
            .collect::<Vec<_>>()
    };
    let before = ticks(&app);
    run(&mut app, 10);
    assert_eq!(ticks(&app), before, "a sleeping ragdoll was written");

    // A part entity despawned leaves its body in the ragdoll.
    let all = bodies(&mut app);
    app.world.despawn(parts[11]);
    run(&mut app, 1);
    assert_eq!(bodies(&mut app), all);
    assert_eq!(
        get(&mut app, root.to_bits())["parts"][11]["entity"],
        Value::Null
    );

    // Without `Ragdoll` the bodies go; the entities and their inputs stay.
    app.world.insert(
        root,
        (RagdollInput {
            drive: RagdollInput::OFF,
        },),
    );
    app.world.remove::<Ragdoll>(root);
    run(&mut app, 1);
    assert_eq!(bodies(&mut app), all - 12.0);
    assert!(
        app.invoke("physics.ragdoll.get", json!({"entity": root.to_bits()}))
            .is_err()
    );
    assert_eq!(status(&app, root), None);
    assert!(app.world.contains(parts[0]));
    assert!(app.world.get::<PhysicsBody>(parts[0]).is_none());
    assert!(app.world.get::<Velocity>(parts[0]).is_some());
    assert!(app.world.get::<RagdollInput>(root).is_some());
}

#[test]
fn a_ragdoll_without_valid_settings_or_with_a_joint_twice_is_invalid() {
    let mut app = app();
    let all = bodies(&mut app);
    let root = spawn_ragdoll(&mut app, Ragdoll::default(), Transform::IDENTITY, 12);
    run(&mut app, 1);
    assert_eq!(status(&app, root), Some(RagdollState::INVALID));
    let made = invoke(&mut app, "physics.ragdoll.create", json!({}))["entity"]
        .as_u64()
        .unwrap();
    let settings = app.world.get::<Ragdoll>(entity(made)).unwrap().settings;
    app.world.get_mut::<Ragdoll>(root).unwrap().settings = settings;
    let twice = app
        .world
        .spawn((Transform::IDENTITY, RagdollPart { joint: 3 }));
    app.world.attach(twice, root, None).unwrap();
    run(&mut app, 1);
    assert_eq!(status(&app, root), Some(RagdollState::INVALID));
    app.world.despawn(twice);
    run(&mut app, 1);
    assert_eq!(status(&app, root), Some(RagdollState::LIVE));
    assert_eq!(bodies(&mut app), all + 24.0);
    // Kinematic, then motors: the module reads the input and never writes it.
    invoke(
        &mut app,
        "physics.ragdoll_pose.set",
        json!({"entity": root.to_bits(), "mode": "kinematic"}),
    );
    run(&mut app, 2);
    let input = *app.world.get::<RagdollInput>(root).unwrap();
    assert_eq!(input.drive, RagdollInput::KINEMATIC);
    assert_eq!(get(&mut app, root.to_bits())["drive"], "kinematic");
}
