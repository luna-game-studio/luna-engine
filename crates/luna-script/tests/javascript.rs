//! JavaScript as other tools emit it: the example modules built by `tsc` and esbuild run as
//! their TypeScript does, in both forms, and a `.js` file's own source map takes faults and
//! compiled sites back to the author's file.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use luna_app::{App, ModuleState};
use luna_script::Library;
use luna_script::testing::{check_script_module, compiled_calls};
use luna_tsc::Form;
use serde_json::{Value, json};

/// The corpus's directories, one per tool and target.
const TOOLS: [&str; 3] = ["tsc-es2020", "tsc-es2022", "esbuild-es2020"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Copies directory `from` to `to` without its TypeScript.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let dest = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy(&path, &dest);
        } else if path.extension().is_none_or(|e| e != "ts") {
            std::fs::copy(&path, &dest).unwrap();
        }
    }
}

/// The example module in `example` as `tool` built it: a copy of its directory (and of its
/// docs, where they are outside it) with the corpus's JavaScript and source maps in place of
/// its TypeScript. Returns the copy's manifest.
fn emitted(tool: &str, name: &str, example: &str) -> PathBuf {
    let example = root().join(example);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("emitted/{tool}/{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&example, &dir);
    let corpus = root().join(format!("crates/luna-tsc/tests/emitted/{tool}/{name}"));
    copy(&corpus, &dir);
    let manifest = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path());
    let manifest = manifest
        .into_iter()
        .find(|p| p.extension().is_some_and(|e| e == "luna"));
    let manifest = manifest.expect("a manifest");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let docs = text.lines().find_map(|l| l.strip_prefix("docs = \""));
    if let Some(docs) = docs.and_then(|d| d.strip_suffix('"')) {
        copy(&example.join(docs), &dir.join(docs));
    }
    manifest
}

fn scene(app: &mut App) {
    enable_eval(app);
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

/// An example module: its directory in the corpus, its own directory, and the modules its
/// App needs.
type Example = (&'static str, &'static str, fn(&mut App));

const EXAMPLES: [Example; 5] = [
    ("counter", "examples/demo/assets/modules/counter", |_| {}),
    ("orbit", "crates/luna-script/examples/orbit", |_| {}),
    ("spin", "crates/luna-script/examples/guide", scene),
    ("turret", "crates/luna-script/examples/turret", physics),
    ("game.combat", "examples/gameplay/scripts/combat", logic),
];

#[test]
fn the_example_modules_built_by_tsc_and_esbuild_pass_their_tests_with_equal_hashes_in_both_forms() {
    for tool in TOOLS {
        for (name, example, add) in EXAMPLES {
            let manifest = emitted(tool, name, example);
            // The entry file of the module in every App the check runs it in.
            let entries = std::cell::RefCell::new(std::collections::BTreeSet::new());
            let make = || {
                let mut app = app();
                add(&mut app);
                let module = luna_script::load(&mut app, &manifest).unwrap();
                let entry = listed(&mut app, &module)["entry"]
                    .as_str()
                    .unwrap()
                    .to_string();
                entries.borrow_mut().insert(entry);
                app
            };
            let before = compiled_calls();
            let dir = manifest.parent().unwrap();
            check_script_module(make, dir).unwrap_or_else(|p| panic!("{name} by {tool}: {p:#?}"));
            // `game.combat`'s systems read events, which run interpreted in both forms.
            assert!(
                compiled_calls() > before || name == "game.combat",
                "{name} by {tool}: nothing ran compiled"
            );
            let entries = entries.into_inner();
            assert!(entries.iter().all(|e| e.ends_with(".js")), "{entries:?}");
        }
    }
}

// The fixture `tests/fixtures/emitted`: `src/main.ts`, whose system throws at a negative
// number, as `tsc --noCheck --target es2020 --module es2020 --sourceMap --outDir tsc
// src/main.ts` (TypeScript 7.0.2) built it, with its source map in a file beside it, and as
// `esbuild src/main.ts --format=esm --target=es2020 --sourcemap=inline
// --outdir=esbuild-inline` (0.28.2) did, with its source map in the file.
const SOURCE: &str = include_str!("fixtures/emitted/src/main.ts");
const TSC: &str = include_str!("fixtures/emitted/tsc/main.js");
const TSC_MAP: &str = include_str!("fixtures/emitted/tsc/main.js.map");
const ESBUILD_INLINE: &str = include_str!("fixtures/emitted/esbuild-inline/main.js");

const NAME: &str = "t.js.fault";
const CHECK: &str = "main.js#load/system[t.js.fault.check].run";

/// `:line:column` of the value `text` throws, both from 1.
fn thrown(text: &str) -> String {
    let (line, at) = (text.lines().enumerate())
        .find_map(|(k, l)| Some((k, l.find("new RangeError")?)))
        .expect("a throw");
    format!(":{}:{}", line + 1, at + 1)
}

/// An App running the fixture module of `files`, whose entry is `entry`, with `library` linked
/// when there is one, after a fixed step over a row that holds -1.
fn faulted(entry: &str, files: &[(&str, &str)], library: Option<&Path>) -> App {
    let mut app = app();
    if let Some(lib) = library {
        luna_script::add_library(&mut app, NAME, Library::File(lib.to_path_buf()));
    }
    let manifest = format!("[module {NAME}]\nversion = \"0.1.0\"\n");
    luna_script::load_files(&mut app, &manifest, entry, files.iter().copied()).unwrap();
    spawn(&mut app, &[("t.js.fault::A", &(-1f64).to_ne_bytes())]);
    app.run_fixed(1);
    assert_eq!(state(&app, NAME), Some(ModuleState::Faulted));
    app
}

/// The first two lines of the module's error: the message and the position it names first.
fn fault(app: &mut App) -> String {
    let e = error(app, NAME);
    e.lines().take(2).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_fault_in_tool_emitted_javascript_names_the_author_s_typescript_position() {
    // The module's directory is the tool's output directory, beside the author's `src`.
    let mut app = faulted(
        "main.js",
        &[("main.js", TSC), ("main.js.map", TSC_MAP)],
        None,
    );
    let at = format!("(../src/main.ts{})", thrown(SOURCE));
    let error = fault(&mut app);
    assert!(error.contains("RangeError: row 0 holds -1\n"), "{error}");
    assert!(error.ends_with(&at), "{error} does not name {at}");
    assert_eq!(listed(&mut app, NAME)["source_map_error"], Value::Null);
    // The output directory inside the module's: the author's file is inside it too.
    let files = [("tsc/main.js", TSC), ("tsc/main.js.map", TSC_MAP)];
    let error = fault(&mut faulted("tsc/main.js", &files, None));
    let at = format!("(src/main.ts{})", thrown(SOURCE));
    assert!(error.ends_with(&at), "{error} does not name {at}");
    // Without its map, the JavaScript's own position.
    let error = fault(&mut faulted(
        "main.js",
        &[("main.js", &TSC.replace("//# source", "// "))],
        None,
    ));
    let at = format!("(main.js{})", thrown(TSC));
    assert!(error.ends_with(&at), "{error} does not name {at}");
}

#[test]
fn an_inline_source_map_is_read_too() {
    assert!(ESBUILD_INLINE.contains("//# sourceMappingURL=data:application/json;base64,"));
    let mut app = faulted("main.js", &[("main.js", ESBUILD_INLINE)], None);
    let at = format!("(../src/main.ts{})", thrown(SOURCE));
    let error = fault(&mut app);
    assert!(error.ends_with(&at), "{error} does not name {at}");
    assert_eq!(listed(&mut app, NAME)["source_map_error"], Value::Null);
}

#[test]
fn a_compiled_site_in_tool_emitted_javascript_names_the_author_s_position_in_both_forms() {
    let at = format!("(../src/main.ts{})", thrown(SOURCE));
    let built = [
        ("tsc", vec![("main.js", TSC), ("main.js.map", TSC_MAP)]),
        ("esbuild", vec![("main.js", ESBUILD_INLINE)]),
    ];
    for (tool, files) in built {
        let module = luna_tsc::Module {
            name: NAME.into(),
            files: vec![("main.js".into(), files[0].1.into())],
            contracts: Vec::new(),
            provides: Vec::new(),
        };
        let manifest = format!("[module {NAME}]\nversion = \"0.1.0\"\n");
        let built = luna_tsc::testing::build(&module, &manifest).unwrap();
        assert_eq!(built.output.form(CHECK), Some(Form::Compiled), "{tool}");
        let interpreted = fault(&mut faulted("main.js", &files, None));
        let before = compiled_calls();
        let compiled = fault(&mut faulted("main.js", &files, Some(&built.library)));
        assert!(compiled_calls() > before, "{tool}: nothing ran compiled");
        assert_eq!(compiled, interpreted, "{tool}");
        assert!(
            compiled.ends_with(&at),
            "{tool}: {compiled} does not name {at}"
        );
    }
}

#[test]
fn a_source_map_that_does_not_parse_is_ignored_and_script_list_says_so_once() {
    let at = format!("(main.js{})", thrown(TSC));
    // Cut short, a map in sections, and a file that is not there.
    let cut = &TSC_MAP[..TSC_MAP.len() / 2];
    let parse = "main.js: its source map `main.js.map` does not parse: ";
    let broken = [
        (vec![("main.js", TSC), ("main.js.map", cut)], parse),
        (
            vec![
                ("main.js", TSC),
                ("main.js.map", "{\"version\":3,\"sections\":[]}"),
            ],
            parse,
        ),
        (
            vec![("main.js", TSC)],
            "main.js: its source map: `main.js.map` is not a file in the module's directory",
        ),
    ];
    for (files, says) in broken {
        let mut app = faulted("main.js", &files, None);
        // The module runs, and its fault names the JavaScript.
        let error = fault(&mut app);
        assert!(error.ends_with(&at), "{error} does not name {at}");
        let list = app.invoke("script.list", json!({})).unwrap();
        let why = list["scripts"][0]["source_map_error"].as_str();
        let why = why.unwrap_or_else(|| panic!("no source_map_error in {list}"));
        assert!(why.starts_with(says), "{why}");
        assert_eq!(list.to_string().matches("source map").count(), 1, "{list}");
    }
}

#[test]
fn a_typescript_file_luna_transforms_keeps_its_annotation_warnings_and_a_javascript_file_has_none()
{
    let compile = |path: &str, text: &str| {
        let module = luna_tsc::Module {
            name: NAME.into(),
            files: vec![(path.into(), text.into())],
            contracts: Vec::new(),
            provides: Vec::new(),
        };
        luna_tsc::compile(&module).unwrap()
    };
    // `x` is a number, whatever its annotation says.
    let typescript = SOURCE.replace("const x: number", "const x: string");
    let out = compile("main.ts", &typescript);
    let [warning] = out.warnings.as_slice() else {
        panic!("{:?}", out.warnings);
    };
    assert!(warning.starts_with("main.ts:16:"), "{warning}");
    assert!(
        warning.ends_with("'x' is annotated string, luna says number"),
        "{warning}"
    );
    assert_eq!(
        out.form("main.ts#load/system[t.js.fault.check].run"),
        Some(Form::Compiled)
    );
    // What the tools made of the author's file has no annotation to disagree with.
    for js in [TSC, ESBUILD_INLINE] {
        let out = compile("main.js", js);
        assert_eq!(out.warnings, [] as [String; 0]);
        assert_eq!(out.form(CHECK), Some(Form::Compiled));
    }
}
