//! Child Worlds as whole Apps owned by host entities, on today's engine.

use luna_app::App;
use luna_ecs::Entity;
use multi_world_models::*;
use serde_json::{Value, json};

/// A host with `proto.worlds` (kinds `sim`: `proto.game`; `sim+toast`: both toy modules) and
/// `proto.game`; with `toasts`, `proto.toast` too.
fn host(toasts: bool) -> App {
    let mut app = App::new();
    app.add_module(Game).unwrap();
    if toasts {
        app.add_module(Toasts).unwrap();
    }
    let worlds = Worlds::new()
        .kind("sim", |app| app.add_module(Game))
        .kind("sim+toast", |app| {
            app.add_module(Game)?;
            app.add_module(Toasts)
        });
    app.add_module(worlds).unwrap();
    app
}

fn child_bullets(host: &App, e: Entity) -> Vec<(u64, u32)> {
    with(&host.world, e, |c| bullets(&mut c.world)).unwrap()
}

fn child_step(host: &App, e: Entity) -> u64 {
    with(&host.world, e, |c| fixed_step(&c.world)).unwrap()
}

#[test]
fn children_step_in_each_host_frame_or_by_hand_and_answer_capabilities() {
    let mut app = host(false);
    let a = create(&mut app, "sim", RUN_FRAME).unwrap();
    let b = create(&mut app, "sim", RUN_MANUAL).unwrap();
    for _ in 0..10 {
        app.update();
    }
    assert_eq!(fixed_step(&app.world), 10);
    assert_eq!(child_step(&app, a), 10);
    assert_eq!(child_step(&app, b), 0);
    let r = app
        .invoke("world.step", json!({ "world": b.to_bits(), "frames": 4 }))
        .unwrap();
    assert_eq!(r["step"], 4);
    // Capabilities reach a child through its entity; the host's own are unchanged.
    let modules = app
        .invoke(
            "world.invoke",
            json!({ "world": a.to_bits(), "id": "module.list", "args": {} }),
        )
        .unwrap();
    let names: Vec<&str> = modules["modules"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["name"].as_str())
        .collect();
    assert!(names.contains(&"proto.game"), "{modules}");
    assert!(!names.contains(&"proto.worlds"), "{modules}");
    // Despawning the entity drops the child.
    app.world.despawn(a);
    app.update();
    assert!(with(&app.world, a, |_| ()).is_none());
}

#[test]
fn a_clone_with_the_same_modules_continues_exactly_as_its_source() {
    let mut app = host(false);
    for _ in 0..6 {
        app.update();
    }
    let c = clone_host(&mut app, "sim", RUN_FRAME).unwrap();
    assert_eq!(child_step(&app, c), 6);
    for _ in 0..30 {
        app.update();
        assert_eq!(bullets(&mut app.world), child_bullets(&app, c));
    }
    // Same entity ids too: the snapshots of the bullets' rows agree.
    let ids = |w: &mut luna_ecs::World| {
        let mut v = Vec::new();
        w.query::<(Entity, &Bullet)>()
            .for_each(w, |(e, b)| v.push((e.to_bits(), b.born)));
        v.sort_unstable();
        v
    };
    let child = with(&app.world, c, |c| ids(&mut c.world)).unwrap();
    assert_eq!(ids(&mut app.world), child);
}

#[test]
fn presentation_spawns_in_the_source_make_a_simulation_only_clone_diverge() {
    // The host also runs proto.toast. Cloned at step 6 into a child of `kind`, run 30 more
    // frames: the fixed step at which the child's bullets first differ from the host's.
    let first_difference = |kind: &str| {
        let mut app = host(true);
        for _ in 0..6 {
            app.update();
        }
        let c = clone_host(&mut app, kind, RUN_FRAME).unwrap();
        (0..30).find_map(|_| {
            app.update();
            (bullets(&mut app.world) != child_bullets(&app, c)).then(|| fixed_step(&app.world))
        })
    };
    assert_eq!(first_difference("sim+toast"), None);
    // Without proto.toast the child keeps the toast the host despawns at step 12: the host's
    // next bullet takes the toast's slot, the child's another, and the spread drawn from the
    // id differs.
    assert_eq!(first_difference("sim"), Some(13));
}

#[test]
fn spawning_in_the_source_after_the_fork_shifts_the_ids_of_later_spawns() {
    let mut app = host(false);
    for _ in 0..6 {
        app.update();
    }
    let c = clone_host(&mut app, "sim", RUN_FRAME).unwrap();
    // Anything the source spawns after the fork, here a second child's entity, takes an id the
    // clone hands to its next bullet instead.
    create(&mut app, "sim", RUN_MANUAL).unwrap();
    app.update();
    assert_ne!(bullets(&mut app.world), child_bullets(&app, c));
}

#[test]
fn a_host_snapshot_holds_its_children_and_brings_them_back() {
    let mut app = host(false);
    for _ in 0..5 {
        app.update();
    }
    let c = clone_host(&mut app, "sim", RUN_MANUAL).unwrap();
    app.invoke("world.step", json!({ "world": c.to_bits(), "frames": 7 }))
        .unwrap();
    let before = child_bullets(&app, c);
    save_children(&mut app.world);
    let save = app.world.snapshot(false);

    // A new process loads the save: the child comes back from the blob on its entity.
    let mut loaded = host(false);
    loaded.world.restore(&save).unwrap();
    loaded.update();
    assert_eq!(child_bullets(&loaded, c), before);
    assert_eq!(child_step(&loaded, c), 12);
}

fn counter_manifest() -> String {
    format!(
        "{}/../../crates/luna-demo/assets/modules/counter/counter.luna",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn enable_eval(app: &mut App) {
    let e = app.world.find_singleton(luna_script::MODULE).unwrap();
    app.world
        .get_mut::<luna_script::ScriptSettings>(e)
        .unwrap()
        .eval = 1;
}

/// The same script module, loaded into the host and into a child, keeps a separate state in
/// each; `script.eval` reaches the child through `world.invoke`.
#[test]
fn a_script_module_runs_unchanged_in_each_world() {
    let scripted = |app: &mut App| {
        app.add_module(luna_script::ScriptHost)?;
        enable_eval(app);
        luna_script::load(app, counter_manifest()).map(|_| ())
    };
    let mut app = App::new();
    scripted(&mut app).unwrap();
    app.add_module(Worlds::new().kind("scripted", scripted))
        .unwrap();
    let c = create(&mut app, "scripted", RUN_FRAME).unwrap();
    let call = |app: &mut App, id: &str, args: Value| {
        app.invoke(
            "world.invoke",
            json!({ "world": c.to_bits(), "id": id, "args": args }),
        )
    };
    call(&mut app, "counter_js.spawn", json!({ "count": 3 })).unwrap();
    app.invoke("counter_js.spawn", json!({ "count": 1 }))
        .unwrap();
    for _ in 0..4 {
        app.update();
    }
    let code = r#"import { Counter } from "example.counter_js";
        return luna.world.query(Counter).map((e) => luna.world.get(e, Counter).value);"#;
    let child = call(&mut app, "script.eval", json!({ "code": code })).unwrap();
    let here = app.invoke("script.eval", json!({ "code": code })).unwrap();
    assert_eq!(child["value"], json!([4, 4, 4]), "{child}");
    assert_eq!(here["value"], json!([4]), "{here}");
}
