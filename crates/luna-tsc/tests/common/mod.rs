//! Runs a script module in each form: interpreted (QuickJS-NG with `luna.math`, as every
//! interpreted run of a module that ships compiled), compiled (with its library linked) and
//! through the typed tier.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use luna_app::{App, ModuleState};
use luna_ecs::Entity;
use luna_script::testing::{Jit, with_jit};
use luna_script::{Library, ScriptHost};
use serde_json::{Value, json};

/// Builds the library of module `name` whose only file is `source`; the build's error names
/// the emitted Rust's.
pub fn build(name: &str, source: &str) -> Result<luna_tsc::testing::Built, String> {
    let module = luna_tsc::Module {
        name: name.into(),
        files: vec![("main.ts".into(), source.into())],
        contracts: Vec::new(),
        provides: Vec::new(),
    };
    luna_tsc::testing::build(&module, &manifest(name))
}

pub fn manifest(name: &str) -> String {
    format!("[module {name}]\nversion = \"0.1.0\"\n")
}

/// The engine the interpreted form of a module runs on, as `script.list` names it.
pub fn reference_backend() -> String {
    let mut app = app("t.reference", "export function load() {}\n", None);
    let list = app.invoke("script.list", json!({})).unwrap();
    list["scripts"][0]["backend"].as_str().unwrap().to_string()
}

/// The form a module runs in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Run<'a> {
    /// On QuickJS-NG with `luna.math`.
    Interpreted,
    /// With this library linked.
    Library(&'a Path),
    /// With the typed tier's code linked by the end of the load.
    Tier,
}

impl Run<'_> {
    pub fn name(self) -> &'static str {
        match self {
            Run::Interpreted => "interpreted",
            Run::Library(_) => "compiled",
            Run::Tier => "typed tier",
        }
    }
}

/// An App running module `name` of `source`: with `library` linked, or interpreted with
/// `luna.math` when it is `None`.
pub fn app(name: &str, source: &str, library: Option<&Path>) -> App {
    app_in(name, source, library.map_or(Run::Interpreted, Run::Library))
}

/// An App running module `name` of `source` in `form`.
pub fn app_in(name: &str, source: &str, form: Run) -> App {
    let mut app = App::new();
    app.add_module(ScriptHost).unwrap();
    // A library named for the module makes its interpreted runs use luna.math; one that does
    // not open leaves it interpreted.
    let lib = match form {
        Run::Library(l) => l.to_path_buf(),
        _ => PathBuf::from("no-library-for-the-interpreted-form"),
    };
    luna_script::add_library(&mut app, name, Library::File(lib));
    let jit = if form == Run::Tier {
        Jit::Wait
    } else {
        Jit::Off
    };
    with_jit(jit, || {
        luna_script::load_files(&mut app, &manifest(name), "main.ts", [("main.ts", source)])
            .unwrap_or_else(|e| panic!("loading `{name}`: {e}\n{source}"))
    });
    // A tier that compiles nothing leaves the module interpreted: not the form asked for.
    let failures = luna_script::testing::jit_failures();
    assert!(failures.is_empty(), "{failures:?}\n{source}");
    app
}

/// Spawns an entity with the components' bytes, by component name.
pub fn spawn(app: &mut App, parts: &[(String, Vec<u8>)]) -> Entity {
    let parts: Vec<_> = parts
        .iter()
        .map(|(n, b)| {
            let id = app.registry.component_id_by_name(n);
            (
                id.unwrap_or_else(|| panic!("no component `{n}`")),
                b.as_slice(),
            )
        })
        .collect();
    app.registry.spawn_raw(&parts).unwrap()
}

/// The bytes of `e`'s component `name`, if it has one.
pub fn read(app: &App, e: Entity, name: &str) -> Option<Vec<u8>> {
    let c = app.registry.component_id_by_name(name)?;
    let size = app.registry.component_desc(c)?.size as usize;
    let p = app.registry.get_raw(e, c)?;
    // SAFETY: the row holds `size` bytes of the component.
    Some(unsafe { std::slice::from_raw_parts(p, size) }.to_vec())
}

/// The module's state and the first two lines of its last error: the message and the
/// position it names first (the interpreter's stack below them is its own).
pub fn fault(app: &mut App, name: &str) -> (Option<ModuleState>, String) {
    let list = app.invoke("script.list", json!({})).unwrap();
    let scripts = list["scripts"].as_array().cloned().unwrap_or_default();
    let error = scripts
        .iter()
        .find(|s| s["name"] == name)
        .and_then(|s| s["error"].as_str())
        .unwrap_or_default();
    (app.module_state(name), first_lines(error))
}

pub fn first_lines(text: &str) -> String {
    text.lines().take(2).collect::<Vec<_>>().join("\n")
}

/// A capability's result as both forms must give it: the value, or the error's first lines.
pub fn result(r: Result<Value, luna_app::CapError>) -> String {
    match r {
        Ok(v) => format!("ok {v}"),
        Err(e) => format!("error {}", first_lines(&e.to_string())),
    }
}

/// The Registry's bytes with its channels (the events), without the script host's blobs that
/// name the form.
pub fn snapshot(app: &mut App) -> Vec<u8> {
    if let Some(host) = app.registry.find_singleton(luna_script::MODULE) {
        for name in [luna_script::SCRIPTS, luna_script::LIBRARIES] {
            if let Some(b) = app.registry.blob_id(name) {
                app.registry.set_blob(host, b, Vec::new());
            }
        }
    }
    app.registry.snapshot(true)
}
