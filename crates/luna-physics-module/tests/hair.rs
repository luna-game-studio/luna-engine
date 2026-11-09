//! `luna.physics_hair`: GPU hair on a head through `physics.hair.*`. The simulation tests skip
//! without a GPU adapter.

use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_ecs::{CORE, Entity, Time};
use luna_physics_module::PhysicsModule;
use luna_physics_module::hair::{PHYSICS_HAIR, PhysicsHairModule, hair_state};
use luna_renderer::{
    Backend, DirectionalLight, GpuReadback, MeshInstance, RenderPass, RendererConfig,
    RendererModule, Target,
};
use luna_scene::{SceneModule, Transform};
use serde_json::{Value, json};

/// Held by each GPU test: GPU devices created and dropped on parallel threads crash the Vulkan
/// loader.
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

fn app(backend: Backend) -> Option<App> {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    let config = RendererConfig {
        target: Target::Offscreen {
            width: 64,
            height: 64,
        },
        backend,
        ..RendererConfig::default()
    };
    if let Err(e) = app.add_module(RendererModule::new(config)) {
        println!("skipping: no renderer ({e})");
        return None;
    }
    app.add_module(PhysicsModule).unwrap();
    app.add_module(PhysicsHairModule).unwrap();
    Some(app)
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
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

#[test]
fn hair_capabilities_pass_the_capability_check() {
    // Examples name entity 2 (generation 1): a head with hair (0 and 1 are the luna.renderer and
    // luna.physics singletons).
    let fixture = || {
        let mut app = app(Backend::Null).unwrap();
        let e = invoke(&mut app, "physics.hair.create", json!({}))["entity"].clone();
        assert_eq!(e, (1u64 << 32) | 2);
        app
    };
    check_capabilities(fixture, "luna.physics_hair").unwrap();
}

#[test]
fn without_a_gpu_the_hair_exists_but_says_why_it_is_not_simulated() {
    let mut app = app(Backend::Null).unwrap();
    let e = invoke(
        &mut app,
        "physics.hair.create",
        json!({"strands": 10, "segments": 4}),
    )["entity"]
        .clone();
    run(&mut app, 3);
    let info = invoke(&mut app, "physics.hair.get", json!({"entity": e}));
    assert_eq!(info["simulated"], false);
    assert_eq!(info["vertices"], 50);
    assert!(
        info["reason"].as_str().unwrap().contains("null backend"),
        "{info}"
    );
    for (args, what) in [
        (json!({"strands": 0}), "strands"),
        (json!({"length": -1.0}), "length"),
        (json!({"entity": 999}), "entity"),
        (json!({"colour": "red"}), "colour"),
    ] {
        let err = app
            .invoke("physics.hair.create", args)
            .unwrap_err()
            .to_string();
        assert!(err.contains(what), "{err}");
    }
    invoke(&mut app, "physics.hair.remove", json!({"entity": e}));
    assert!(
        app.invoke("physics.hair.get", json!({"entity": e}))
            .is_err()
    );
}

/// `physics.hair.get` of `head` once its positions came back: the first call asks for them,
/// they arrive frames later.
fn read_back(app: &mut App, head: &Value, positions: bool) -> Value {
    let args = json!({"entity": head, "positions": positions});
    for _ in 0..30 {
        let info = invoke(app, "physics.hair.get", args.clone());
        if info.get("lowest_tip").is_some() {
            return info;
        }
        run(app, 1);
    }
    panic!("no positions came back");
}

/// On wgpu and, with `--features luna-renderer/vulkan`, Vulkan. `physics.hair.get` reads no GPU
/// memory: it reports the render positions a read back it asked for last delivered.
#[test]
fn hair_hangs_around_the_head_without_entering_it_and_follows_it() {
    let _gpu = one_at_a_time();
    for backend in [Backend::WebGpu, Backend::Vulkan] {
        hangs_and_follows(backend);
    }
}

fn hangs_and_follows(backend: Backend) {
    let Some(mut app) = app(backend) else {
        return;
    };
    eprintln!("DEBUG backend {backend:?}");
    let head = invoke(
        &mut app,
        "physics.hair.create",
        json!({"position": [0.0, 1.5, 0.0], "strands": 48, "length": 0.3, "radius": 0.12}),
    )["entity"]
        .clone();
    run(&mut app, 120);
    let info = read_back(&mut app, &head, true);
    assert_eq!(info["simulated"], true, "{info}");
    assert!(f(&info["frames"]) >= 120.0);
    // Strands start outward; under gravity the tips fall below the head's center.
    assert!(f(&info["lowest_tip"]) < 1.45, "{}", info["lowest_tip"]);
    for p in info["positions"].as_array().unwrap() {
        let d = ((f(&p[0])).powi(2) + (f(&p[1]) - 1.5).powi(2) + f(&p[2]).powi(2)).sqrt();
        assert!(d > 0.12 - 0.01, "{p} is inside the head");
        assert!(d < 0.12 + 0.3 + 0.02, "{p} stretched away from the head");
    }

    let e = Entity::from_bits(head.as_u64().unwrap()).unwrap();
    app.world.get_mut::<Transform>(e).unwrap().translation = [2.0, 1.5, 0.0];
    run(&mut app, 60);
    let info = invoke(&mut app, "physics.hair.get", json!({"entity": head}));
    assert!(f(&info["bounds_min"][0]) > 2.0 - 0.5, "{info}");
}

/// The entities with component `T`.
fn count<T: luna_ecs::Component>(app: &mut App) -> usize {
    let mut n = 0;
    let mut query = app.world.query::<&T>();
    query.for_each(&mut app.world, |_| n += 1);
    n
}

#[test]
fn hair_runs_as_simulate_passes_and_reads_back_only_when_asked() {
    let _gpu = one_at_a_time();
    let Some((mut app, head)) = hair_app(10) else {
        return;
    };
    let frame = invoke(&mut app, "render.describe_frame", json!({}));
    let names: Vec<&str> = frame["passes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert!(
        names.iter().any(|n| n.starts_with("simulate.")),
        "{names:?}"
    );
    assert!(count::<RenderPass>(&mut app) > 0);
    // Nothing comes back from the GPU while no one asks.
    assert_eq!(count::<GpuReadback>(&mut app), 0);
    run(&mut app, 10);
    assert_eq!(count::<GpuReadback>(&mut app), 0);
    let head = json!(head.to_bits());
    read_back(&mut app, &head, false);
    assert_eq!(count::<GpuReadback>(&mut app), 1);
    // Reading stops a while after the last ask.
    run(&mut app, 200);
    assert_eq!(count::<GpuReadback>(&mut app), 0);
    // Debug drawing reads the whole state back.
    invoke(&mut app, "physics.debug_draw", json!({"enabled": true}));
    run(&mut app, 2);
    assert!(count::<GpuReadback>(&mut app) > 1);
    invoke(&mut app, "physics.debug_draw", json!({"enabled": false}));
    run(&mut app, 2);
    assert_eq!(count::<GpuReadback>(&mut app), 0);
}

#[test]
fn hair_rests_on_a_box_floor() {
    let _gpu = one_at_a_time();
    let Some(mut app) = app(Backend::WebGpu) else {
        return;
    };
    let floor = json!({
        "shape": {"kind": "box", "half_extents": [2.0, 0.5, 2.0]},
        "motion_type": "static",
        "position": [0.0, -0.5, 0.0],
    });
    invoke(&mut app, "physics.create_body", floor);
    // Without the floor the tips would hang 0.2 m below its top.
    let args = json!({"position": [0.0, 0.4, 0.0], "strands": 24, "length": 0.6});
    let head = invoke(&mut app, "physics.hair.create", args)["entity"].clone();
    run(&mut app, 120);
    let info = read_back(&mut app, &head, false);
    assert!(f(&info["lowest_tip"]) > -0.02, "{info}");
}

/// A GPU app with a 24 strand head that ran `frames` frames; `None` without an adapter.
fn hair_app(frames: u32) -> Option<(App, Entity)> {
    let mut app = app(Backend::WebGpu)?;
    let args = json!({"position": [0.0, 1.5, 0.0], "strands": 24, "segments": 8});
    let head = invoke(&mut app, "physics.hair.create", args)["entity"]
        .as_u64()
        .unwrap();
    run(&mut app, frames);
    Some((app, Entity::from_bits(head).unwrap()))
}

fn frames(app: &mut App, head: Entity) -> f64 {
    f(&invoke(app, "physics.hair.get", json!({"entity": head.to_bits()}))["frames"])
}

#[test]
fn hair_advances_once_per_fixed_step() {
    let _gpu = one_at_a_time();
    let Some((mut app, head)) = hair_app(1) else {
        return;
    };
    let core = app.world.singleton(CORE);
    let frame = Time {
        delta: 0.05,
        ..Time::default()
    };
    app.world.insert(core, (frame,));
    app.update();
    assert_eq!(
        frames(&mut app, head),
        4.0,
        "50 ms holds three 1/60 s steps"
    );
}

#[test]
fn disabling_and_enabling_the_hair_module_continues_the_simulation_bit_identically() {
    let _gpu = one_at_a_time();
    let Some((mut app, head)) = hair_app(30) else {
        return;
    };
    app.disable_module(PHYSICS_HAIR).unwrap();
    app.enable_module(PHYSICS_HAIR).unwrap();
    run(&mut app, 30);
    let (mut straight, _) = hair_app(60).unwrap();
    assert_eq!(frames(&mut app, head), 60.0);
    let a = hair_state(&mut app.world, head).unwrap();
    let b = hair_state(&mut straight.world, head).unwrap();
    assert!(a == b, "the hair diverged after disable and enable");
}

#[test]
fn restoring_a_saved_physics_state_rewinds_the_hair_bit_identically() {
    let _gpu = one_at_a_time();
    let Some((mut app, head)) = hair_app(30) else {
        return;
    };
    invoke(&mut app, "physics.save_state", json!({"name": "s"}));
    run(&mut app, 30);
    let first = hair_state(&mut app.world, head).unwrap();
    invoke(&mut app, "physics.restore_state", json!({"name": "s"}));
    run(&mut app, 30);
    let again = hair_state(&mut app.world, head).unwrap();
    assert_eq!(frames(&mut app, head), 60.0);
    let diff: Vec<usize> = (0..first.len().min(again.len()))
        .filter(|&i| first[i] != again[i])
        .collect();
    eprintln!(
        "DEBUG len {} {} diffs {} first {:?} last {:?}",
        first.len(),
        again.len(),
        diff.len(),
        diff.first(),
        diff.last()
    );
    assert!(first == again, "the rewound hair diverged");
}

#[test]
fn the_renderer_draws_hair_from_its_gpu_buffer_and_debug_drawing_shows_its_strands() {
    let _gpu = one_at_a_time();
    let Some((mut app, _)) = hair_app(0) else {
        return;
    };
    // A mesh and a light in the scene too (wgpu refuses frames without them).
    let mesh = invoke(
        &mut app,
        "render.add_mesh_sphere",
        json!({"subdivisions": 2}),
    )["mesh"]
        .as_u64()
        .and_then(luna_ecs::Entity::from_bits);
    let at = Transform::from_translation([0.0, 0.0, -5.0]);
    app.world.spawn((
        at,
        MeshInstance {
            mesh,
            material: None,
        },
    ));
    app.world.spawn((DirectionalLight {
        direction: [0.0, -1.0, 0.0],
        color: [1.0; 3],
        illuminance: 3.0,
    },));
    run(&mut app, 2);
    let stats = |app: &mut App| invoke(app, "render.stats", json!({}));
    // 24 strands of 8 segments, one draw.
    let s = stats(&mut app);
    assert_eq!(s["error"], json!(null), "{s}");
    assert_eq!(
        (f(&s["strand_draws"]), f(&s["strand_segments"])),
        (1.0, 192.0)
    );
    let only_hair = json!({"enabled": true, "wireframe": false, "constraints": false,
        "constraint_limits": false, "characters": false});
    invoke(&mut app, "physics.debug_draw", only_hair);
    // The rods and the render strands once a state came back.
    let mut lines = 0.0;
    for _ in 0..30 {
        run(&mut app, 1);
        lines = f(&stats(&mut app)["debug_lines"]);
        if lines > 0.0 {
            break;
        }
    }
    assert_eq!(lines, 2.0 * 192.0);
    invoke(&mut app, "physics.debug_draw", json!({"hair": false}));
    run(&mut app, 1);
    assert_eq!(f(&stats(&mut app)["debug_lines"]), 0.0);
    app.disable_module(PHYSICS_HAIR).unwrap();
    run(&mut app, 1);
    assert_eq!(f(&stats(&mut app)["strand_draws"]), 0.0);
}

#[test]
fn debug_restore_probe() {
    let _gpu = one_at_a_time();
    let Some((mut app, head)) = hair_app(30) else {
        return;
    };
    let s = luna_physics_module::hair::save_hair_bytes(&mut app.world).unwrap();
    luna_physics_module::hair::restore_hair_bytes(&mut app.world, &s).unwrap();
    run(&mut app, 1);
    let t1 = hair_state(&mut app.world, head).unwrap();
    let (mut b, _) = hair_app(31).unwrap();
    let u = hair_state(&mut b.world, head).unwrap();
    let diff = (0..t1.len()).filter(|&i| t1[i] != u[i]).count();
    eprintln!("DEBUG immediate restore + 1: diffs {diff} frames {}", frames(&mut app, head));
    // Restore after moving on
    run(&mut app, 5);
    luna_physics_module::hair::restore_hair_bytes(&mut app.world, &s).unwrap();
    run(&mut app, 1);
    let t2 = hair_state(&mut app.world, head).unwrap();
    let diff = (0..t2.len()).filter(|&i| t2[i] != u[i]).count();
    eprintln!("DEBUG later restore + 1: diffs {diff} frames {}", frames(&mut app, head));
}
