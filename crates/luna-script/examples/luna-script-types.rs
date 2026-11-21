//! Writes what editors need to complete the script modules in `<dir>`: `types/luna.d.ts`,
//! `types/<module>.d.ts` for every module of the App, `types/lib.luna.d.ts` and
//! `types/tsconfig.json`, which maps each module name to its declarations, and a
//! `jsconfig.json` that extends it with the JavaScript: completion only (`checkJs` off), and
//! `noEmit`, so a `tsc -p` over it writes nothing beside a file of the author's.
//!
//! `cargo run -p luna-script --example luna-script-types -- <dir>`
//!
//! The App here is the script host, `luna.scene`, `luna.physics` and every script module in
//! `<dir>` (a `luna.module` whose `[module]` table names a `script`); a
//! game writes the same files from its own App with `luna_script::declarations`.

use std::fs;
use std::path::{Path, PathBuf};

use luna_app::{App, ModuleManifest, builtin_tags};
use serde_json::json;

/// The manifests of the script modules under `dir`.
fn manifests(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            manifests(&p, out);
        } else if p.file_name().is_some_and(|n| n == "luna.module") {
            // Let the load report a manifest that does not read.
            let text = fs::read_to_string(&p).unwrap_or_default();
            if !matches!(ModuleManifest::from_text(&text, &builtin_tags()), Ok(m) if m.script.is_none())
            {
                out.push(p);
            }
        }
    }
}

/// Loads the scene and physics modules and the script modules under `dir`.
pub fn app(dir: &Path) -> App {
    let mut app = App::new();
    app.add_module(luna_script::ScriptHost).unwrap();
    app.add_module(luna_scene::SceneModule).unwrap();
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
    let mut found = Vec::new();
    manifests(dir, &mut found);
    for manifest in found {
        if let Err(e) = luna_script::load(&mut app, &manifest) {
            eprintln!("{}: {e}", manifest.display());
        }
    }
    app
}

#[allow(
    dead_code,
    reason = "the declarations test includes this file for `app`"
)]
fn main() {
    let Some(dir) = std::env::args().nth(1) else {
        eprintln!("usage: luna-script-types <dir>");
        std::process::exit(2);
    };
    let dir = Path::new(&dir);
    let mut app = app(dir);

    let types = dir.join("types");
    let mut modules = 0;
    for (file, text) in luna_script::declarations(&mut app) {
        let at = types.join(&file);
        fs::create_dir_all(at.parent().unwrap()).expect("create the types directory");
        fs::write(at, text).expect("write a declaration file");
        modules += usize::from(file.ends_with(".d.ts") && file != "lib.luna.d.ts");
    }
    // The JavaScript below `dir`, completed from the declarations' own settings.
    let jsconfig = json!({
        "extends": "./types/tsconfig.json",
        "compilerOptions": { "checkJs": false, "noEmit": true },
        "include": ["**/*.js"],
        "exclude": ["types"],
    });
    let text = serde_json::to_string_pretty(&jsconfig).expect("JSON serializes") + "\n";
    let at = dir.join("jsconfig.json");
    fs::write(&at, text).expect("write jsconfig.json");
    println!("wrote {} and {modules} declaration files", at.display());
}
