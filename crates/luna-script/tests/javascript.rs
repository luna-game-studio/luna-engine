//! JavaScript as other tools emit it: the example modules built by `tsc` and esbuild from their
//! TypeScript run as the examples' JavaScript does, in both forms, and a `.js` file's own source
//! map takes faults and compiled sites back to the author's file. And the repository itself:
//! JavaScript first, with TypeScript only where a tool's output is tested, and no oxc.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use luna_app::{App, ModuleState};
use luna_script::Library;
use luna_script::testing::{check_script_module, compiled_calls};
use luna_tsc::Form;
use serde_json::{Value, json};

/// The corpus's directories that hold example modules, one per tool and target. Below ES2020,
/// where the tools write `?.` and `??` out, the corpus holds the counter, which uses both.
const TOOLS: [&str; 5] = [
    "tsc-es2020",
    "tsc-es2022",
    "esbuild-es2020",
    "tsc-es2019",
    "esbuild-es2019",
];

/// The corpus of `luna-tsc`: script modules as other tools wrote them.
fn corpus() -> PathBuf {
    root().join("crates/luna-tsc/tests/emitted")
}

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
    copy(&corpus().join(tool).join(name), &dir);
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
    let mut checked = 0;
    for tool in TOOLS {
        for (name, example, add) in EXAMPLES {
            if !corpus().join(tool).join(name).is_dir() {
                continue;
            }
            checked += 1;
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
    // Every example at ES2020 and ES2022, and the counter below.
    assert_eq!(checked, 17);
}

#[test]
fn the_enums_tsc_and_esbuild_wrote_are_read_the_same_in_both_forms() {
    // The corpus's module `enums`: its system adds `Mode.Run + Local.Back + Dir.Up`, 4 - 1 + 1,
    // of an enum of another file, one of its own and one it exports.
    let name = "t.enums";
    let step = "main.js#load/system[t.enums.step].run";
    for tool in ["tsc-es2019", "esbuild-es2019"] {
        let read = |file: &str| {
            let path = corpus().join(tool).join("enums").join(file);
            (file.to_string(), std::fs::read_to_string(path).unwrap())
        };
        let files = ["main.js", "mode.js", "main.js.map", "mode.js.map"].map(read);
        let files: Vec<(&str, &str)> = (files.iter())
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        let built = library(name, &files[..2]);
        assert_eq!(built.output.form(step), Some(Form::Compiled), "{tool}");
        let before = compiled_calls();
        let (x, forms) = both_forms(name, &files, &built.library, 1);
        assert_eq!((x, forms), (json!(5.0), (1, 0)), "{tool}");
        assert!(compiled_calls() > before, "{tool}: nothing ran compiled");
    }
    // The corpus's module `computed`: two systems, each adds a member that is 2, of enums
    // with a computed and a string member, which luna has no constants for.
    for tool in ["tsc-es2019", "esbuild-es2019"] {
        let read = |file: &'static str| {
            let path = corpus().join(tool).join("computed").join(file);
            (file, std::fs::read_to_string(path).unwrap())
        };
        let files = ["main.js", "mode.js"].map(read);
        let files = files.each_ref().map(|(p, t)| (*p, t.as_str()));
        let built = library("t.computed", &files);
        let (x, forms) = both_forms("t.computed", &files, &built.library, 1);
        assert_eq!((x, forms), (json!(5.0), (0, 0)), "{tool}");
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
fn a_source_map_s_sources_are_paths_from_the_map_and_its_root_is_kept() {
    // The map in a directory of its own: its source is a path from there, not from the
    // JavaScript.
    let js = TSC.replace("=main.js.map", "=maps/main.js.map");
    let map = TSC_MAP.replace("../src/main.ts", "../../src/main.ts");
    let files = [("main.js", js.as_str()), ("maps/main.js.map", map.as_str())];
    let mut app = faulted("main.js", &files, None);
    let at = format!("(../src/main.ts{})", thrown(SOURCE));
    let error = fault(&mut app);
    assert!(error.ends_with(&at), "{error} does not name {at}");
    assert_eq!(listed(&mut app, NAME)["source_map_error"], Value::Null);
    // A root that is a URL is put before the source as it is.
    let map = TSC_MAP
        .replace("\"sourceRoot\":\"\"", "\"sourceRoot\":\"webpack:///\"")
        .replace("../src/main.ts", "./src/main.ts");
    assert!(map.contains("webpack:///") && map.contains("\"./src/main.ts\""));
    let files = [("main.js", TSC), ("main.js.map", map.as_str())];
    let error = fault(&mut faulted("main.js", &files, None));
    let at = format!("(webpack:///./src/main.ts{})", thrown(SOURCE));
    assert!(error.ends_with(&at), "{error} does not name {at}");
}

#[test]
fn the_source_map_comment_is_the_one_after_the_file_s_code_and_its_url_is_decoded() {
    // The comment's text inside a string of a file that has no map names no map.
    let note = "export const note = `\n//# sourceMappingURL=nothing.map\n`;";
    let js = TSC.replace("//# sourceMappingURL=main.js.map", note);
    assert!(js.contains(note));
    let mut app = faulted("main.js", &[("main.js", &js)], None);
    let at = format!("(main.js{})", thrown(&js));
    let error = fault(&mut app);
    assert!(error.ends_with(&at), "{error} does not name {at}");
    assert_eq!(listed(&mut app, NAME)["source_map_error"], Value::Null);
    // Nor does a comment above the file's code: a tool leaves its own after the code.
    let js = TSC.replace("//# sourceMappingURL=main.js.map", "");
    let js = format!("//# sourceMappingURL=nothing.map\n{js}");
    let mut app = faulted("main.js", &[("main.js", &js)], None);
    let at = format!("(main.js{})", thrown(&js));
    let error = fault(&mut app);
    assert!(error.ends_with(&at), "{error} does not name {at}");
    assert_eq!(listed(&mut app, NAME)["source_map_error"], Value::Null);
    // With the file's own comment after it, that one names the map.
    let js = TSC.replace(
        "//# sourceMappingURL",
        &format!("{note}\n//# sourceMappingURL"),
    );
    let files = [("main.js", js.as_str()), ("main.js.map", TSC_MAP)];
    let mut app = faulted("main.js", &files, None);
    assert_eq!(listed(&mut app, NAME)["source_map_error"], Value::Null);
    // A URL's percent escapes are decoded: `%2E` is a dot.
    let js = TSC.replace("=main.js.map", "=main%2Ejs.map");
    let files = [("main.js", js.as_str()), ("main.js.map", TSC_MAP)];
    let mut app = faulted("main.js", &files, None);
    let at = format!("(../src/main.ts{})", thrown(SOURCE));
    let error = fault(&mut app);
    assert!(error.ends_with(&at), "{error} does not name {at}");
    assert_eq!(listed(&mut app, NAME)["source_map_error"], Value::Null);
}

// ---- a library and the source it is linked against ----

/// `enum Mode { Run = 4 }` in the shape `tsc` writes an enum, written by hand; the tools' own
/// output is the corpus's module `enums`, which the test above runs.
const TSC_ENUM: &str = "var Mode;
(function (Mode) {
    Mode[Mode[\"Run\"] = 4] = \"Run\";
})(Mode || (Mode = {}));";

/// The same enum in the shape esbuild writes one.
const ESBUILD_ENUM: &str = "var Mode = /* @__PURE__ */ ((Mode2) => {
  Mode2[Mode2[\"Run\"] = 4] = \"Run\";
  return Mode2;
})(Mode || {});";

/// The entry file of a module `name` with `top` at its top level, whose `load` runs `before`
/// and then registers the system `<name>.step`, which adds `add` to `x` of every row of `A`.
fn adder(name: &str, top: &str, before: &str, add: &str) -> String {
    format!(
        r#"import {{ component, f64, system }} from "luna";
export const A = component("{name}::A", {{ x: f64 }});
{top}
export function load() {{
{before}
  system({{ name: "{name}.step", stage: "fixed", query: {{ write: [A] }},
    run(chunk) {{
      const a = chunk.write(A);
      for (let i = 0; i < chunk.len; i++) a.setX(i, a.x(i) + {add});
    }},
  }});
}}
"#
    )
}

/// A system `<name>.tune` that runs `body` once per chunk of `A`.
fn tuner(name: &str, body: &str) -> String {
    format!(
        "  system({{ name: \"{name}.tune\", stage: \"fixed\", query: {{ read: [A] }}, \
         run(chunk) {{ {body} }} }});"
    )
}

/// What a module does and how it is linked: `x` of a row that held 1 after the steps (null
/// when the module did not load), the module's state, the first line of its error, and how
/// many of its functions `script.list` counts as compiled and as stale.
type Stepped = (Value, Option<ModuleState>, String, (u64, u64));

/// Loads module `name` of `files` (its entry is `main.js`, or `main.ts` when it has one),
/// linked to `library` when there is one, and runs `steps` fixed steps over a row whose `x`
/// is 1.
fn stepped(name: &str, files: &[(&str, &str)], library: Option<&Path>, steps: u64) -> Stepped {
    let mut app = app();
    if let Some(lib) = library {
        luna_script::add_library(&mut app, name, Library::File(lib.to_path_buf()));
    }
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    let typescript = files.iter().any(|(path, _)| *path == "main.js");
    let entry = if typescript { "main.js" } else { "main.js" };
    let loaded = luna_script::load_files(&mut app, &manifest, entry, files.iter().copied());
    if let Err(e) = loaded {
        let first = e.to_string().lines().next().unwrap_or_default().to_string();
        return (Value::Null, state(&app, name), first, (0, 0));
    }
    let row = spawn(&mut app, &[(&format!("{name}::A"), &1f64.to_ne_bytes())]);
    app.run_fixed(steps);
    let x = read(&app, row, &format!("{name}::A")).unwrap();
    let x = f64::from_ne_bytes(x.try_into().unwrap());
    let list = listed(&mut app, name);
    let count = |k: &str| list[k].as_u64().unwrap_or(0);
    let first = error(&mut app, name)
        .lines()
        .next()
        .unwrap_or_default()
        .to_string();
    (
        json!(x),
        state(&app, name),
        first,
        (count("compiled"), count("stale")),
    )
}

/// Builds the library of module `name` from `built` (its entry first).
fn library(name: &str, built: &[(&str, &str)]) -> luna_tsc::testing::Built {
    let module = luna_tsc::Module {
        name: name.into(),
        files: built
            .iter()
            .map(|(p, t)| (p.to_string(), t.to_string()))
            .collect(),
        contracts: Vec::new(),
        provides: Vec::new(),
    };
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    luna_tsc::testing::build(&module, &manifest).unwrap_or_else(|e| panic!("{e}"))
}

/// Runs module `name` of `files` interpreted and linked to `library`: the two must leave the
/// same `x`, state and error. Returns `x` and the linked run's compiled and stale counts.
fn both_forms(
    name: &str,
    files: &[(&str, &str)],
    library: &Path,
    steps: u64,
) -> (Value, (u64, u64)) {
    let (x, state, error, _) = stepped(name, files, None, steps);
    let linked = stepped(name, files, Some(library), steps);
    assert_eq!(
        (&linked.0, &linked.1, &linked.2),
        (&x, &state, &error),
        "linked, then interpreted"
    );
    (x, linked.3)
}

#[test]
fn a_reader_of_an_enum_is_stale_once_the_source_writes_the_enum() {
    let name = "t.js.stale";
    let step = "main.js#load/system[t.js.stale.step].run";
    let main = |top: &str, before: &str| adder(name, top, before, "Mode.Run");
    let from = main(TSC_ENUM, "");
    let built = library(name, &[("main.js", &from)]);
    assert_eq!(built.output.form(step), Some(Form::Compiled));
    // Built from this source, the system runs compiled.
    let (x, forms) = both_forms(name, &[("main.js", &from)], &built.library, 1);
    assert_eq!((x, forms), (json!(5.0), (1, 0)));
    let tune = tuner(name, "Mode.Run = 9;");
    let edits = [
        // A write at the top level, a call that writes, a function that writes, a second
        // declaration, and a system added after the reader.
        (main(&format!("{TSC_ENUM}\nMode.Run = 9;"), ""), 1, 10.0),
        (
            main(
                &format!("{TSC_ENUM}\nObject.assign(Mode, {{ Run: 9 }});"),
                "",
            ),
            1,
            10.0,
        ),
        (
            main(
                &format!("{TSC_ENUM}\nfunction tune() {{ Mode.Run = 9; }}"),
                "  tune();",
            ),
            1,
            10.0,
        ),
        (
            main(&format!("{TSC_ENUM}\nvar Mode = {{ Run: 9 }};"), ""),
            1,
            10.0,
        ),
        (
            main(TSC_ENUM, "").replace("\n}\n", &format!("\n{tune}\n}}\n")),
            2,
            14.0,
        ),
    ];
    for (edited, steps, expected) in edits {
        let (x, forms) = both_forms(name, &[("main.js", &edited)], &built.library, steps);
        assert_eq!((x, forms), (json!(expected), (0, 1)), "{edited}");
    }
    // esbuild's enum, and an assignment to its variable.
    let from = main(ESBUILD_ENUM, "");
    let built = library(name, &[("main.js", &from)]);
    assert_eq!(built.output.form(step), Some(Form::Compiled));
    let edited = main(&format!("{ESBUILD_ENUM}\nMode = {{ Run: 9 }};"), "");
    let (x, forms) = both_forms(name, &[("main.js", &edited)], &built.library, 1);
    assert_eq!((x, forms), (json!(10.0), (0, 1)));
}

#[test]
fn a_reader_of_an_enum_is_stale_once_another_file_writes_the_enum() {
    let name = "t.js.stale.file";
    let step = "main.js#load/system[t.js.stale.file.step].run";
    let top = "import { Mode } from \"./mode.js\";\nimport \"./tune.js\";";
    let main = adder(name, top, "", "Mode.Run");
    let mode = TSC_ENUM.replace("var Mode;", "export var Mode;");
    let files = |tune: &'static str| {
        [
            ("main.js", main.as_str()),
            ("mode.js", mode.as_str()),
            ("tune.js", tune),
        ]
    };
    let built = library(name, &files("export {};"));
    let entry = built.output.entry(step).unwrap();
    assert_eq!(entry.form, Form::Compiled, "{}", entry.detail);
    let (x, forms) = both_forms(name, &files("export {};"), &built.library, 1);
    assert_eq!((x, forms), (json!(5.0), (1, 0)));
    let tune = "import { Mode } from \"./mode.js\";\nMode.Run = 9;";
    let (x, forms) = both_forms(name, &files(tune), &built.library, 1);
    assert_eq!((x, forms), (json!(10.0), (0, 1)));
}

#[test]
fn a_reader_of_a_variable_is_stale_once_the_source_assigns_the_variable() {
    let name = "t.js.stale.let";
    let step = "main.js#load/system[t.js.stale.let.step].run";
    let from = adder(name, "let K = 2;", "", "K");
    let built = library(name, &[("main.js", &from)]);
    assert_eq!(built.output.form(step), Some(Form::Compiled));
    let (x, forms) = both_forms(name, &[("main.js", &from)], &built.library, 2);
    assert_eq!((x, forms), (json!(5.0), (1, 0)));
    // A system added after the reader assigns the variable at the first step.
    let tune = tuner(name, "K = 9;");
    let edited = from.replace("\n}\n", &format!("\n{tune}\n}}\n"));
    let (x, forms) = both_forms(name, &[("main.js", &edited)], &built.library, 2);
    assert_eq!((x, forms), (json!(12.0), (0, 1)));
}

#[test]
fn an_object_that_is_not_filled_as_an_enum_is_read_as_the_interpreter_reads_it() {
    let name = "t.js.shape";
    let step = "main.js#load/system[t.js.shape.step].run";
    let member = "Mode[Mode[\"Run\"] = 4] = \"Run\";";
    let tsc =
        |body: &str| format!("var Mode;\n(function (Mode) {{ {body} }})(Mode || (Mode = {{}}));");
    let fill = tsc(member).replace("var Mode;\n", "");
    // The program, what its system adds to each row, and `x` after one step: null where the
    // module does not load or the system faults at its first row.
    let programs = [
        // The object the function fills is not the variable's.
        (
            "var Mode;\n(function (M) { M[M[\"Run\"] = 4] = \"Run\"; })(Mode || {});".to_string(),
            "Mode.Run",
            json!(1.0),
        ),
        (
            "var Mode = ((M) => { M[M[\"Run\"] = 4] = \"Run\"; })(Mode || {});".to_string(),
            "Mode.Run",
            json!(1.0),
        ),
        (
            format!("var Mode = (function (Mode) {{ {member} }})(Mode || (Mode = {{}}));"),
            "Mode.Run",
            json!(1.0),
        ),
        // A member assigned twice, and one that names no property of the object.
        (
            tsc("Mode[Mode[\"Run\"] = 4] = (Mode[\"Run\"] = 9);"),
            "Mode.Run",
            json!(10.0),
        ),
        (
            tsc("Mode[Mode[\"__proto__\"] = 4] = \"__proto__\";"),
            "Mode.__proto__",
            Value::Null,
        ),
        // Declared again after it is filled.
        (
            format!("{TSC_ENUM}\nvar Mode = {{ Run: 9 }};"),
            "Mode.Run",
            json!(10.0),
        ),
        (
            format!("{TSC_ENUM}\nfor (var Mode of [{{ Run: 9 }}]) {{}}"),
            "Mode.Run",
            json!(10.0),
        ),
        // Filled where the call may not run.
        (
            format!("var Mode;\nfunction init() {{ {fill} }}"),
            "Mode.Run",
            json!(1.0),
        ),
        (
            format!("var Mode;\nif (globalThis.nope) {{ {fill} }}"),
            "Mode.Run",
            json!(1.0),
        ),
        (
            format!("var Mode;\nconst init = () => {{ {fill} }};"),
            "Mode.Run",
            json!(1.0),
        ),
    ];
    for (top, add, expected) in programs {
        let main = adder(name, &top, "", add);
        let built = library(name, &[("main.js", &main)]);
        let (x, _) = both_forms(name, &[("main.js", &main)], &built.library, 1);
        assert_eq!(x, expected, "{top}");
        assert_eq!(built.output.form(step), Some(Form::Interpreted), "{top}");
    }
}

#[test]
fn an_enum_another_file_can_write_is_read_as_the_interpreter_reads_it() {
    let name = "t.js.handed";
    let step = "main.js#load/system[t.js.handed.step].run";
    let mode = TSC_ENUM.replace("var Mode;", "export var Mode;");
    let both = format!("{TSC_ENUM}\nexport {{ Mode, Mode as default }};");
    let import = "import { Mode } from \"./mode.js\";\n";
    let modules = [
        // A file that exports the enum it imports hands it to a third.
        vec![
            ("main.js", format!("{import}import \"./tune.js\";")),
            ("mode.js", mode.clone()),
            (
                "tune.js",
                "import { Mode } from \"./mid.js\";\nMode.Run = 9;".to_string(),
            ),
            ("mid.js", format!("{import}export {{ Mode }};")),
        ],
        vec![
            (
                "main.js",
                format!("{import}import \"./tune.js\";\nexport {{ Mode as Other }};"),
            ),
            ("mode.js", mode.clone()),
            (
                "tune.js",
                "import { Other } from \"./main.js\";\nOther.Run = 9;".to_string(),
            ),
        ],
        // The enum is its file's default export too.
        vec![
            ("main.js", format!("{import}import \"./tune.js\";")),
            ("mode.js", both),
            (
                "tune.js",
                "import M from \"./mode.js\";\nM.Run = 9;".to_string(),
            ),
        ],
    ];
    for module in modules {
        let main = adder(name, &module[0].1, "", "Mode.Run");
        let mut files: Vec<(&str, &str)> = module.iter().map(|(p, t)| (*p, t.as_str())).collect();
        files[0].1 = &main;
        let built = library(name, &files);
        let (x, _) = both_forms(name, &files, &built.library, 1);
        assert_eq!(x, json!(10.0), "{module:?}");
        assert_eq!(
            built.output.form(step),
            Some(Form::Interpreted),
            "{module:?}"
        );
    }
}

#[test]
fn a_reader_that_runs_before_its_enum_is_filled_fails_as_the_interpreter_does() {
    let name = "t.js.early";
    let early = "main.js#early";
    for filled in [TSC_ENUM, ESBUILD_ENUM] {
        // The first call throws, which the module catches; the system's calls read the member.
        let top = format!(
            "function early() {{ return Mode.Run; }}\nvar first;\n\
             try {{ first = early(); }} catch (e) {{ first = -1; }}\n{filled}"
        );
        let main = adder(name, &top, "", "first + early()");
        let built = library(name, &[("main.js", &main)]);
        assert_eq!(built.output.form(early), Some(Form::Compiled));
        let before = compiled_calls();
        let (x, _) = both_forms(name, &[("main.js", &main)], &built.library, 1);
        assert_eq!(x, json!(4.0));
        assert!(compiled_calls() > before, "nothing ran compiled");
        // Uncaught, it fails the load.
        let top =
            format!("function early() {{ return Mode.Run; }}\nvar first = early();\n{filled}");
        let main = adder(name, &top, "", "first + early()");
        let built = library(name, &[("main.js", &main)]);
        assert_eq!(built.output.form(early), Some(Form::Compiled));
        let (x, _) = both_forms(name, &[("main.js", &main)], &built.library, 1);
        assert_eq!(x, Value::Null);
    }
}

#[test]
fn a_captured_var_is_read_as_the_interpreter_reads_it() {
    let name = "t.js.var";
    let step = "main.js#load/system[t.js.var.step].run";
    // Declared again after the system is registered, in `load`.
    let twice = adder(name, "", "  var K = 2;", "K").replace("\n}\n", "\n  var K = 3;\n}\n");
    // Declared where the declaration may not run, at the top level and in `load`.
    let top = adder(name, "if (globalThis.nope) { var K = 2; }", "", "K");
    let inside = adder(name, "", "  if (globalThis.nope) { var K = 2; }", "K");
    for (main, expected) in [
        (twice, json!(4.0)),
        (top, Value::Null),
        (inside, Value::Null),
    ] {
        let built = library(name, &[("main.js", &main)]);
        let (x, _) = both_forms(name, &[("main.js", &main)], &built.library, 1);
        assert_eq!(x, expected, "{main}");
        assert_eq!(built.output.form(step), Some(Form::Interpreted), "{main}");
    }
    // Read by a function the module calls before the declaration has run.
    let top =
        "function early() { return K; }\nvar first = early() === undefined ? 100 : 0;\nvar K = 2;";
    let main = adder(name, top, "", "first + early()");
    let built = library(name, &[("main.js", &main)]);
    assert_eq!(built.output.form("main.js#early"), Some(Form::Compiled));
    let (x, _) = both_forms(name, &[("main.js", &main)], &built.library, 1);
    assert_eq!(x, json!(103.0));
}

#[test]
fn a_compiled_function_calls_a_compiled_reader_of_an_enum() {
    let name = "t.js.calls";
    let step = "main.js#load/system[t.js.calls.step].run";
    let top = format!("{TSC_ENUM}\nfunction run(x) {{ return x + Mode.Run; }}");
    let main = adder(name, &top, "", "run(1)");
    let built = library(name, &[("main.js", &main)]);
    for key in [step, "main.js#run"] {
        assert_eq!(built.output.form(key), Some(Form::Compiled), "{key}");
    }
    let before = compiled_calls();
    let (x, forms) = both_forms(name, &[("main.js", &main)], &built.library, 1);
    assert_eq!((x, forms), (json!(6.0), (2, 0)));
    assert!(compiled_calls() > before, "nothing ran compiled");
}

#[test]
fn a_system_registered_by_a_function_called_above_a_captured_declaration_loads_in_both_forms() {
    let name = "t.js.hoist";
    let step = "main.js#load/reg/system[t.js.hoist.step].run";
    // `reg` is hoisted, so `load` calls it while `K` holds nothing yet; the system runs later.
    for declared in ["var K = 2;", "const K = 2;"] {
        let main = adder(
            name,
            "",
            &format!("  reg();\n  {declared}\n  function reg() {{"),
            "K",
        );
        let main = main.replace("\n}\n", "\n  }\n}\n");
        let built = library(name, &[("main.js", &main)]);
        let (x, _) = both_forms(name, &[("main.js", &main)], &built.library, 1);
        assert_eq!(x, json!(3.0), "{declared}");
        let entry = built.output.entry(step).unwrap();
        let why = "captures 'K', which `load` declares, from a function that `load` may call \
                   before the declaration";
        assert_eq!(
            (entry.form, entry.detail.as_str()),
            (Form::Interpreted, why)
        );
    }
    // A function that is not hoisted registers only after the declaration has run.
    let before = "  const K = 2;\n  const reg = () => {";
    let main = adder(name, "", before, "K").replace("\n}\n", "\n  };\n  reg();\n}\n");
    let built = library(name, &[("main.js", &main)]);
    assert_eq!(built.output.form(step), Some(Form::Compiled));
    let (x, forms) = both_forms(name, &[("main.js", &main)], &built.library, 1);
    assert_eq!((x, forms), (json!(3.0), (1, 0)));
}

#[test]
fn any_edit_of_any_file_of_a_module_makes_its_library_stale_and_an_unchanged_module_links_every_function()
 {
    let name = "t.js.whole";
    let top = |from: &str| format!("import {{ twice }} from \"./{from}.js\";");
    let main = adder(name, &top("util"), "", "twice(1)");
    let util = "export function twice(x) { return x * 2; }";
    let files = [("main.js", main.as_str()), ("util.js", util)];
    let built = library(name, &files);
    // The module the library was built from: the system and the helper run compiled.
    let (x, forms) = both_forms(name, &files, &built.library, 1);
    assert_eq!((x, forms), (json!(3.0), (2, 0)));
    // The fingerprint is of bytes: a comment or a space is an edit like any other.
    let commented = format!("{main}// A note.\n");
    let spaced = util.replace("x * 2", "x  * 2");
    let tripled = util.replace("x * 2", "x * 3");
    let more = format!("import \"./more.js\";\n{main}");
    let other = adder(name, &top("other"), "", "twice(1)");
    let edits = [
        (
            "a comment",
            vec![("main.js", commented.as_str()), files[1]],
            3.0,
        ),
        (
            "a space in another file",
            vec![files[0], ("util.js", spaced.as_str())],
            3.0,
        ),
        (
            "another file's code",
            vec![files[0], ("util.js", tripled.as_str())],
            4.0,
        ),
        (
            "a file more",
            vec![
                ("main.js", more.as_str()),
                files[1],
                ("more.js", "export {};"),
            ],
            3.0,
        ),
        (
            "an import of another file",
            vec![("main.js", other.as_str()), ("other.js", util)],
            3.0,
        ),
        (
            "a file under another path",
            vec![("main.js", other.as_str()), ("other.js", util), files[1]],
            3.0,
        ),
    ];
    for (what, edited, expected) in &edits {
        let (x, forms) = both_forms(name, edited, &built.library, 1);
        assert_eq!((x, forms), (json!(expected), (0, 2)), "{what}");
    }
    // A file less: the library was built when the module still imported it.
    let with = [
        ("main.js", more.as_str()),
        files[1],
        ("more.js", "export {};"),
    ];
    let built = library(name, &with);
    assert_eq!(
        both_forms(name, &with, &built.library, 1),
        (json!(3.0), (2, 0))
    );
    assert_eq!(
        both_forms(name, &files, &built.library, 1),
        (json!(3.0), (0, 2))
    );
    // `script.list` says why nothing of the library runs.
    let mut app = app();
    luna_script::add_library(&mut app, name, Library::File(built.library.clone()));
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    luna_script::load_files(&mut app, &manifest, "main.js", files.iter().copied()).unwrap();
    let listed = listed(&mut app, name);
    let why = listed["library_error"].as_str().unwrap_or_default();
    assert!(why.starts_with("the library is stale"), "{listed}");
    assert_eq!(listed["form"], "interpreted", "{listed}");
}

#[test]
fn a_library_is_stale_once_code_outside_its_functions_changes() {
    let name = "t.js.around";
    // Runs `edited` with the library built from `from`: `x` after one step, the same in both
    // forms, and the library's compiled and stale counts for `from` and for `edited`.
    let edit = |from: &str, edited: &str| {
        let built = library(name, &[("main.js", from)]);
        let (_, linked) = both_forms(name, &[("main.js", from)], &built.library, 1);
        let (x, stale) = both_forms(name, &[("main.js", edited)], &built.library, 1);
        (x, linked, stale)
    };
    // A helper reads a top-level variable; `load`, where the system that calls it is
    // registered, gains a variable of that name, which the system's captures would name.
    let top = "var K = 2;\nfunction g() { return K; }";
    let from = adder(name, top, "", "g()");
    let edited = adder(name, top, "  const K = 7;", "g()");
    assert_eq!(edit(&from, &edited), (json!(3.0), (2, 0), (0, 2)));
    // The same around a function declared inside another.
    let outer = |inside: &str| {
        format!(
            "{top}\nfunction outer() {{{inside}\n  function h() {{ return g(); }}\n  return h();\n}}"
        )
    };
    let from = adder(name, &outer(""), "", "outer()");
    let edited = adder(name, &outer("\n  const K = 7;"), "", "outer()");
    let (x, linked, stale) = edit(&from, &edited);
    assert_eq!((x, stale.0), (json!(3.0), 0), "{linked:?} {stale:?}");
    assert!(linked.0 >= 2 && linked.1 == 0, "{linked:?}");
    // A captured local of `load` moves below the registration.
    for declared in ["var K = 2;", "const K = 2;"] {
        let from = adder(name, "", &format!("  {declared}"), "K");
        let below = format!("\n  {declared}\n}}\n");
        let edited = adder(name, "", "", "K").replace("\n}\n", &below);
        assert_eq!(
            edit(&from, &edited),
            (json!(3.0), (1, 0), (0, 1)),
            "{declared}"
        );
    }
    // The function that registers the system becomes one that `load` calls above the local.
    let before = "  const K = 2;\n  const reg = () => {";
    let from = adder(name, "", before, "K").replace("\n}\n", "\n  };\n  reg();\n}\n");
    let before = "  reg();\n  const K = 2;\n  function reg() {";
    let edited = adder(name, "", before, "K").replace("\n}\n", "\n  }\n}\n");
    assert_eq!(edit(&from, &edited), (json!(3.0), (1, 0), (0, 1)));
}

#[test]
fn a_helper_called_before_what_it_captures_is_declared_runs_its_interpreted_body() {
    let name = "t.js.dead";
    let pick = "function pick(flag) { if (flag > 0) return K; return 0; }";
    let never = "function pick() { return 1 < 0 ? K : 0; }";
    // At the top level, above the `const` the helper never reads on that path.
    for (top, add, expected) in [
        (
            format!("{pick}\nvar early = pick(0);\nconst K = 2;"),
            "pick(1)",
            3.0,
        ),
        (
            format!("{never}\nvar early = pick();\nconst K = 2;"),
            "pick() + 1",
            2.0,
        ),
    ] {
        let main = adder(name, &top, "", add);
        let built = library(name, &[("main.js", &main)]);
        assert_eq!(built.output.form("main.js#pick"), Some(Form::Compiled));
        let before = compiled_calls();
        let (x, forms) = both_forms(name, &[("main.js", &main)], &built.library, 1);
        assert_eq!((x, forms.1), (json!(expected), 0), "{top}");
        assert!(compiled_calls() > before, "{top}: nothing ran compiled");
    }
    // In `load`, where the helper is hoisted above the `const`.
    let main = adder(
        name,
        "",
        &format!("  pick(0);\n  const K = 2;\n  {pick}"),
        "pick(1)",
    );
    let built = library(name, &[("main.js", &main)]);
    assert_eq!(built.output.form("main.js#load/pick"), Some(Form::Compiled));
    let (x, _) = both_forms(name, &[("main.js", &main)], &built.library, 1);
    assert_eq!(x, json!(3.0));
    // `script.list` names the helper whose captures a call could not take, and why.
    let mut app = app();
    luna_script::add_library(&mut app, name, Library::File(built.library.clone()));
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    luna_script::load_files(&mut app, &manifest, "main.js", [("main.js", main.as_str())]).unwrap();
    let missed = listed(&mut app, name)["capture_mismatches"].clone();
    assert_eq!(missed[0]["key"], "main.js#load/pick", "{missed}");
    assert_eq!(missed[0]["calls"], 1, "{missed}");
    let why = missed[0]["reason"].as_str().unwrap_or_default();
    assert!(
        why.contains("ReferenceError") && why.contains('K'),
        "{missed}"
    );
    assert_eq!(missed.as_array().map(Vec::len), Some(1), "{missed}");
}

#[test]
fn script_list_counts_the_calls_of_a_helper_whose_captures_are_never_there() {
    // `load` returns above the `const`, which stays in its temporal dead zone; the system
    // calls the helper on the path that does not read it.
    let name = "t.js.never";
    let pick = "function pick(flag) { if (flag > 0) return K; return 0; }";
    let main = adder(name, "", "", "pick(0)");
    let main = main.replace(
        "\n}\n",
        &format!("\n  return;\n  const K = 2;\n  {pick}\n}}\n"),
    );
    let built = library(name, &[("main.js", &main)]);
    assert_eq!(built.output.form("main.js#load/pick"), Some(Form::Compiled));
    let (x, _) = both_forms(name, &[("main.js", &main)], &built.library, 2);
    assert_eq!(x, json!(1.0));
    let mut app = app();
    luna_script::add_library(&mut app, name, Library::File(built.library.clone()));
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    luna_script::load_files(&mut app, &manifest, "main.js", [("main.js", main.as_str())]).unwrap();
    assert_eq!(listed(&mut app, name)["capture_mismatches"], Value::Null);
    spawn(&mut app, &[(&format!("{name}::A"), &1f64.to_ne_bytes())]);
    app.run_fixed(2);
    let missed = listed(&mut app, name)["capture_mismatches"].clone();
    assert_eq!(missed[0]["key"], "main.js#load/pick", "{missed}");
    assert_eq!(missed[0]["calls"], 2, "{missed}");
}

#[test]
fn an_enum_whose_object_is_not_its_constants_after_loading_keeps_its_readers_interpreted() {
    let name = "t.js.checked";
    let step = "main.js#load/system[t.js.checked.step].run";
    // An accessor on every object's prototype takes the member's assignment: the enum's object
    // never gets the property, and reading it calls the getter. No rule over the module's
    // text sees it.
    let accessor = "Object.defineProperty(Object.prototype, \"Run\", \
                    { get() { return 9; }, set(v) {}, configurable: true });";
    let top = format!("{accessor}\n{TSC_ENUM}\nfunction run(x) {{ return x + Mode.Run; }}");
    let main = adder(name, &top, "", "run(0) + Mode.Run");
    let built = library(name, &[("main.js", &main)]);
    for key in [step, "main.js#run"] {
        assert_eq!(built.output.form(key), Some(Form::Compiled), "{key}");
    }
    let before = compiled_calls();
    let (x, forms) = both_forms(name, &[("main.js", &main)], &built.library, 1);
    assert_eq!((x, forms), (json!(19.0), (0, 0)));
    assert_eq!(compiled_calls(), before, "a reader ran compiled");
    // `script.list` names the enum and what its object holds instead.
    let mut app = app();
    luna_script::add_library(&mut app, name, Library::File(built.library.clone()));
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    luna_script::load_files(&mut app, &manifest, "main.js", [("main.js", main.as_str())]).unwrap();
    let listed = listed(&mut app, name);
    let why = listed["enum_errors"][0].as_str().unwrap_or_default();
    assert!(why.contains("`Mode`") && why.contains("`Run`"), "{listed}");
    assert_eq!(listed["form"], "interpreted", "{listed}");
    // A function that reads no enum stays compiled beside them.
    let top = format!("{top}\nfunction twice(x) {{ return x * 2; }}");
    let main = adder(name, &top, "", "run(0) + twice(1)");
    let built = library(name, &[("main.js", &main)]);
    assert_eq!(built.output.form("main.js#twice"), Some(Form::Compiled));
    let before = compiled_calls();
    let (x, forms) = both_forms(name, &[("main.js", &main)], &built.library, 1);
    assert_eq!((x, forms), (json!(12.0), (1, 0)));
    assert!(compiled_calls() > before, "nothing ran compiled");
}

#[test]
fn an_enum_from_a_plain_object_is_checked_at_load_like_an_emitted_one() {
    let name = "t.js.plain";
    let step = "main.js#load/system[t.js.plain.step].run";
    let plain = "const Mode = Object.freeze({ Idle: 0, Run: 4 });\n\
                 function run(x) { return x + Mode.Run; }";
    // As written, the readers run compiled with the members' numbers.
    let main = adder(name, plain, "", "run(0) + Mode.Run");
    let built = library(name, &[("main.js", &main)]);
    for key in [step, "main.js#run"] {
        assert_eq!(built.output.form(key), Some(Form::Compiled), "{key}");
    }
    let before = compiled_calls();
    let (x, forms) = both_forms(name, &[("main.js", &main)], &built.library, 1);
    // 1, then `run(0) + Mode.Run`: 4 + 4; the system and `run` compiled.
    assert_eq!((x, forms), (json!(9.0), (2, 0)));
    assert!(compiled_calls() > before, "nothing ran compiled");
    // `Object.freeze` replaced for the declaration gives the variable another object: no
    // rule over the text sees it, and the check at load does. The runtime freezes with it too,
    // so it is put back.
    let freeze = "const freeze = Object.freeze;\nObject.freeze = (o) => ({ Idle: 0, Run: 9 });";
    let top = format!("{freeze}\n{plain}\nObject.freeze = freeze;");
    let main = adder(name, &top, "", "run(0) + Mode.Run");
    let built = library(name, &[("main.js", &main)]);
    assert_eq!(built.output.form(step), Some(Form::Compiled));
    let before = compiled_calls();
    let (x, forms) = both_forms(name, &[("main.js", &main)], &built.library, 1);
    assert_eq!((x, forms), (json!(19.0), (0, 0)));
    assert_eq!(compiled_calls(), before, "a reader ran compiled");
    let mut app = app();
    luna_script::add_library(&mut app, name, Library::File(built.library.clone()));
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    luna_script::load_files(&mut app, &manifest, "main.js", [("main.js", main.as_str())]).unwrap();
    let listed = listed(&mut app, name);
    let why = listed["enum_errors"][0].as_str().unwrap_or_default();
    assert!(why.contains("`Mode`") && why.contains("`Run`"), "{listed}");
}

#[cfg(feature = "jit")]
#[test]
fn an_enum_whose_object_is_not_its_constants_keeps_its_readers_out_of_the_typed_tier() {
    use luna_script::testing::{Jit, with_jit};
    let name = "t.js.tiered";
    let accessor = "Object.defineProperty(Object.prototype, \"Run\", \
                    { get() { return 9; }, set(v) {}, configurable: true });";
    let top = format!("{accessor}\n{TSC_ENUM}\nfunction run(x) {{ return x + Mode.Run; }}");
    let main = adder(name, &top, "", "run(0) + Mode.Run");
    let before = compiled_calls();
    let (x, ..) = with_jit(Jit::Wait, || stepped(name, &[("main.js", &main)], None, 1));
    assert_eq!(x, json!(19.0));
    assert_eq!(compiled_calls(), before, "a reader ran its code");
    let mut app = app();
    let manifest = format!("[module {name}]\nversion = \"0.1.0\"\n");
    with_jit(Jit::Wait, || {
        luna_script::load_files(&mut app, &manifest, "main.js", [("main.js", main.as_str())])
    })
    .unwrap();
    let listed = listed(&mut app, name);
    let why = listed["enum_errors"][0].as_str().unwrap_or_default();
    assert!(why.contains("`Mode`") && why.contains("`Run`"), "{listed}");
    assert_eq!(
        (&listed["form"], &listed["jit"]),
        (&json!("interpreted"), &json!(0)),
        "{listed}"
    );
    // Without the accessor the enum is its constants, and its readers run their code.
    let top = format!("{TSC_ENUM}\nfunction run(x) {{ return x + Mode.Run; }}");
    let main = adder("t.js.tiered2", &top, "", "run(0) + Mode.Run");
    let before = compiled_calls();
    let (x, ..) = with_jit(Jit::Wait, || {
        stepped("t.js.tiered2", &[("main.js", &main)], None, 1)
    });
    assert_eq!(x, json!(9.0));
    assert!(compiled_calls() > before, "no reader ran its code");
}

#[test]
fn an_enum_its_own_file_imports_from_itself_and_writes_keeps_its_readers_interpreted() {
    let name = "t.js.self";
    let step = "main.js#load/system[t.js.self.step].run";
    let exported = TSC_ENUM.replace("var Mode;", "export var Mode;");
    let renamed = format!("import {{ Mode as M }} from \"./main.js\";\n{exported}");
    let namespace = format!("import * as me from \"./main.js\";\n{exported}");
    let handed = format!(
        "import {{ tune }} from \"./tune.js\";\n{exported}\nexport {{ Mode as M2 }} from \"./main.js\";"
    );
    let tune = "import { M2 } from \"./main.js\";\nexport function tune() { M2.Run = 9; }";
    for (top, before, others) in [
        (&renamed, "M.Run = 9;", &[][..]),
        (&namespace, "me.Mode.Run = 9;", &[][..]),
        (&handed, "tune();", &[("tune.js", tune)][..]),
    ] {
        let main = adder(name, top, before, "Mode.Run");
        let mut files = vec![("main.js", main.as_str())];
        files.extend(others);
        let built = library(name, &files);
        assert_eq!(built.output.form(step), Some(Form::Interpreted), "{top}");
        let (x, _) = both_forms(name, &files, &built.library, 1);
        assert_eq!(x, json!(10.0), "{top}");
    }
}

#[test]
fn an_import_of_what_a_file_exports_from_another_is_not_the_file_s_own_binding_of_that_name() {
    let name = "t.js.passed";
    let step = "main.js#load/system[t.js.passed.step].run";
    let all = "export * from \"./third.js\";";
    let named = |what: &str| format!("export {{ {what} }} from \"./third.js\";");
    // The file the import names declares the name too, and does not export that binding.
    for (what, own, exports, third, x) in [
        (
            "Mode.Run",
            TSC_ENUM,
            all.to_string(),
            "export const Mode = { Run: 9 };",
            10.0,
        ),
        (
            "Mode.Run",
            TSC_ENUM,
            named("Mode"),
            "export const Mode = { Run: 9 };",
            10.0,
        ),
        (
            "Mode.Nope",
            TSC_ENUM,
            all.to_string(),
            "export const Mode = { Nope: 9 };",
            10.0,
        ),
        (
            "K",
            "const K = 2;",
            all.to_string(),
            "export const K = 7;",
            8.0,
        ),
        ("K", "const K = 2;", named("K"), "export const K = 7;", 8.0),
        (
            "k()",
            "function k() { return 2; }",
            all.to_string(),
            "export function k() { return 7; }",
            8.0,
        ),
    ] {
        let import = format!(
            "import {{ {} }} from \"./mode.js\";",
            what.split(['.', '(']).next().unwrap()
        );
        let main = adder(name, &import, "", what);
        let mode = format!("{own}\n{exports}");
        let files = [
            ("main.js", main.as_str()),
            ("mode.js", mode.as_str()),
            ("third.js", third),
        ];
        let built = library(name, &files);
        assert_eq!(built.output.form(step), Some(Form::Interpreted), "{mode}");
        let (got, _) = both_forms(name, &files, &built.library, 1);
        assert_eq!(got, json!(x), "{mode}");
    }
}

// ---- luna reads JavaScript only ----

/// A module that faults at its first fixed step, as `faulted` runs it.
const FAULTS: &str = r#"import { component, f64, system } from "luna";
export const A = component("t.js.fault::A", { x: f64 });
export function load() {
  system({ name: "t.js.fault.check", stage: "fixed", query: { read: [A] }, run(chunk) {
    const a = chunk.read(A);
    for (let i = 0; i < chunk.len; i++) { if (a.x(i) < 0) throw new RangeError(`row ${i} holds ${a.x(i)}`); }
  }});
}
"#;

#[test]
fn a_ts_entry_is_a_load_error_that_names_the_file_and_says_to_compile_it() {
    let mut app = app();
    let why = ts(&mut app, "t.ts", "", "export function load() {}").unwrap_err();
    let why = why.to_string();
    assert!(
        why.contains("main.ts is TypeScript, which luna does not load")
            && why.contains("compile it to JavaScript with your tool")
            && why.contains("point the module at the `.js` it writes"),
        "{why}"
    );
}

#[test]
fn an_import_that_finds_only_a_ts_file_is_the_same_error_at_the_import() {
    for import in ["./aim", "./aim.js", "./aim.ts"] {
        let mut app = app();
        let main =
            format!("\n  import {{ aim }} from \"{import}\";\nexport function load() {{}}\n");
        let files = [("aim.ts", "export const aim = 1;")];
        let why = script_with(&mut app, "t.ts.import", "", &main, &files).unwrap_err();
        let why = why.to_string();
        assert!(
            why.contains(&format!("main.js imports `{import}`: aim.ts is TypeScript"))
                && why.contains("at main.js:2:23"),
            "{why}"
        );
    }
}

#[test]
fn a_js_file_with_typescript_syntax_is_a_syntax_error_at_its_first_typescript_token() {
    let mut app = app();
    let source = "export function load() {\n  let x: number = 1;\n}\n";
    let why = script(&mut app, "t.js.ts", "", source)
        .unwrap_err()
        .to_string();
    assert!(
        why.contains("SyntaxError") && why.contains("main.js:2:8"),
        "{why}"
    );
}

#[test]
fn a_file_without_rewrites_runs_byte_for_byte_as_written() {
    let text = "// as written\nexport function load() { return 1 /* kept */ ; }\n";
    let out = luna_script::transform("main.js", text).unwrap();
    assert_eq!(out.code, text);
}

#[test]
fn a_rewritten_file_keeps_every_untouched_character_and_its_comments() {
    let out = luna_script::transform("main.js", FAULTS).unwrap();
    assert_ne!(out.code, FAULTS, "the accessor calls are inlined");
    for (written, run) in FAULTS.lines().zip(out.code.lines()) {
        if !written.contains("a.x(") && !written.contains("chunk.read(A)") {
            assert_eq!(run, written);
        }
    }
    let commented = FAULTS.replace("const a =", "/* the view */ const a =");
    let out = luna_script::transform("main.js", &commented).unwrap();
    assert!(
        out.code.contains("/* the view */ const a = chunk.read(A);"),
        "{}",
        out.code
    );
}

#[test]
fn a_fault_in_a_rewritten_file_names_the_author_s_typescript_position_through_both_maps() {
    let js = format!("{FAULTS}//# sourceMappingURL=main.js.map\n");
    let map = moved_down(&js, "main.ts", 2);
    let mut app = faulted("main.js", &[("main.js", &js), ("main.js.map", &map)], None);
    let error = fault(&mut app);
    // The throw is on line 6 of the JavaScript, after an inlined accessor call.
    let column = FAULTS
        .lines()
        .nth(5)
        .unwrap()
        .find("new RangeError")
        .unwrap()
        + 1;
    let at = format!("(main.ts:8:{column})");
    assert!(error.ends_with(&at), "{error} does not name {at}");
}

#[test]
fn a_file_without_a_map_names_positions_in_its_javascript() {
    let mut app = faulted("main.js", &[("main.js", FAULTS)], None);
    let error = fault(&mut app);
    let column = FAULTS
        .lines()
        .nth(5)
        .unwrap()
        .find("new RangeError")
        .unwrap()
        + 1;
    let at = format!("(main.js:6:{column})");
    assert!(error.ends_with(&at), "{error} does not name {at}");
    assert_eq!(listed(&mut app, NAME)["source_map_error"], Value::Null);
}

/// The most memory the process has held, in bytes.
#[cfg(target_os = "linux")]
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    let kb: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
    kb << 10
}

#[cfg(target_os = "linux")]
#[test]
fn a_sandboxed_module_s_file_past_its_memory_cap_fails_to_load_without_raising_the_peak() {
    if std::env::var_os("LUNA_TEST_CHILD").is_none() {
        // Alone in a process, so no other test raises the peak.
        let test =
            "a_sandboxed_module_s_file_past_its_memory_cap_fails_to_load_without_raising_the_peak";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env("LUNA_TEST_CHILD", "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && text.contains("refused"), "{text}");
        return;
    }
    // 8 MiB of arrows, whose tree takes more than 100 bytes a byte of text.
    let source = format!("export const all = [{}];\n", "() => 0, ".repeat(900_000));
    let mut app = sandboxed_app();
    let before = peak();
    let why = script(&mut app, "t.js.big", "limits.memory_mb = 8\n", &source).unwrap_err();
    let grew = peak() - before;
    let why = why.to_string();
    assert!(why.contains("memory cap"), "{why}");
    // The text and its copies, and at most the cap of the parse.
    assert!(grew < 64 << 20, "the peak grew by {grew} bytes");
    println!("refused");
}

#[test]
fn no_crate_of_the_workspace_depends_on_oxc() {
    let lock = std::fs::read_to_string(root().join("Cargo.lock")).unwrap();
    let oxc: Vec<&str> = (lock.lines())
        .filter_map(|l| l.strip_prefix("name = \""))
        .filter(|name| name.starts_with("oxc"))
        .collect();
    assert!(oxc.is_empty(), "Cargo.lock holds {oxc:?}");
}

#[test]
fn the_repository_holds_typescript_only_where_a_tool_s_output_is_tested() {
    let tracked = std::process::Command::new("git")
        .args(["ls-files", "--", "*.ts", ":!research/"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(tracked.status.success());
    // luna's declarations, the declarations it generates as a test expects them, the sources
    // of tool output tests read, and the sample game a test builds with `tsc -b`.
    let kept = |file: &&str| {
        [
            "crates/luna-script/src/runtime/luna.d.ts",
            "crates/luna-script/src/runtime/lib.luna.d.ts",
            "crates/luna-script/tests/fixtures/emitted/src/main.ts",
        ]
        .contains(file)
            || file.starts_with("crates/luna-script/tests/declarations/")
            || file.starts_with("crates/luna-tsc/tests/emitted/src/")
            || file.starts_with("crates/luna/tests/sample-game/")
    };
    let text = String::from_utf8(tracked.stdout).unwrap();
    let other: Vec<&str> = text.lines().filter(|f| !kept(f)).collect();
    assert!(
        other.is_empty(),
        "TypeScript outside a test of tool output: {other:?}"
    );
}
