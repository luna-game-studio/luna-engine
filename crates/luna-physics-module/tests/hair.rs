//! `luna.physics_hair`: GPU hair on a head through `physics.hair.*`. The simulation tests skip
//! without a GPU adapter.

use luna_app::App;
use luna_app::testing::check_capabilities;
use luna_ecs::Entity;
use luna_physics_module::PhysicsModule;
use luna_physics_module::hair::PhysicsHairModule;
use luna_renderer::{Backend, RendererConfig, RendererModule, Target, Transform};
use serde_json::{Value, json};

fn app(backend: Backend) -> Option<App> {
    let mut app = App::new();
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
    // Examples name entity 0 (generation 1): a head with hair.
    let fixture = || {
        let mut app = app(Backend::Null).unwrap();
        let e = invoke(&mut app, "physics.hair.create", json!({}))["entity"].clone();
        assert_eq!(e, 1u64 << 32);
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

#[test]
fn hair_hangs_around_the_head_without_entering_it_and_follows_it() {
    let Some(mut app) = app(Backend::WebGpu) else {
        return;
    };
    let head = invoke(
        &mut app,
        "physics.hair.create",
        json!({"position": [0.0, 1.5, 0.0], "strands": 48, "length": 0.3, "radius": 0.12}),
    )["entity"]
        .clone();
    run(&mut app, 120);
    let info = invoke(
        &mut app,
        "physics.hair.get",
        json!({"entity": head, "positions": true}),
    );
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
