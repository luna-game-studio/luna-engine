//! One behaviour, five implementations of module `game.combat`: the static Rust module, the hot
//! module, a C program, an agent working through the MCP bridge and the TypeScript script module
//! all pass [`damage_zone_behaviour`], which only uses capabilities: it loads scenes, steps physics and
//! reads and writes the Registry through `script.eval`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

use luna_agent_link::AgentLink;
use luna_app::App;
use luna_mcp::link::{EngineLink, LinkConfig};
use luna_mcp::server::Bridge;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

const ZONE: &str = include_str!("../damage_zone.scene.toml");

/// An entity file's TOML as the JSON `scene.load` takes.
fn json_of(text: &str) -> Value {
    luna_data::toml::parse(text).unwrap().to_json()
}

/// A body floating at `x` on the ground plane with 100 health, tagged with `tags`.
fn creature(x: f32, tags: &[u32]) -> Value {
    let mut ids = [0u32; 15];
    ids[..tags.len()].copy_from_slice(tags);
    json!({
        "scene": {
            "Health": { "current": 100, "max": 100 },
            "Tags": { "count": tags.len(), "ids": ids },
            "RigidBody": { "shape": "&body_shape", "gravity_factor": 0, "allow_sleeping": false },
            "Transform": { "translation": [x, 0, 0] },
        },
        "entity": [{ "name": "body_shape", "shape": { "kind": "sphere", "radius": 0.5 } }],
    })
}

/// Runs JavaScript through `script.eval` and returns its value.
fn eval(invoke: &mut dyn FnMut(&str, Value) -> Value, code: &str) -> Value {
    invoke("script.eval", json!({ "code": code }))["value"].take()
}

/// A 4 x 2 x 4 zone dealing 5 damage every half second hurts the damageable creature inside it
/// twice in a second, and leaves alone an untagged creature inside it and a damageable one
/// outside it.
fn damage_zone_behaviour(invoke: &mut dyn FnMut(&str, Value) -> Value) {
    // Requests served between frames must not advance the simulation; physics.step does.
    let damageable = eval(
        invoke,
        r#"
        import { FixedTime } from "luna.core";
        luna.registry.set(luna.registry.singleton("luna.core"), FixedTime, { paused: true });
        return luna.registry.symbol("combat.damageable");
        "#,
    );
    let damageable = damageable.as_u64().expect("a symbol id") as u32;

    let mut load = |scene: Value| invoke("scene.load", json!({ "scene": scene }))["root"].clone();
    let zone = load(json_of(ZONE));
    let victim = load(creature(0.0, &[damageable]));
    let untagged = load(creature(1.0, &[]));
    let outside = load(creature(10.0, &[damageable]));

    // One second at 60 Hz plus the step whose physics reports the creatures inside.
    invoke("physics.step", json!({ "steps": 61 }));

    let read = format!(
        r#"
        import {{ Health, HitEvent }} from "game.combat";
        const health = [{victim}, {untagged}, {outside}].map((e) => luna.registry.get(e, Health).current);
        const events = luna.registry.events(HitEvent, 0);
        const hits = [];
        for (let i = 0; i < events.len; i++) {{
          hits.push([events.target(i), events.source(i), events.amount(i), events.health(i)]);
        }}
        return {{ health, hits }};
        "#
    );
    let got = eval(invoke, &read);
    assert_eq!(got["health"], json!([90, 100, 100]), "{got}");
    let [victim, zone] = [victim, zone].map(|e| e.as_u64().unwrap());
    assert_eq!(
        got["hits"],
        json!([[victim, zone, 5, 95], [victim, zone, 5, 90]])
    );
}

/// An App with the engine modules the combat module requires, and the script host with eval on.
fn engine() -> App {
    let mut app = App::new();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_logic::LogicModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    app.add_module(luna_script::ScriptHost).unwrap();
    let host = app.registry.find_singleton(luna_script::MODULE).unwrap();
    let settings = app.registry.get_mut::<luna_script::ScriptSettings>(host);
    let settings = settings.unwrap();
    settings.eval = 1;
    // A saved script file reloads `game.combat` while a debug build runs.
    settings.watch_ms = if cfg!(debug_assertions) { 250 } else { 0 };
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

/// `v` with every number as a float: a float field written `1` reads back as `1.0`.
fn numbers(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(xs) => Value::Array(xs.into_iter().map(numbers).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, numbers(v))).collect()),
        v => v,
    }
}

#[test]
fn text_to_binary_to_text_gives_the_same_text() {
    let example = "docs/design/assets-examples/modules/combat/damage_zone.scene.toml";
    let example = std::fs::read_to_string(workspace().join(example)).unwrap();
    assert_eq!(ZONE, example, "the zone is the design's example");
    let mut app = engine();
    app.add_module(luna_example_gameplay::CombatModule).unwrap();
    let root = app
        .invoke("scene.load", json!({ "scene": json_of(ZONE) }))
        .unwrap();
    let saved = app
        .invoke("scene.save", json!({ "root": root["root"] }))
        .unwrap();
    assert_eq!(numbers(saved), numbers(json_of(ZONE)));
}

/// The TypeScript script module's manifest.
const SCRIPT: &str = "scripts/combat/combat.luna";

fn script_app() -> App {
    let mut app = engine();
    luna_script::load(&mut app, SCRIPT).unwrap();
    app
}

#[test]
fn the_script_module_passes_the_damage_zone_behaviour_on_every_backend() {
    for backend in luna_script::testing::backends() {
        luna_script::testing::with_backend(backend, || through_app(script_app()));
    }
}

#[test]
fn the_script_module_keeps_the_module_contract_and_passes_its_tests() {
    luna_script::testing::check_script_module(script_app, "scripts/combat").unwrap();
}

#[test]
fn the_gameplay_behaviour_test_passes_with_game_combat_compiled() {
    let built = luna_script::testing::build_library(script_app, "scripts/combat").unwrap();
    // Registration (`load`) runs interpreted by rule; both systems compile.
    let report = built.output.report.json();
    assert_eq!(
        (report["compiled"].clone(), report["interpreted"].clone()),
        (json!(2), json!(1)),
        "{report:#}"
    );
    let mut app = engine();
    let library = luna_script::Library::File(built.library);
    luna_script::add_library(&mut app, "game.combat", library);
    luna_script::load(&mut app, SCRIPT).unwrap();
    let before = luna_script::testing::compiled_calls();
    through_app(app);
    assert!(luna_script::testing::compiled_calls() > before);
}

#[test]
fn the_gameplay_behaviour_test_passes_with_game_combat_through_the_typed_tier() {
    use luna_script::testing::{Jit, compiled_calls, with_jit};
    // A build without the typed tier has nothing to run it with: the test is for builds with
    // it (`--features luna-script/jit`, or the workspace's tests).
    if !luna_script::testing::TIER {
        return;
    }
    with_jit(Jit::Wait, || {
        let mut app = script_app();
        let d = app.invoke("script.describe", json!({ "module": "game.combat" }));
        let d = d.unwrap();
        // Registration (`load`) runs interpreted by rule; both systems run their code.
        let forms: Vec<(String, String)> = (d["functions"].as_array().unwrap().iter())
            .map(|f| {
                (
                    f["key"].as_str().unwrap().into(),
                    f["form"].as_str().unwrap().into(),
                )
            })
            .collect();
        let jit = forms.iter().filter(|f| f.1 == "jit").count();
        let load = forms.iter().filter(|f| f.0.ends_with("#load")).count();
        assert_eq!((jit, load, forms.len()), (2, 1, 3), "{forms:#?}");
        let before = compiled_calls();
        through_app(app);
        assert!(compiled_calls() > before);
    });
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Builds the hot combat module and installs it with its manifest as `combat.<ext>` in
/// directory `dir`; returns the installed file.
fn install_hot(dir: &str) -> PathBuf {
    let target_dir = workspace().join("target/hot-modules/gameplay");
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(workspace())
        .args([
            "build",
            "-q",
            "-p",
            "luna-example-hot-gameplay",
            "--target-dir",
        ])
        .arg(&target_dir);
    let built = cmd.status().expect("cargo runs");
    assert!(built.success(), "building the hot module failed");
    let built = target_dir.join("debug").join(format!(
        "{}luna_example_hot_gameplay{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    let dir = target_dir.join("installed").join(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let module = dir.join(format!("combat.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built, &module).unwrap();
    let manifest = workspace().join("examples/hot-gameplay/combat.luna");
    std::fs::copy(manifest, module.with_extension("luna")).unwrap();
    let docs = workspace().join("examples/hot-gameplay/docs");
    luna_app::testing::install_docs(&docs, &dir.join("docs"));
    module
}

#[test]
fn the_native_hot_module_passes_the_damage_zone_behaviour() {
    let mut app = engine();
    app.load_hot_module(install_hot("native")).unwrap();
    through_app(app);
}

/// An agent's side of the MCP bridge: tool calls go out while `pump` lets the engine serve them.
struct Agent {
    rt: Runtime,
    bridge: Arc<Bridge>,
}

impl Agent {
    fn new() -> Agent {
        let rt = Runtime::new().unwrap();
        let config = LinkConfig {
            port: 0,
            ..LinkConfig::default()
        };
        let link = rt.block_on(EngineLink::bind(config)).unwrap();
        let bridge = Arc::new(Bridge::new(link));
        Agent { rt, bridge }
    }

    fn port(&self) -> u16 {
        self.bridge.link().local_addr().port()
    }

    #[allow(clippy::disallowed_methods, reason = "a timeout on a socket wait")]
    fn wait_for_engine(&self, pump: &mut dyn FnMut()) {
        let start = Instant::now();
        while self.bridge.link().catalog().is_none() {
            assert!(start.elapsed() < LONG, "no engine connected to the bridge");
            pump();
        }
    }

    /// Calls MCP tool `luna_invoke` and returns the capability's result.
    #[allow(clippy::disallowed_methods, reason = "a timeout on a socket wait")]
    fn invoke(&self, id: &str, args: Value, pump: &mut dyn FnMut()) -> Value {
        let bridge = self.bridge.clone();
        let call = json!({ "id": id, "args": args });
        let task = self
            .rt
            .spawn(async move { bridge.call("luna_invoke", call).await });
        let start = Instant::now();
        while !task.is_finished() {
            assert!(start.elapsed() < LONG, "{id}: no answer");
            pump();
        }
        let result = self.rt.block_on(task).unwrap().unwrap();
        assert_ne!(
            result.is_error,
            Some(true),
            "{id} {args}: {:?}",
            result.content
        );
        result.structured_content.unwrap_or(Value::Null)
    }
}

const LONG: Duration = Duration::from_secs(30);

fn nap() {
    std::thread::sleep(Duration::from_millis(1));
}

/// Kills the engine process when the test ends, passed or not.
struct Engine(Child);

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_c_program_passes_the_damage_zone_behaviour() {
    if Command::new("cc").arg("--version").output().is_err() {
        eprintln!("skipping: no C compiler (`cc`) found");
        return;
    }
    let capi = workspace().join("crates/luna-capi");
    // Integration tests run from target/<profile>/deps, next to the luna-capi cdylib.
    let lib_dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let exe = Path::new(env!("CARGO_TARGET_TMPDIR")).join("luna_gameplay");
    let built = Command::new("cc")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-o"])
        .arg(&exe)
        .arg(capi.join("tests/c/gameplay.c"))
        .arg("-I")
        .arg(capi.join("include"))
        .arg("-L")
        .arg(&lib_dir)
        .arg(format!("-Wl,-rpath,{}", lib_dir.display()))
        .arg("-lluna_capi")
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&built.stderr);
    assert!(built.status.success(), "cc failed:\n{errors}");

    let agent = Agent::new();
    let _engine = Engine(
        Command::new(&exe)
            .arg(agent.port().to_string())
            .env("LD_LIBRARY_PATH", &lib_dir)
            .spawn()
            .unwrap(),
    );
    agent.wait_for_engine(&mut nap);
    damage_zone_behaviour(&mut |id, args| agent.invoke(id, args, &mut nap));
}

#[test]
fn an_agent_with_the_hot_module_passes_the_damage_zone_behaviour() {
    let agent = Agent::new();
    let mut app = engine();
    app.add_module(AgentLink { port: agent.port() }).unwrap();
    let mut pump = || {
        app.update();
        nap();
    };
    agent.wait_for_engine(&mut pump);
    let module = install_hot("agent");
    let path = module.to_str().unwrap();
    let loaded = agent.invoke("module.load", json!({ "path": path }), &mut pump);
    assert_eq!(loaded["state"], "enabled", "{loaded}");
    damage_zone_behaviour(&mut |id, args| agent.invoke(id, args, &mut pump));
}

#[test]
fn the_static_module_keeps_the_module_contract() {
    let make = || {
        let mut app = engine();
        app.add_module(luna_example_gameplay::CombatModule).unwrap();
        app
    };
    luna_app::testing::check_module(make, "game.combat").unwrap();
}

#[test]
fn the_static_module_documents_everything_it_registers() {
    let make = || {
        let mut app = engine();
        app.add_module(luna_example_gameplay::CombatModule).unwrap();
        app
    };
    luna_app::testing::check_docs(make, "game.combat").unwrap();
}

#[test]
fn the_hot_module_documents_everything_it_registers() {
    let path = install_hot("docs");
    let make = || {
        let mut app = engine();
        app.load_hot_module(&path).unwrap();
        app
    };
    luna_app::testing::check_docs(make, "game.combat").unwrap();
}

#[test]
fn every_code_block_of_the_gameplay_guide_is_an_excerpt_of_the_examples() {
    let read = |p: &str| std::fs::read_to_string(workspace().join(p)).unwrap();
    let sources = [
        "examples/gameplay/src/lib.rs",
        "examples/gameplay/tests/behaviour.rs",
        "examples/gameplay/damage_zone.scene.toml",
        "examples/hot-gameplay/src/lib.rs",
        "examples/hot-gameplay/combat.luna",
        "examples/gameplay/scripts/combat/combat.luna",
        "examples/gameplay/scripts/combat/combat.js",
        "crates/luna-capi/tests/c/gameplay.c",
    ]
    .map(read);
    let guide = read("docs/guides/gameplay.md");
    let fence = "`".repeat(3);
    let mut checked = 0;
    for block in guide.split(&fence).skip(1).step_by(2) {
        let (lang, code) = block.split_once('\n').unwrap();
        if lang == "text" {
            continue;
        }
        assert!(
            sources.iter().any(|s| s.contains(code.trim_end())),
            "a {lang} block of the guide is not in the examples:\n{code}"
        );
        checked += 1;
    }
    assert!(checked >= 10, "only {checked} code blocks found");
}
