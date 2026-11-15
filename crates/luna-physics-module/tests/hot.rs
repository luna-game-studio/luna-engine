//! A hot module casts rays through `luna.physics.query.v1` from its parallel chunks.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use luna_app::App;
use luna_ecs::Entity;
use luna_physics_module::{MotionType, PhysicsModule, RigidBody, ShapeDesc, spawn_body, sync_in};
use luna_scene::Transform;

/// Builds the example raycast module and copies it with its manifest and docs to
/// `raycast.<ext>`, `raycast.luna` and `docs/`, the files the App loads; once for all tests.
fn install() -> PathBuf {
    static INSTALLED: OnceLock<PathBuf> = OnceLock::new();
    INSTALLED.get_or_init(build).clone()
}

fn build() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target_dir = workspace.join("target/hot-modules/raycast");
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .current_dir(&workspace)
        .args([
            "build",
            "-q",
            "-p",
            "luna-example-hot-raycast",
            "--target-dir",
        ])
        .arg(&target_dir)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "building the raycast module failed");
    let dir = target_dir.join("installed");
    std::fs::create_dir_all(&dir).unwrap();
    let built = target_dir.join("debug").join(format!(
        "{}luna_example_hot_raycast{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let dst = dir.join(format!("raycast.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built, &dst).unwrap();
    let source = workspace.join("examples/hot-raycast");
    std::fs::copy(source.join("raycast.luna"), dir.join("raycast.luna")).unwrap();
    let docs = dir.join("docs");
    // An earlier install's files the docs directory no longer has would be read as its own.
    let _ = std::fs::remove_dir_all(&docs);
    copy_dir(&source.join("docs"), &docs);
    dst
}

/// Copies directory `from` to `to`, its subdirectories (a docs directory's kind directories)
/// included.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for f in std::fs::read_dir(from).unwrap() {
        let f = f.unwrap().path();
        let into = to.join(f.file_name().unwrap());
        match f.is_dir() {
            true => copy_dir(&f, &into),
            false => drop(std::fs::copy(&f, into).unwrap()),
        }
    }
}

fn app() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(PhysicsModule::default()).unwrap();
    app
}

/// The `raycast::Probe` of `e`: the entity hit and the distance.
fn probe(app: &App, e: Entity) -> (u64, f32) {
    let id = app.registry.component_id_by_name("raycast::Probe").unwrap();
    let p = app.registry.get_raw(e, id).unwrap();
    // SAFETY: a probe is 3 + 1 f32 then a u64.
    unsafe {
        (
            (p.add(16) as *const u64).read_unaligned(),
            (p.add(12) as *const f32).read_unaligned(),
        )
    }
}

#[test]
fn a_hot_module_raycasts_from_its_chunks() {
    let mut app = app();
    let floor = ShapeDesc::Box {
        half_extents: [50.0, 0.5, 50.0],
    };
    let t = Transform::from_translation([0.0, -0.5, 0.0]);
    let rb = RigidBody::new(None, MotionType::Static);
    let ground = spawn_body(&mut app.registry, floor, rb, t, Default::default()).unwrap();
    sync_in(&mut app.registry);
    app.load_hot_module(install()).unwrap();

    let id = app.registry.component_id_by_name("raycast::Probe").unwrap();
    let probes: Vec<Entity> = (0..300)
        .map(|i| {
            let mut bytes = [0u8; 24];
            let origin = [(i % 20) as f32 - 10.0, 2.0 + (i / 20) as f32, 0.0];
            for (k, v) in origin.iter().enumerate() {
                bytes[4 * k..4 * k + 4].copy_from_slice(&v.to_ne_bytes());
            }
            app.registry.spawn_raw(&[(id, &bytes)]).unwrap()
        })
        .collect();
    app.update();
    for (i, &p) in probes.iter().enumerate() {
        let (hit, distance) = probe(&app, p);
        assert_eq!(hit, ground.to_bits(), "probe {i}");
        assert!(
            (distance - (2.0 + (i / 20) as f32)).abs() < 1e-3,
            "probe {i}"
        );
    }
}

#[test]
fn the_raycast_module_documents_everything_it_registers() {
    let path = install();
    let make_app = || {
        let mut app = app();
        app.load_hot_module(&path).unwrap();
        app
    };
    luna_app::testing::check_docs(make_app, "raycast").unwrap();
}

#[test]
fn json_descriptors_carry_hints_both_ways() {
    let mut app = app();
    app.load_hot_module(install()).unwrap();
    let list = app
        .invoke("ecs.component.list", serde_json::json!({}))
        .unwrap();
    let components = list["components"].as_array().unwrap();
    let probe = components.iter().find(|c| c["name"] == "raycast::Probe");
    let fields = probe.unwrap()["fields"].as_array().unwrap();
    let hints: Vec<_> = fields.iter().map(|f| f["hint"].clone()).collect();
    let m = serde_json::json!({ "unit": "m" });
    assert_eq!(hints, [m.clone(), m, serde_json::Value::Null]);
}
