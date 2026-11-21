#![allow(dead_code, unused_imports)]

mod counter;

pub use counter::*;

use luna_app::{App, ModuleError, ModuleState};
use luna_ecs::{ComponentId, Entity};
use luna_script::{ScriptHost, ScriptSettings, TRUST_NONE};
use serde_json::{Value, json};

pub fn app() -> App {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    app
}

/// An App whose script host sandboxes every script module.
pub fn sandboxed_app() -> App {
    let mut app = app();
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    app.registry.get_mut::<ScriptSettings>(e).unwrap().trust = TRUST_NONE;
    app
}

/// Lets agents run `script.eval` on `app`, and its sandboxed script modules compile code from
/// strings.
pub fn enable_eval(app: &mut App) {
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    app.registry.get_mut::<ScriptSettings>(e).unwrap().eval = 1;
}

/// An App with the script host that runs `script.eval`.
pub fn eval_app() -> App {
    let mut app = app();
    enable_eval(&mut app);
    app
}

/// Sets the policy's eval grants, the most any `script.eval` gets.
pub fn set_eval_grants(app: &mut App, grants: Value) {
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    let b = app.registry.blob_id(luna_script::EVAL_GRANTS).unwrap();
    app.registry.set_blob(e, b, grants.to_string().into_bytes());
}

/// Adds script module `name` with `main.js` as its entry and `extra` appended to its manifest.
pub fn script(app: &mut App, name: &str, extra: &str, js: &str) -> Result<String, ModuleError> {
    script_with(app, name, extra, js, &[])
}

/// Adds a script with additional files, by path relative to the module's directory.
pub fn script_with(
    app: &mut App,
    name: &str,
    extra: &str,
    js: &str,
    files: &[(&str, &str)],
) -> Result<String, ModuleError> {
    let manifest = format!("[module]\nname = \"{name}\"\nversion = \"0.1.0\"\n{extra}");
    load_toml(
        app,
        &manifest,
        "main.js",
        files.iter().copied().chain([("main.js", js)]),
    )
}

/// The JSON form of manifest `toml`, with `entry` as its `script`.
pub fn manifest_json(toml: &str, entry: &str) -> String {
    let toml = toml.replacen(
        "[module]\n",
        &format!("[module]\nscript = \"{entry}\"\n"),
        1,
    );
    luna_data::json::write(&luna_data::toml::parse(&toml).unwrap())
}

/// Adds the script module of manifest `toml` from `files`, with `entry` as its `script`.
pub fn load_toml<'a>(
    app: &mut App,
    toml: &str,
    entry: &str,
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<String, ModuleError> {
    luna_script::load_files(app, &manifest_json(toml, entry), files)
}

/// Writes manifest `toml`, with `entry` as its `script`, as `luna.module` in `dir`; returns
/// its path.
pub fn write_manifest(dir: &std::path::Path, toml: &str, entry: &str) -> std::path::PathBuf {
    let toml = toml.replacen(
        "[module]\n",
        &format!("[module]\nscript = \"{entry}\"\n"),
        1,
    );
    let path = dir.join("luna.module");
    std::fs::write(&path, toml).unwrap();
    path
}

/// Builds the hot counter example as a shared library and copies it with its manifest and
/// docs to `target/hot-modules/tests/<test>/`; returns the library's path there.
pub fn counter_library(test: &str) -> std::path::PathBuf {
    use std::path::Path;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = root.join("target/hot-modules/default");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = std::process::Command::new(cargo)
        .current_dir(&root)
        .args([
            "build",
            "-q",
            "-p",
            "luna-example-hot-counter",
            "--target-dir",
        ])
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "building the counter module failed");
    let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let built = target.join(format!("debug/{prefix}luna_example_hot_counter{suffix}"));
    let dir = root.join("target/hot-modules/tests").join(test);
    let crate_dir = root.join("examples/hot-counter");
    std::fs::create_dir_all(&dir).unwrap();
    let lib = dir.join(format!("counter.{}", std::env::consts::DLL_EXTENSION));
    std::fs::copy(built, &lib).unwrap();
    std::fs::copy(crate_dir.join("luna.module"), dir.join("luna.module")).unwrap();
    luna_app::testing::install_docs(&crate_dir.join("docs"), &dir.join("docs"));
    lib
}

/// Adds script module `name` with the TypeScript file `main.ts` as its entry, which luna does
/// not load.
pub fn ts(app: &mut App, name: &str, extra: &str, code: &str) -> Result<String, ModuleError> {
    let manifest = format!("[module]\nname = \"{name}\"\nversion = \"0.1.0\"\n{extra}");
    load_toml(app, &manifest, "main.ts", [("main.ts", code)])
}

pub fn id(app: &App, component: &str) -> ComponentId {
    app.registry
        .component_id_by_name(component)
        .unwrap_or_else(|| panic!("no component `{component}`"))
}

/// Spawns an entity with the components' bytes.
pub fn spawn(app: &mut App, parts: &[(&str, &[u8])]) -> Entity {
    let parts: Vec<_> = parts.iter().map(|(n, b)| (id(app, n), *b)).collect();
    app.registry.spawn_raw(&parts).unwrap()
}

/// The bytes of `e`'s `component`, if it has one.
pub fn read(app: &App, e: Entity, component: &str) -> Option<Vec<u8>> {
    let c = id(app, component);
    let size = app.registry.component_desc(c).unwrap().size as usize;
    let p = app.registry.get_raw(e, c)?;
    // SAFETY: the row holds `size` bytes of the component.
    Some(unsafe { std::slice::from_raw_parts(p, size) }.to_vec())
}

pub fn u32_of(app: &App, e: Entity, component: &str) -> Option<u32> {
    read(app, e, component).map(|b| u32::from_ne_bytes(b[..4].try_into().unwrap()))
}

pub fn state(app: &App, name: &str) -> Option<ModuleState> {
    app.module_state(name)
}

/// The `script.list` entry of module `name`.
pub fn listed(app: &mut App, name: &str) -> Value {
    let list = app.invoke("script.list", json!({})).unwrap();
    let scripts = list["scripts"].as_array().unwrap();
    let found = scripts.iter().find(|s| s["name"] == name);
    found
        .cloned()
        .unwrap_or_else(|| panic!("`{name}` is not listed: {list}"))
}

/// The module's last error as `script.list` shows it.
pub fn error(app: &mut App, name: &str) -> String {
    listed(app, name)["error"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

pub const COUNTER: &str = "../../examples/demo/assets/modules/counter";

pub type MakeApp = fn() -> App;

pub fn counter_app() -> App {
    let mut app = app();
    luna_script::load(&mut app, format!("{COUNTER}/luna.module")).unwrap();
    app
}

pub fn orbit_app() -> App {
    let mut app = app();
    luna_script::load(&mut app, "examples/orbit/luna.module").unwrap();
    app
}

pub fn spin_app() -> App {
    let mut app = eval_app();
    app.add_module(luna_scene::SceneModule).unwrap();
    luna_script::load(&mut app, "examples/guide/luna.module").unwrap();
    app
}

pub fn turret_app() -> App {
    let mut app = app();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    luna_script::load(&mut app, "examples/turret/luna.module").unwrap();
    app
}

/// The example script modules: the App each loads in, and its directory.
pub fn example_modules() -> [(MakeApp, &'static str); 4] {
    [
        (counter_app, COUNTER),
        (orbit_app, "examples/orbit"),
        (spin_app, "examples/guide"),
        (turret_app, "examples/turret"),
    ]
}

/// `n` as base64 VLQ.
pub fn vlq(n: i64) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut v = if n < 0 { (-n << 1) | 1 } else { n << 1 };
    let mut out = String::new();
    loop {
        let mut d = v & 31;
        v >>= 5;
        if v > 0 {
            d |= 32;
        }
        out.push(DIGITS[d as usize] as char);
        if v == 0 {
            return out;
        }
    }
}

/// A source map of `js` to `source`, each character of line `l` from line `l + down` at the
/// same column, as a tool that moved the code down would write.
pub fn moved_down(js: &str, source: &str, down: i64) -> String {
    let (mut lines, mut previous) = (Vec::new(), (0i64, 0i64));
    for (l, line) in js.lines().enumerate() {
        let mut segments = Vec::new();
        let mut col = 0i64;
        for c in 0..line.chars().count() as i64 {
            let (to_line, to_col) = (l as i64 + down, c);
            segments.push(format!(
                "{}A{}{}",
                vlq(c - col),
                vlq(to_line - previous.0),
                vlq(to_col - previous.1)
            ));
            (col, previous) = (c, (to_line, to_col));
        }
        lines.push(segments.join(","));
    }
    format!(
        r#"{{"version":3,"sources":["{source}"],"names":[],"mappings":"{}"}}"#,
        lines.join(";")
    )
}
