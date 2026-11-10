//! Writes what editors need to type-check the script modules in `<dir>`: `types/luna.d.ts`,
//! `types/<module>.d.ts` for every module of the App and a `tsconfig.json` mapping each module
//! name to its declarations.
//!
//! `cargo run -p luna-script --example luna-script-types -- <dir>`
//!
//! The App here is the script host, `luna.scene`, `luna.physics` and every script module in
//! `<dir>` (a `<stem>.luna` beside its `<stem>.ts` or `<stem>.js`); a game writes the same files
//! from its own App with `luna_script::declarations`.

use std::fs;
use std::path::{Path, PathBuf};

use luna_app::App;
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
        } else if p.extension().is_some_and(|e| e == "luna")
            && ["ts", "js"].iter().any(|e| p.with_extension(e).is_file())
        {
            out.push(p);
        }
    }
}

fn main() {
    let Some(dir) = std::env::args().nth(1) else {
        eprintln!("usage: luna-script-types <dir>");
        std::process::exit(2);
    };
    let dir = Path::new(&dir);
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

    let types = dir.join("types");
    fs::create_dir_all(&types).expect("create the types directory");
    let mut paths = serde_json::Map::new();
    for (file, text) in luna_script::declarations(&mut app) {
        fs::write(types.join(&file), text).expect("write a declaration file");
        let module = file.trim_end_matches(".d.ts").to_string();
        paths.insert(module, json!([format!("./types/{file}")]));
    }
    let modules = paths.len();
    let tsconfig = json!({
        "compilerOptions": {
            "target": "ES2022",
            "module": "ES2022",
            "moduleResolution": "bundler",
            "allowImportingTsExtensions": true,
            "strict": true,
            "noEmit": true,
            "types": [],
            "paths": paths,
        },
        "include": ["**/*.ts"],
        "exclude": ["types"],
    });
    let text = serde_json::to_string_pretty(&tsconfig).expect("JSON serializes") + "\n";
    fs::write(dir.join("tsconfig.json"), text).expect("write tsconfig.json");
    let at = dir.join("tsconfig.json");
    println!("wrote {} and {modules} declaration files", at.display());
}
