//! JavaScript as other tools emit it: a module built by `tsc`, esbuild or a bundler types and
//! compiles as the TypeScript it came from does through luna's own transform. The corpus under
//! `tests/emitted/` is luna's example modules as those tools built them.

use std::path::{Path, PathBuf};

use luna_app::App;
use luna_tsc::{Form, Module, Output, Reason};

/// The corpus's directories, one per tool and target.
const TOOLS: [&str; 3] = ["tsc-es2020", "tsc-es2022", "esbuild-es2020"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// An App with the script host, the modules `add` adds and the script module of `manifest`.
fn app(manifest: &str, add: fn(&mut App)) -> App {
    let mut app = App::new();
    app.add_module(luna_script::ScriptHost).unwrap();
    add(&mut app);
    luna_script::load(&mut app, root().join(manifest)).unwrap();
    app
}

fn scene(app: &mut App) {
    app.add_module(luna_scene::SceneModule).unwrap();
}

fn physics(app: &mut App) {
    scene(app);
    app.add_module(luna_physics_module::PhysicsModule::default())
        .unwrap();
}

fn logic(app: &mut App) {
    app.add_module(luna_logic::LogicModule).unwrap();
    physics(app);
}

/// An example module: its directory in the corpus, its manifest, and the modules its App needs.
type Example = (&'static str, &'static str, fn(&mut App));

const EXAMPLES: [Example; 5] = [
    (
        "counter",
        "examples/demo/assets/modules/counter/counter.luna",
        |_| {},
    ),
    (
        "orbit",
        "crates/luna-script/examples/orbit/orbit.luna",
        |_| {},
    ),
    ("spin", "crates/luna-script/examples/guide/spin.luna", scene),
    (
        "turret",
        "crates/luna-script/examples/turret/turret.luna",
        physics,
    ),
    (
        "game.combat",
        "examples/gameplay/scripts/combat/combat.luna",
        logic,
    ),
];

/// What a report says of each function, whatever its file is called and wherever in it the
/// function is: its key without the file's extension, its form, and why it runs interpreted.
/// A position inside a detail is left out: the tool laid the lines out again.
fn forms(out: &Output) -> Vec<(String, Form, Option<Reason>, String)> {
    let entries = out.report.functions.iter();
    entries
        .map(|e| {
            let (file, path) = e.key.split_once('#').unwrap();
            let stem = file.rsplit_once('.').unwrap().0;
            let mut detail = String::new();
            let mut rest = e.detail.as_str();
            while let Some(at) = rest.find(file) {
                let after = &rest[at + file.len()..];
                let position = after.len()
                    - after
                        .trim_start_matches(|c: char| c == ':' || c.is_ascii_digit())
                        .len();
                detail += &rest[..at];
                detail += stem;
                rest = &after[position..];
            }
            detail += rest;
            (format!("{stem}#{path}"), e.form, e.reason, detail)
        })
        .collect()
}

#[test]
fn the_example_modules_built_by_tsc_and_esbuild_compile_as_their_typescript_does() {
    let record = std::fs::read_to_string(root().join("crates/luna-tsc/tests/emitted/emitted.toml"));
    let record = record.unwrap();
    for (name, manifest, add) in EXAMPLES {
        let dir = root().join(manifest).parent().unwrap().to_path_buf();
        let typescript = luna_script::testing::module(|| app(manifest, add), &dir).unwrap();
        let [(entry, _)] = typescript.files.as_slice() else {
            panic!("{name} is more than one file");
        };
        let entry = entry.replace(".ts", ".js");
        let expected = luna_tsc::compile(&typescript).unwrap();
        let compiled = |out: &Output| {
            let all = out.report.functions.iter();
            all.filter(|e| e.form == Form::Compiled).count()
        };
        assert!(compiled(&expected) > 0 || name == "game.combat", "{name}");
        for tool in TOOLS {
            assert!(record.contains(&format!("[tool.{tool}]")), "{tool}");
            let path = root().join(format!(
                "crates/luna-tsc/tests/emitted/{tool}/{name}/{entry}"
            ));
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
            let emitted = luna_tsc::compile(&Module {
                name: typescript.name.clone(),
                files: vec![(entry.clone(), text)],
                contracts: typescript.contracts.clone(),
                provides: typescript.provides.clone(),
            });
            let emitted = emitted.unwrap();
            assert_eq!(forms(&emitted), forms(&expected), "{name} built by {tool}");
        }
    }
}
