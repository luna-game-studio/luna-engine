//! One behaviour, four implementations of module `game.combat`: the static Rust module, the hot
//! module (native and wasm), a C program and an agent working through the MCP bridge all pass
//! [`damage_zone_behaviour`], which only uses capabilities.

use luna_app::App;
use serde_json::{Value, json};

const ZONE: &str = include_str!("../damage_zone.json");
const HEALTH: &str = "luna-example-gameplay::Health";
const HITS: &str = "luna-example-gameplay::HitEvent";

/// A body at `x` on the ground plane with 100 health, tagged with `tags`.
fn creature(x: f32, tags: &[u32]) -> Value {
    let mut ids = [0u32; 15];
    ids[..tags.len()].copy_from_slice(tags);
    json!({ "entities": [
        { "id": 1, "components": {
            "luna-scene::Transform": { "translation": [x, 0.0, 0.0] },
            "luna-physics-module::RigidBody": { "shape": 2, "motion_type": 2, "layer": 1,
                "allow_sleeping": false, "allowed_dofs": 63, "group_filter": 4294967295u64 },
            HEALTH: { "current": 100.0, "max": 100.0 },
            "luna-logic::Tags": { "count": tags.len(), "ids": ids } } },
        { "id": 2, "parent": 1,
          "blobs": { "luna-physics-module::shape": { "kind": "sphere", "radius": 0.5 } } } ] })
}

/// A 4 x 2 x 4 zone dealing 5 damage every half second hurts the damageable creature inside it
/// twice in a second, and leaves alone an untagged creature inside it and a damageable one
/// outside it.
fn damage_zone_behaviour(invoke: &mut dyn FnMut(&str, Value) -> Value) {
    // Requests served between frames must not advance the simulation; physics.step does.
    let core = invoke("ecs.singleton.get", json!({ "name": "luna.core" }))["entity"].clone();
    invoke(
        "ecs.set",
        json!({ "entity": core, "components": { "luna-ecs::FixedTime": { "paused": true } } }),
    );
    let symbols = invoke("ecs.symbol.list", json!({}));
    let damageable = symbols["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .position(|s| s == "combat.damageable")
        .expect("the module interns combat.damageable") as u32;

    let mut load = |scene: Value| invoke("scene.load", json!({ "scene": scene }))["root"].clone();
    let zone = load(serde_json::from_str(ZONE).unwrap());
    let victim = load(creature(0.0, &[damageable]));
    let untagged = load(creature(1.0, &[]));
    let outside = load(creature(10.0, &[damageable]));

    // One second at 60 Hz plus the step whose physics reports the creatures inside.
    invoke("physics.step", json!({ "steps": 61 }));

    let mut health = |e: &Value| {
        let got = invoke("ecs.get", json!({ "entity": e }));
        got["components"][HEALTH]["current"].as_f64().unwrap()
    };
    assert_eq!(health(&victim), 90.0);
    assert_eq!(health(&untagged), 100.0);
    assert_eq!(health(&outside), 100.0);

    let events = invoke("ecs.events", json!({ "channel": HITS }));
    let hits: Vec<&Value> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["record"])
        .collect();
    assert_eq!(hits.len(), 2, "{events}");
    for (hit, left) in hits.iter().zip([95.0, 90.0]) {
        assert_eq!(hit["target"], victim);
        assert_eq!(hit["source"], zone);
        assert_eq!(hit["amount"], 5.0);
        assert_eq!(hit["health"], left);
    }
}

/// An App with the engine modules the combat module requires.
fn engine() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_logic::LogicModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule).unwrap();
    app
}

/// Runs the behaviour on a started App.
fn through_app(mut app: App) {
    app.update();
    damage_zone_behaviour(&mut |id, args| {
        app.invoke(id, args.clone())
            .unwrap_or_else(|e| panic!("{id} {args}: {e}"))
    });
}

#[test]
fn the_static_module_passes_the_damage_zone_behaviour() {
    let mut app = engine();
    app.add_module(luna_example_gameplay::CombatModule).unwrap();
    through_app(app);
}
