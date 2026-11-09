#![allow(dead_code)]

use luna_app::{App, ModuleError, ModuleState};
use luna_ecs::{ComponentId, Entity};
use luna_script::{ScriptHost, ScriptSettings, TRUST_NONE};
use serde_json::{Value, json};

/// An App with the script host.
pub fn app() -> App {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    app
}

/// An App whose script host sandboxes every script module.
pub fn sandboxed_app() -> App {
    let mut app = app();
    let e = app.world.find_singleton(luna_script::MODULE).unwrap();
    app.world.get_mut::<ScriptSettings>(e).unwrap().trust = TRUST_NONE;
    app
}

/// Adds script module `name` with `main.js` as its entry and `extra` appended to its manifest.
pub fn script(app: &mut App, name: &str, extra: &str, js: &str) -> Result<String, ModuleError> {
    let manifest = format!("name = \"{name}\"\nversion = \"0.1.0\"\n{extra}");
    luna_script::load_files(app, &manifest, "main.js", [("main.js", js)])
}

/// Adds script module `name` with the TypeScript `main.ts` as its entry.
pub fn ts(app: &mut App, name: &str, extra: &str, code: &str) -> Result<String, ModuleError> {
    let manifest = format!("name = \"{name}\"\nversion = \"0.1.0\"\n{extra}");
    luna_script::load_files(app, &manifest, "main.ts", [("main.ts", code)])
}

pub fn id(app: &App, component: &str) -> ComponentId {
    app.world
        .component_id_by_name(component)
        .unwrap_or_else(|| panic!("no component `{component}`"))
}

/// Spawns an entity with the components' bytes.
pub fn spawn(app: &mut App, parts: &[(&str, &[u8])]) -> Entity {
    let parts: Vec<_> = parts.iter().map(|(n, b)| (id(app, n), *b)).collect();
    app.world.spawn_raw(&parts).unwrap()
}

/// The bytes of `e`'s `component`, if it has one.
pub fn read(app: &App, e: Entity, component: &str) -> Option<Vec<u8>> {
    let c = id(app, component);
    let size = app.world.component_desc(c).unwrap().size as usize;
    let p = app.world.get_raw(e, c)?;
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
