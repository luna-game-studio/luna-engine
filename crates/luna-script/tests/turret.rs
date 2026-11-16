//! The example turret script module: it raycasts through `luna.physics.query.v1` from a fixed
//! system and provides `game.turret.v1`, which a Rust module calls through a facade.

mod common;

use std::sync::Mutex;

use common::*;
use luna_app::{App, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState};
use luna_ecs::{Entity, EventCursor, Registry, Stage};
use luna_physics_module::{
    MotionType, PhysicsModule, RigidBody, ShapeDesc, Velocity, spawn_body, sync_in,
};
use luna_scene::Transform;
use luna_script::testing::check_script_module;
use serde_json::json;

luna_ecs::component! {
    #[derive(Default)]
    pub struct TurretRef { pub turret: u64 }
}
luna_ecs::component! {
    #[derive(Default)]
    pub struct TurretState { pub target: u64, pub shots: u32, pub cooldown: f32 }
}
luna_ecs::component! {
    #[derive(Default)]
    pub struct Reload { pub turret: u64, pub cooldown: f32 }
}
luna_ecs::component! {
    #[derive(Default)]
    pub struct Shots { pub shots: u32 }
}

luna_app::api! {
    /// Typed calls into the turret script's table.
    mod turret_api = "game.turret.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] fn state(TurretRef) -> TurretState;
        1 => #[since(0)] #[thread(exclusive)] fn reload(Reload) -> Shots;
    }
}

fn turret_app() -> App {
    let mut app = app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    luna_script::load(&mut app, "examples/turret/module.toml").unwrap();
    app
}

fn bytes<T: Copy>(v: &T) -> Vec<u8> {
    // SAFETY: plain data, read as bytes.
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }.to_vec()
}

/// A static box of half extent 1 at `at`.
fn wall(app: &mut App, at: [f32; 3]) -> Entity {
    let shape = ShapeDesc::Box {
        half_extents: [1.0; 3],
    };
    let rb = RigidBody::new(None, MotionType::Static);
    let t = Transform::from_translation(at);
    let e = spawn_body(&mut app.registry, shape, rb, t, Velocity::default()).unwrap();
    sync_in(&mut app.registry);
    e
}

/// A turret at `at` with range 20.
fn turret(app: &mut App, at: [f32; 3]) -> Entity {
    let mut t = vec![0u8; 24];
    t[..4].copy_from_slice(&20f32.to_ne_bytes());
    let transform = bytes(&Transform::from_translation(at));
    spawn(
        app,
        &[
            ("luna-scene::Transform", &transform),
            ("game.turret::Turret", &t),
        ],
    )
}

/// The turret's `(cooldown, target, shots)`.
fn turret_state(app: &App, e: Entity) -> (f32, u64, u32) {
    let b = read(app, e, "game.turret::Turret").unwrap();
    let f = |at: usize| f32::from_ne_bytes(b[at..at + 4].try_into().unwrap());
    let target = u64::from_ne_bytes(b[8..16].try_into().unwrap());
    (
        f(4),
        target,
        u32::from_ne_bytes(b[16..20].try_into().unwrap()),
    )
}

#[test]
fn the_turret_keeps_the_module_contract() {
    check_script_module(turret_app, "examples/turret").unwrap();
}

#[test]
fn a_script_raycasts_from_a_fixed_system() {
    let mut app = turret_app();
    let wall = wall(&mut app, [0.0, 1.0, 5.0]);
    let aiming = turret(&mut app, [0.0, 1.0, 0.0]);
    let idle = turret(&mut app, [10.0, 1.0, 0.0]);

    app.run_fixed(1);

    assert_eq!(state(&app, "game.turret"), Some(ModuleState::Enabled));
    assert_eq!(turret_state(&app, aiming), (1.0, wall.to_bits(), 1));
    assert_eq!(turret_state(&app, idle), (0.0, 0, 0));
    let ch = app.registry.channel_id("game.turret::Fired").unwrap();
    let mut cursor = EventCursor {
        channel: ch,
        next: 0,
    };
    let fired: Vec<Vec<u8>> = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|e| e.record.to_vec())
        .collect();
    assert_eq!(
        fired,
        [[aiming.to_bits().to_ne_bytes(), wall.to_bits().to_ne_bytes()].concat()]
    );

    // It cools down before firing again.
    app.run_fixed(1);
    let (cooldown, _, shots) = turret_state(&app, aiming);
    assert!(cooldown > 0.0 && cooldown < 1.0, "{cooldown}");
    assert_eq!(shots, 1);
}

static SEEN: Mutex<Vec<Result<TurretState, i32>>> = Mutex::new(Vec::new());

/// Reads a turret through `game.turret.v1` every update, and reloads it on request.
struct Gunner(Entity);

impl Module for Gunner {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("t.gunner", "1.0.0").uses_api("game.turret.v1", 0)
    }
    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let api = ctx.api("game.turret.v1")?;
        let turret = self.0.to_bits();
        let state_api = api.clone();
        ctx.add_system(Stage::Update, "t.gunner.look", move |w: &mut Registry| {
            let r = turret_api::state(&state_api, &*w, &TurretRef { turret });
            SEEN.lock().unwrap().push(r);
        });
        ctx.capability(
            luna_app::CapabilityDesc::new("gunner.reload", luna_app::Effects::Mutating),
            move |app, args| {
                let cooldown = args["cooldown"].as_f64().unwrap_or(0.0) as f32;
                let r = turret_api::reload(&api, &mut app.registry, &Reload { turret, cooldown });
                let shots = r.map_err(|s| luna_app::CapError::from_status(s, "reload failed"))?;
                Ok(json!({ "shots": shots.shots }))
            },
        )?;
        Ok(())
    }
}

#[test]
fn a_rust_module_calls_a_script_api_through_a_facade() {
    let mut app = turret_app();
    let wall = wall(&mut app, [0.0, 1.0, 5.0]);
    let aiming = turret(&mut app, [0.0, 1.0, 0.0]);
    app.add_module(Gunner(aiming)).unwrap();
    app.run_fixed(1);

    app.update();

    let seen = SEEN.lock().unwrap().pop().unwrap().unwrap();
    assert_eq!((seen.target, seen.shots), (wall.to_bits(), 1));
    assert!(seen.cooldown > 0.0);

    let r = app.invoke("gunner.reload", json!({ "cooldown": 0.0 }));
    assert_eq!(r, Ok(json!({ "shots": 1 })));
    assert_eq!(
        turret_state(&app, aiming).0,
        0.0,
        "the write applied when the call returned"
    );
    app.run_fixed(1);
    assert_eq!(turret_state(&app, aiming).2, 2, "it fired again");

    // A Rust caller sees the provider's thrown status.
    let api = app.api("game.turret.v1").unwrap();
    let bare = TurretRef {
        turret: wall.to_bits(),
    };
    let missing = turret_api::state(&api, &app.registry, &bare);
    assert_eq!(missing, Err(luna_abi::status::NOT_FOUND));
    assert_eq!(state(&app, "game.turret"), Some(ModuleState::Enabled));
}

#[test]
fn a_script_table_must_match_its_lock_by_the_append_only_rules() {
    let locks = std::path::Path::new("examples/turret/api");
    luna_app::testing::check_api_locks(turret_app, "game.turret", locks).unwrap();

    // The turret's table as a script that changed `reload`'s output since the lock.
    let changed = || {
        let mut app = app();
        let js = r#"
          import { api, entity, f32, record, u32 } from "luna";
          const Ref = record("game.turret.v1::TurretRef", { turret: entity });
          const State = record("game.turret.v1::TurretState", { target: entity, shots: u32, cooldown: f32 });
          const Reload = record("game.turret.v1::Reload", { turret: entity, cooldown: f32 });
          const T = api("game.turret.v1", { minor: 0 }, {
            state: { since: 0, thread: "chunk", status: ["OK", "NOT_FOUND"], input: Ref, output: State },
            reload: { since: 0, thread: "exclusive", status: ["OK", "NOT_FOUND"], input: Reload, output: State },
          });
          export function load() { api.provide(T, { state() {}, reload() {} }); }
        "#;
        script(
            &mut app,
            "game.turret",
            "provides.apis = { \"game.turret.v1\" = 0 }\n",
            js,
        )
        .unwrap();
        app
    };
    let problems = luna_app::testing::check_api_locks(changed, "game.turret", locks).unwrap_err();
    assert!(problems[0].contains("`reload` changed"), "{problems:?}");
}
